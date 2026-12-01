//! LinkedIn member OAuth and hash-approved publishing.
use crate::{
    campaign::{bounded_body, provider_client},
    credentials::{
        Actor, Error, Payload, Store, crypto::valid_id, providers::check_status, timestamp,
        valid_linkedin_subject,
    },
};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::PathBuf};
use time::{Duration, OffsetDateTime};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

pub const REDIRECT_URI: &str =
    "https://hp-code-2.tail6262a7.ts.net:4317/api/credentials/oauth/linkedin/callback";
pub const API_VERSION: &str = "202611";
const VISIBILITY: &str = "PUBLIC";
const SCOPE: &str = "openid profile email w_member_social";
const IMAGE_LIMIT: usize = 5 * 1024 * 1024;

#[derive(Clone)]
pub struct LinkedIn {
    client: Client,
    api_base: Url,
    oauth_base: Url,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Post {
    pub text: String,
    #[serde(default)]
    pub images: Vec<Image>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub path: PathBuf,
    pub alt: String,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub post_urn: String,
    pub approval_hash: String,
}

pub(crate) struct Profile {
    pub sub: String,
    pub name: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: i64,
    refresh_token: Option<String>,
}

impl Drop for TokenResponse {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

#[derive(Deserialize)]
struct UserInfo {
    sub: String,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Upload {
    upload_url: Url,
    image: String,
}

#[derive(Deserialize)]
struct UploadResponse {
    value: Upload,
}

#[derive(Deserialize)]
struct PostResponse {
    id: String,
}

impl LinkedIn {
    pub fn live() -> Result<Self, Error> {
        Self::new(
            "https://api.linkedin.com/"
                .parse()
                .expect("LinkedIn API URL"),
            "https://www.linkedin.com/"
                .parse()
                .expect("LinkedIn OAuth URL"),
            false,
        )
    }

    /// Mock endpoints must be explicit HTTP loopback URLs. Production uses LinkedIn HTTPS.
    pub fn loopback(api_base: Url, oauth_base: Url) -> Result<Self, Error> {
        if ![&api_base, &oauth_base].into_iter().all(|url| {
            url.scheme() == "http"
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        }) {
            return Err(Error::Invalid);
        }
        Self::new(api_base, oauth_base, true)
    }

    fn new(api_base: Url, oauth_base: Url, loopback: bool) -> Result<Self, Error> {
        let client = provider_client(Client::builder())
            .https_only(!loopback)
            .build()
            .map_err(|_| Error::ProviderUnavailable)?;
        Ok(Self {
            client,
            api_base,
            oauth_base,
            version: API_VERSION.into(),
        })
    }

    pub fn with_version(mut self, version: &str) -> Result<Self, Error> {
        if version.len() != 6
            || !version.bytes().all(|byte| byte.is_ascii_digit())
            || !matches!(version[4..].parse::<u8>(), Ok(1..=12))
        {
            return Err(Error::Invalid);
        }
        self.version = version.into();
        Ok(self)
    }

    pub(crate) fn authorize_url(&self, client_id: &str, redirect_uri: &str, state: &str) -> Url {
        let mut url = self
            .oauth_base
            .join("oauth/v2/authorization")
            .expect("OAuth path");
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("state", state),
            ("scope", SCOPE),
        ]);
        url
    }

    pub(crate) async fn exchange(
        &self,
        client_id: &str,
        client_secret: &str,
        redirect_uri: &str,
        code: &str,
    ) -> Result<(Payload, Profile), Error> {
        let url = self
            .oauth_base
            .join("oauth/v2/accessToken")
            .expect("OAuth path");
        let response = self.client.post(url).form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect_uri),
        ]);
        let mut token: TokenResponse = response_json(send(response).await?).await?;
        let lifetime = Duration::seconds(token.expires_in);
        let expires = OffsetDateTime::now_utc()
            .checked_add(lifetime)
            .filter(|_| lifetime.is_positive())
            .ok_or(Error::ProviderExpired)?;
        let profile = self.userinfo(&token.access_token).await?;
        let payload = Payload::LinkedInMember {
            access_token: std::mem::take(&mut token.access_token),
            expires_at: timestamp(expires),
            person_urn: format!("urn:li:person:{}", profile.sub),
            refresh_token: token.refresh_token.take(),
        };
        payload.validate()?;
        Ok((payload, profile))
    }

    pub(crate) async fn userinfo(&self, access_token: &str) -> Result<Profile, Error> {
        let url = self.api_base.join("v2/userinfo").expect("userinfo path");
        let response = send(self.client.get(url).bearer_auth(access_token)).await?;
        let info: UserInfo = response_json(response).await?;
        if !valid_linkedin_subject(&info.sub) || info.sub.contains(access_token) {
            return Err(Error::ProviderUnavailable);
        }
        Ok(Profile {
            sub: info.sub,
            name: info.name,
        })
    }

    pub async fn publish(
        &self,
        store: &Store,
        actor: &Actor,
        credential_id: &str,
        post: &Post,
        approved_hash: &str,
    ) -> Result<Receipt, Error> {
        let images = inspect(post)?;
        let hash = hash_post(credential_id, post, &images)?;
        if hash != approved_hash {
            return Err(Error::ApprovalMismatch);
        }
        store
            .publish_linkedin(actor, credential_id, async |author, token| {
                let mut assets = Vec::new();
                for image in images {
                    assets.push(self.upload(author, token, image).await?);
                }
                let mut body = json!({
                    "author": author,
                    "commentary": post.text,
                    "visibility": VISIBILITY,
                    "distribution": {
                        "feedDistribution": "MAIN_FEED",
                        "targetEntities": [],
                        "thirdPartyDistributionChannels": []
                    },
                    "lifecycleState": "PUBLISHED",
                    "isReshareDisabledByAuthor": false
                });
                match assets.len() {
                    0 => {}
                    1 => body["content"] = json!({ "media": assets[0] }),
                    _ => body["content"] = json!({ "multiImage": { "images": assets } }),
                }
                let response = self
                    .rest_post("rest/posts", token)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|_| Error::PublishUnknown)?;
                let status = response.status();
                if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
                    return Err(Error::PublishUnknown);
                }
                check_status(status)?;
                let post_urn = if let Some(id) = response.headers().get("x-restli-id") {
                    id.to_str().map_err(|_| Error::PublishUnknown)?.to_string()
                } else {
                    let posted: PostResponse = response_json(response)
                        .await
                        .map_err(|_| Error::PublishUnknown)?;
                    posted.id
                };
                if !valid_post_urn(&post_urn) || post_urn.contains(token) {
                    return Err(Error::PublishUnknown);
                }
                Ok(Receipt {
                    post_urn,
                    approval_hash: hash,
                })
            })
            .await
    }

    fn rest_post(&self, path: &str, token: &str) -> RequestBuilder {
        self.client
            .post(self.api_base.join(path).expect("REST path"))
            .bearer_auth(token)
            .header("Linkedin-Version", &self.version)
            .header("X-Restli-Protocol-Version", "2.0.0")
    }

    async fn upload(
        &self,
        author: &str,
        token: &str,
        image: ApprovedImage<'_>,
    ) -> Result<serde_json::Value, Error> {
        let initialized = self
            .rest_post("rest/images?action=initializeUpload", token)
            .json(&json!({ "initializeUploadRequest": { "owner": author } }));
        let UploadResponse { value } = response_json(send(initialized).await?).await?;
        let url = value.upload_url;
        let linked_in_upload =
            url.origin() == self.oauth_base.origin() && url.path().starts_with("/dms-uploads/");
        let loopback_upload =
            self.api_base.scheme() == "http" && url.origin() == self.api_base.origin();
        if !(linked_in_upload || loopback_upload)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || !value
                .image
                .strip_prefix("urn:li:image:")
                .is_some_and(valid_linkedin_subject)
        {
            return Err(Error::ProviderUnavailable);
        }
        let mut upload = self.client.put(url.clone()).bearer_auth(token);
        if url.path().starts_with("/rest/") {
            upload = upload
                .header("Linkedin-Version", &self.version)
                .header("X-Restli-Protocol-Version", "2.0.0");
        }
        send(upload.header("Content-Type", image.mime).body(image.bytes)).await?;
        Ok(json!({ "id": value.image, "altText": image.alt }))
    }
}

async fn send(request: RequestBuilder) -> Result<Response, Error> {
    let response = request
        .send()
        .await
        .map_err(|_| Error::ProviderUnavailable)?;
    check_status(response.status())?;
    Ok(response)
}

async fn response_json<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    let bytes = Zeroizing::new(
        bounded_body(response, 64 * 1024)
            .await
            .map_err(|_| Error::ProviderUnavailable)?,
    );
    serde_json::from_slice(&bytes).map_err(|_| Error::ProviderUnavailable)
}

fn valid_post_urn(urn: &str) -> bool {
    urn.strip_prefix("urn:li:share:")
        .or_else(|| urn.strip_prefix("urn:li:ugcPost:"))
        .is_some_and(|id| {
            (1..=20).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Compute the same approval hash that publishing checks before any LinkedIn request.
pub fn approval_hash(credential_id: &str, post: &Post) -> Result<String, Error> {
    hash_post(credential_id, post, &inspect(post)?)
}

#[derive(Serialize)]
struct ImageIdentity<'a> {
    sha256: String,
    alt: &'a str,
}

#[derive(Serialize)]
struct Approval<'a> {
    credential_id: &'a str,
    text: &'a str,
    visibility: &'static str,
    images: Vec<ImageIdentity<'a>>,
}

fn hash_post(
    credential_id: &str,
    post: &Post,
    images: &[ApprovedImage<'_>],
) -> Result<String, Error> {
    if !valid_id(credential_id) {
        return Err(Error::Invalid);
    }
    let input = Approval {
        credential_id,
        text: &post.text,
        visibility: VISIBILITY,
        images: images
            .iter()
            .map(|image| ImageIdentity {
                sha256: format!("{:x}", Sha256::digest(&image.bytes)),
                alt: image.alt,
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&input).map_err(|_| Error::Invalid)?;
    let mut hash = Sha256::new();
    hash.update(b"kirzner.linkedin.post.v1\0");
    hash.update(bytes);
    Ok(format!("{:x}", hash.finalize()))
}

struct ApprovedImage<'a> {
    bytes: Vec<u8>,
    mime: &'static str,
    alt: &'a str,
}

fn inspect(post: &Post) -> Result<Vec<ApprovedImage<'_>>, Error> {
    if post.text.trim().is_empty()
        || post.text.chars().take(3001).count() > 3000
        || post.text.contains('\0')
        || post.images.len() > 9
    {
        return Err(Error::Invalid);
    }
    post.images
        .iter()
        .map(|image| {
            if image.alt.trim().is_empty() || image.alt.contains('\0') {
                return Err(Error::Invalid);
            }
            if !std::fs::metadata(&image.path)
                .map_err(|_| Error::Invalid)?
                .is_file()
            {
                return Err(Error::Invalid);
            }
            let file = File::open(&image.path).map_err(|_| Error::Invalid)?;
            let mut bytes = Vec::new();
            file.take((IMAGE_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| Error::Invalid)?;
            let mime = match bytes.as_slice() {
                _ if bytes.len() > IMAGE_LIMIT => return Err(Error::Invalid),
                bytes if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
                bytes if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
                bytes if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => {
                    "image/gif"
                }
                _ => return Err(Error::Invalid),
            };
            Ok(ApprovedImage {
                bytes,
                mime,
                alt: &image.alt,
            })
        })
        .collect()
}

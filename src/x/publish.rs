use super::{Data, X, response_json, send, valid_id};
use crate::credentials::{
    Actor, Error, Payload, Store, TargetAction, crypto, providers::check_status,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::PathBuf, time::Duration};

const IMAGE_LIMIT: usize = 5 * 1024 * 1024;
const SEGMENT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub posts: Vec<Post>,
    #[serde(default)]
    pub reply_to_tweet_id: Option<String>,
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
    pub tweet_ids: Vec<String>,
    pub approval_hash: String,
}

#[derive(Debug)]
pub struct PublishError {
    pub source: Error,
    pub confirmed_tweet_ids: Vec<String>,
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.source)?;
        if !self.confirmed_tweet_ids.is_empty() {
            write!(
                formatter,
                ". Confirmed X posts: {}. Resume from the last confirmed post after reconciling any unknown result",
                self.confirmed_tweet_ids.join(", ")
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for PublishError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl From<Error> for PublishError {
    fn from(source: Error) -> Self {
        Self {
            source,
            confirmed_tweet_ids: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Media {
    id: String,
    processing_info: Option<Processing>,
}

#[derive(Deserialize)]
struct Processing {
    state: ProcessingState,
    check_after_secs: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProcessingState {
    Pending,
    InProgress,
    Succeeded,
    Failed,
}

struct ApprovedImage<'a> {
    bytes: Vec<u8>,
    mime: &'static str,
    alt: &'a str,
}

/// Hash all ordered posts, image bytes and alt text, the member credential and any initial parent.
pub fn approval_hash(credential_id: &str, publication: &Publication) -> Result<String, Error> {
    hash_publication(credential_id, publication, &inspect(publication)?)
}

impl X {
    pub async fn publish(
        &self,
        store: &Store,
        actor: &Actor,
        credential_id: &str,
        publication: &Publication,
        approved_hash: &str,
    ) -> Result<Receipt, PublishError> {
        let images = inspect(publication)?;
        let hash = hash_publication(credential_id, publication, &images)?;
        if hash != approved_hash {
            return Err(Error::XApprovalMismatch.into());
        }
        let mut confirmed = Vec::new();
        let mut parent = publication.reply_to_tweet_id.clone();
        let result = store
            .use_x_member(
                self,
                actor,
                credential_id,
                TargetAction::PublishPost,
                async |member| {
                    let Payload::XMember {
                        access_token,
                        refresh_token,
                        user_id,
                        ..
                    } = member
                    else {
                        return Err(Error::Target);
                    };
                    for (post, images) in publication.posts.iter().zip(images) {
                        let mut media_ids = Vec::with_capacity(images.len());
                        for image in images {
                            media_ids.push(self.upload(access_token, image).await?);
                        }
                        let mut body = json!({ "text": post.text });
                        if let Some(id) = &parent {
                            body["reply"] = json!({ "in_reply_to_tweet_id": id });
                        }
                        if !media_ids.is_empty() {
                            body["media"] = json!({ "media_ids": media_ids });
                        }
                        let id = self.create_post(access_token, body).await?;
                        if id.contains(access_token.as_str())
                            || id.contains(refresh_token.as_str())
                            || parent.as_ref() == Some(&id)
                            || confirmed.contains(&id)
                        {
                            return Err(Error::XPublishUnknown);
                        }
                        confirmed.push(id.clone());
                        store
                            .record_x_post(user_id, &id)
                            .await
                            .map_err(|_| Error::XPublishUnknown)?;
                        parent = Some(id);
                    }
                    Ok(())
                },
            )
            .await;
        match result {
            Ok(()) => Ok(Receipt {
                tweet_ids: confirmed,
                approval_hash: hash,
            }),
            Err(source) => Err(PublishError {
                source,
                confirmed_tweet_ids: confirmed,
            }),
        }
    }

    async fn create_post(&self, token: &str, body: serde_json::Value) -> Result<String, Error> {
        let response = self
            .client
            .post(self.url("2/tweets"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .map_err(|_| Error::XPublishUnknown)?;
        let status = response.status();
        if status.is_server_error()
            || status.is_redirection()
            || status == StatusCode::REQUEST_TIMEOUT
        {
            return Err(Error::XPublishUnknown);
        }
        check_status(status)?;
        let Data { data: Id { id } }: Data<Id> = response_json(response, 64 * 1024)
            .await
            .map_err(|_| Error::XPublishUnknown)?;
        if !valid_id(&id) {
            return Err(Error::XPublishUnknown);
        }
        Ok(id)
    }

    async fn upload(&self, token: &str, image: ApprovedImage<'_>) -> Result<String, Error> {
        let post = |path: &str| self.client.post(self.url(path)).bearer_auth(token);
        let request = post("2/media/upload/initialize").json(&json!({
            "media_type": image.mime,
            "media_category": "tweet_image",
            "total_bytes": image.bytes.len()
        }));
        let Data { data: Id { id } }: Data<Id> =
            response_json(send(request).await?, 64 * 1024).await?;
        if !valid_id(&id) {
            return Err(Error::ProviderUnavailable);
        }
        for (index, segment) in image.bytes.chunks(SEGMENT_LIMIT).enumerate() {
            send(post(&format!("2/media/upload/{id}/append")).json(&json!({
                "media": STANDARD.encode(segment),
                "segment_index": index
            })))
            .await?;
        }
        let request = post(&format!("2/media/upload/{id}/finalize"));
        let Data { data }: Data<Media> = response_json(send(request).await?, 64 * 1024).await?;
        tokio::time::timeout(
            Duration::from_secs(60),
            self.wait_for_media(token, &id, data),
        )
        .await
        .map_err(|_| Error::ProviderUnavailable)??;
        let request = post("2/media/metadata").json(&json!({
            "id": id,
            "metadata": { "alt_text": { "text": image.alt } }
        }));
        let Data { data: metadata }: Data<Id> =
            response_json(send(request).await?, 64 * 1024).await?;
        if metadata.id != id {
            return Err(Error::ProviderUnavailable);
        }
        Ok(id)
    }

    async fn wait_for_media(&self, token: &str, id: &str, mut media: Media) -> Result<(), Error> {
        loop {
            if media.id != id {
                return Err(Error::ProviderUnavailable);
            }
            let Some(processing) = media.processing_info else {
                return Ok(());
            };
            match processing.state {
                ProcessingState::Succeeded => return Ok(()),
                ProcessingState::Failed => return Err(Error::ProviderUnavailable),
                ProcessingState::Pending | ProcessingState::InProgress => {
                    let delay = processing.check_after_secs.unwrap_or(1).max(1);
                    tokio::time::sleep(Duration::from_secs(delay.min(60))).await;
                    let request = self
                        .client
                        .get(self.url("2/media/upload"))
                        .bearer_auth(token)
                        .query(&[("media_id", id), ("command", "STATUS")]);
                    media = response_json::<Data<Media>>(send(request).await?, 64 * 1024)
                        .await?
                        .data;
                }
            }
        }
    }
}

fn hash_publication(
    credential_id: &str,
    publication: &Publication,
    images: &[Vec<ApprovedImage<'_>>],
) -> Result<String, Error> {
    if !crypto::valid_id(credential_id) {
        return Err(Error::Invalid);
    }
    let posts = publication
        .posts
        .iter()
        .zip(images)
        .map(|(post, images)| {
            let images: Vec<_> = images
                .iter()
                .map(|image| {
                    json!({
                        "sha256": format!("{:x}", Sha256::digest(&image.bytes)),
                        "alt": image.alt,
                    })
                })
                .collect();
            json!({ "text": post.text, "images": images })
        })
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&json!({
        "credential_id": credential_id,
        "reply_to_tweet_id": publication.reply_to_tweet_id,
        "posts": posts,
    }))
    .map_err(|_| Error::Invalid)?;
    let mut hash = Sha256::new();
    hash.update(b"kirzner.x.publication.v1\0");
    hash.update(bytes);
    Ok(format!("{:x}", hash.finalize()))
}

fn inspect(publication: &Publication) -> Result<Vec<Vec<ApprovedImage<'_>>>, Error> {
    if publication.posts.is_empty()
        || !publication
            .reply_to_tweet_id
            .as_deref()
            .is_none_or(valid_id)
    {
        return Err(Error::Invalid);
    }
    publication
        .posts
        .iter()
        .map(|post| {
            if post.text.trim().is_empty()
                || !within_text_limit(&post.text)
                || post.text.contains('\0')
                || post.images.len() > 4
            {
                return Err(Error::Invalid);
            }
            post.images.iter().map(inspect_image).collect()
        })
        .collect()
}

// Count X's single-weight ranges, charging double for other code points.
// This conservative count does not credit URL shortening or emoji sequence collapsing.
fn within_text_limit(text: &str) -> bool {
    let mut weight = 0;
    for c in text.chars() {
        weight += match c as u32 {
            0..=0x10ff | 0x2000..=0x200d | 0x2010..=0x201f | 0x2032..=0x2037 => 1,
            _ => 2,
        };
        if weight > 280 {
            return false;
        }
    }
    true
}

fn inspect_image(image: &Image) -> Result<ApprovedImage<'_>, Error> {
    if image.alt.trim().is_empty()
        || image.alt.contains('\0')
        || image.alt.chars().take(1001).count() > 1000
    {
        return Err(Error::Invalid);
    }
    if !std::fs::metadata(&image.path)
        .map_err(|_| Error::Invalid)?
        .is_file()
    {
        return Err(Error::Invalid);
    }
    let mut bytes = Vec::new();
    File::open(&image.path)
        .map_err(|_| Error::Invalid)?
        .take((IMAGE_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Invalid)?;
    let mime = match bytes.as_slice() {
        _ if bytes.len() > IMAGE_LIMIT => return Err(Error::Invalid),
        bytes if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        bytes if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] if bytes.len() >= 16 => "image/webp",
        _ => return Err(Error::Invalid),
    };
    Ok(ApprovedImage {
        bytes,
        mime,
        alt: &image.alt,
    })
}

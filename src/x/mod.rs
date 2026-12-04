//! X API v2 user OAuth, hash-approved publishing, and owned post metrics.
mod publish;

pub use publish::{Image, Post, Publication, PublishError, Receipt, approval_hash};

use crate::{
    campaign::{bounded_body, provider_client},
    credentials::{Error, Payload, providers::check_status, timestamp},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, RequestBuilder, Response};
use serde::{
    Deserialize,
    de::{DeserializeOwned, IgnoredAny},
};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

pub const REDIRECT_PATH: &str = "/api/credentials/oauth/x/callback";
const SCOPE: &str = "tweet.read tweet.write users.read media.write offline.access";
pub(crate) const REFRESH_BUFFER: Duration = Duration::minutes(5);

#[derive(Clone)]
pub struct X {
    client: Client,
    api_base: Url,
    oauth_base: Url,
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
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
pub(crate) struct User {
    pub id: String,
    username: String,
    pub public_metrics: Option<UserMetrics>,
}

#[derive(Deserialize)]
pub(crate) struct UserMetrics {
    pub followers_count: Option<i64>,
    post_count: Option<i64>,
    tweet_count: Option<i64>,
}

impl UserMetrics {
    pub(crate) fn post_count(&self) -> Option<i64> {
        self.post_count
            .or(self.tweet_count)
            .filter(|&value| value >= 0)
    }
}

#[derive(Deserialize)]
pub(crate) struct OwnedPost {
    pub id: String,
    pub author_id: String,
    pub public_metrics: Option<PostMetrics>,
}

#[derive(Deserialize)]
pub(crate) struct PostMetrics {
    pub impression_count: Option<i64>,
    pub like_count: Option<i64>,
    repost_count: Option<i64>,
    retweet_count: Option<i64>,
    pub reply_count: Option<i64>,
    pub quote_count: Option<i64>,
}

impl PostMetrics {
    pub(crate) fn repost_count(&self) -> Option<i64> {
        self.repost_count
            .or(self.retweet_count)
            .filter(|&value| value >= 0)
    }
}

impl X {
    pub fn live() -> Result<Self, Error> {
        Self::new(
            "https://api.x.com/".parse().expect("X API URL"),
            "https://x.com/".parse().expect("X OAuth URL"),
            false,
        )
    }

    /// Inject explicit HTTP loopback origins for synthetic testing.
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
        })
    }

    pub(crate) fn authorize_url(
        &self,
        client_id: &str,
        state: &str,
        challenge: &str,
        redirect_uri: &str,
    ) -> Url {
        let mut url = self
            .oauth_base
            .join("i/oauth2/authorize")
            .expect("OAuth path");
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("scope", SCOPE),
            ("state", state),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
        ]);
        url
    }

    pub(crate) async fn exchange(
        &self,
        app: &Payload,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<Payload, Error> {
        let token = self
            .token_request(
                app,
                &[
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", redirect_uri),
                    ("code_verifier", verifier),
                ],
            )
            .await?;
        let user = self.user(&token.access_token, false).await?;
        let Payload::XApp { client_secret, .. } = app else {
            return Err(Error::Target);
        };
        if format!("x:{}", user.id).contains(client_secret.as_str()) {
            return Err(Error::ProviderUnavailable);
        }
        token.into_member(user.id, user.username, None)
    }

    pub(crate) async fn refresh(&self, app: &Payload, member: &Payload) -> Result<Payload, Error> {
        let Payload::XMember {
            refresh_token,
            user_id,
            username,
            ..
        } = member
        else {
            return Err(Error::Target);
        };
        let token = self
            .token_request(
                app,
                &[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh_token),
                ],
            )
            .await?;
        token.into_member(user_id.clone(), username.clone(), Some(refresh_token))
    }

    async fn token_request(
        &self,
        app: &Payload,
        form: &[(&str, &str)],
    ) -> Result<TokenResponse, Error> {
        let Payload::XApp {
            client_id,
            client_secret,
        } = app
        else {
            return Err(Error::Target);
        };
        let request = self
            .client
            .post(self.url("2/oauth2/token"))
            .basic_auth(client_id, Some(client_secret))
            // Keep the database write lock during refresh shorter than its busy timeout.
            .timeout(std::time::Duration::from_secs(8))
            .form(form);
        let response = request
            .send()
            .await
            .map_err(|_| Error::ProviderUnavailable)?;
        if response.status() == reqwest::StatusCode::BAD_REQUEST {
            return Err(Error::ProviderAuthentication);
        }
        check_status(response.status())?;
        let token: TokenResponse = response_json(response, 64 * 1024).await?;
        if token.access_token.trim().is_empty()
            || token
                .refresh_token
                .as_ref()
                .is_some_and(|refresh| refresh.trim().is_empty())
            || token.expires_in <= 0
        {
            return Err(Error::ProviderUnavailable);
        }
        Ok(token)
    }

    pub(crate) async fn user(&self, token: &str, metrics: bool) -> Result<User, Error> {
        let mut request = self.client.get(self.url("2/users/me")).bearer_auth(token);
        if metrics {
            request = request.query(&[("user.fields", "public_metrics")]);
        }
        let Data { data: user }: Data<User> =
            response_json(send(request).await?, 64 * 1024).await?;
        if !valid_id(&user.id) || !valid_username(&user.username) {
            return Err(Error::ProviderUnavailable);
        }
        Ok(user)
    }

    pub(crate) async fn owned_posts(
        &self,
        token: &str,
        user_id: &str,
        ids: &[&str],
    ) -> Result<Vec<OwnedPost>, Error> {
        #[derive(Deserialize)]
        struct Lookup {
            #[serde(default)]
            data: Vec<OwnedPost>,
            #[serde(default)]
            errors: Vec<IgnoredAny>,
        }
        if ids.is_empty() || ids.len() > 100 || !ids.iter().all(|id| valid_id(id)) {
            return Err(Error::Invalid);
        }
        let request = self
            .client
            .get(self.url("2/tweets"))
            .bearer_auth(token)
            .query(&[
                ("ids", ids.join(",")),
                ("post.fields", "author_id,public_metrics".into()),
            ]);
        let Lookup { data, errors } = response_json(send(request).await?, 2 * 1024 * 1024).await?;
        if data
            .iter()
            .any(|post| post.author_id != user_id || !ids.contains(&post.id.as_str()))
        {
            return Err(Error::Target);
        }
        if !errors.is_empty()
            || data.len() != ids.len()
            || ids.iter().any(|id| !data.iter().any(|post| post.id == *id))
        {
            return Err(Error::XIncompleteLookup);
        }
        Ok(data)
    }

    fn url(&self, path: &str) -> Url {
        self.api_base.join(path).expect("X API path")
    }
}

impl TokenResponse {
    fn into_member(
        mut self,
        user_id: String,
        username: String,
        previous_refresh: Option<&str>,
    ) -> Result<Payload, Error> {
        let expires = OffsetDateTime::now_utc()
            .checked_add(Duration::seconds(self.expires_in))
            .ok_or(Error::ProviderUnavailable)?;
        let payload = Payload::XMember {
            access_token: std::mem::take(&mut self.access_token),
            expires_at: timestamp(expires),
            refresh_token: self
                .refresh_token
                .take()
                .or_else(|| previous_refresh.map(str::to_owned))
                .ok_or(Error::ProviderUnavailable)?,
            user_id,
            username,
        };
        payload.validate()?;
        Ok(payload)
    }
}

pub(crate) fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn valid_username(username: &str) -> bool {
    (1..=15).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

async fn send(request: RequestBuilder) -> Result<Response, Error> {
    let response = request
        .send()
        .await
        .map_err(|_| Error::ProviderUnavailable)?;
    check_status(response.status())?;
    Ok(response)
}

async fn response_json<T: DeserializeOwned>(response: Response, limit: usize) -> Result<T, Error> {
    let bytes = Zeroizing::new(
        bounded_body(response, limit)
            .await
            .map_err(|_| Error::ProviderUnavailable)?,
    );
    serde_json::from_slice(&bytes).map_err(|_| Error::ProviderUnavailable)
}

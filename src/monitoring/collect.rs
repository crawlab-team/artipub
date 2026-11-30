mod bluesky;
mod vercel;

use super::MonitoringStore;
use crate::{
    BusinessStore,
    campaign::{bounded_body, provider_client},
    credentials::{self, Error, Payload, Provider, providers::check_status},
    publish,
    storage::LOCAL_WORKSPACE_ID,
};
use reqwest::{Client, Proxy, RequestBuilder};
use serde::{Serialize, de::DeserializeOwned};
use time::{OffsetDateTime, UtcOffset};
use url::{Host, Url};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub enum Platforms {
    Bluesky,
    Vercel,
    All,
}

impl Platforms {
    fn provider(self, name: &str) -> Option<Provider> {
        match (self, name) {
            (Self::Bluesky | Self::All, "bluesky") => Some(Provider::Bluesky),
            (Self::Vercel | Self::All, "vercel") => Some(Provider::Vercel),
            _ => None,
        }
    }
}

#[derive(Serialize)]
pub struct Collection {
    pub collected_at: String,
    pub accounts: usize,
    pub posts: usize,
    pub page_views: usize,
    pub attention: usize,
}

pub struct Collector {
    bluesky: Endpoint,
    vercel: Endpoint,
}

struct Endpoint {
    base: Url,
    client: Client,
}

impl Collector {
    pub fn live() -> Result<Self, Error> {
        let proxy = ["HTTPS_PROXY", "https_proxy"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()));
        let mut bluesky = provider_client(Client::builder());
        if let Some(proxy) = proxy {
            let url = Url::parse(&proxy).map_err(|_| Error::ProviderUnavailable)?;
            if !url.username().is_empty() || url.password().is_some() {
                return Err(Error::ProviderUnavailable);
            }
            bluesky = bluesky.proxy(Proxy::https(url).map_err(|_| Error::ProviderUnavailable)?);
        }
        Ok(Self {
            bluesky: Endpoint::new(
                Url::parse("https://public.api.bsky.app/").expect("fixed Bluesky URL"),
                bluesky,
            )?,
            vercel: Endpoint::new(
                Url::parse("https://api.vercel.com/").expect("fixed Vercel URL"),
                provider_client(Client::builder()),
            )?,
        })
    }

    /// Inject loopback HTTP origins for synthetic collection tests.
    pub fn loopback(bluesky: Url, vercel: Url) -> Result<Self, Error> {
        for base in [&bluesky, &vercel] {
            let loopback = match base.host() {
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                _ => false,
            };
            if !loopback
                || base.scheme() != "http"
                || !base.username().is_empty()
                || base.password().is_some()
            {
                return Err(Error::Invalid);
            }
        }
        let client = || provider_client(Client::builder()).https_only(false);
        Ok(Self {
            bluesky: Endpoint::new(bluesky, client())?,
            vercel: Endpoint::new(vercel, client())?,
        })
    }

    pub async fn collect(
        &self,
        business: &BusinessStore,
        credentials: &credentials::Store,
        platforms: Platforms,
        at: OffsetDateTime,
        track_paths: &[String],
    ) -> Result<Collection, Error> {
        let at = at.to_offset(UtcOffset::UTC);
        let monitoring = business.monitoring_store();
        let credentials_to_use = credentials.list().await?;
        let usable = |status: &str| matches!(status, "valid" | "expiring");
        if !track_paths.is_empty()
            && (platforms.provider("vercel").is_none()
                || track_paths
                    .iter()
                    .any(|path| !vercel::is_request_path(path))
                || !credentials_to_use
                    .iter()
                    .any(|row| row.provider == "vercel" && usable(&row.status)))
        {
            return Err(Error::Invalid);
        }
        let confirmed_posts = if matches!(platforms, Platforms::Bluesky | Platforms::All) {
            business
                .read_workspace(LOCAL_WORKSPACE_ID)
                .await
                .map_err(|_| Error::Database)?
                .map(|workspace| {
                    publish::status_filtered(&workspace, None, None, Some("bluesky"))
                        .into_iter()
                        .filter(|post| post.state == "confirmed_public")
                        .filter_map(|post| post.public_url)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut total = Collection {
            collected_at: format!(
                "{}T{:02}:{:02}:{:02}.{:09}Z",
                at.date(),
                at.hour(),
                at.minute(),
                at.second(),
                at.nanosecond()
            ),
            accounts: 0,
            posts: 0,
            page_views: 0,
            attention: 0,
        };
        let mut ran = false;
        let mut failure = None;
        for credential in credentials_to_use {
            let Some(provider) = platforms.provider(&credential.provider) else {
                continue;
            };
            if !usable(&credential.status) {
                continue;
            }
            ran = true;
            let result = credentials
                .use_monitoring(&credential.id, provider, async |payload| match payload {
                    Payload::Bluesky {
                        identifier,
                        password,
                    } => {
                        self.bluesky
                            .collect_bluesky(
                                &monitoring,
                                identifier,
                                password,
                                &confirmed_posts,
                                at.date(),
                                &mut total,
                            )
                            .await
                    }
                    Payload::Vercel {
                        token,
                        project_id,
                        team_id,
                    } => {
                        let target = vercel::Target {
                            token,
                            project_id,
                            team_id: team_id.as_deref(),
                        };
                        self.vercel
                            .collect_vercel(&monitoring, target, at.date(), &mut total, track_paths)
                            .await
                    }
                    Payload::GitHub { .. } => Err(Error::Target),
                })
                .await;
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if !ran {
            return Err(Error::NotFound);
        }
        Ok(total)
    }
}

impl Endpoint {
    fn new(base: Url, client: reqwest::ClientBuilder) -> Result<Self, Error> {
        Ok(Self {
            base,
            client: client.build().map_err(|_| Error::ProviderUnavailable)?,
        })
    }

    fn get(&self, path: &str) -> RequestBuilder {
        let mut url = self.base.clone();
        url.set_path(path);
        self.client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
    }
}

async fn read<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, Error> {
    let response = request
        .send()
        .await
        .map_err(|_| Error::ProviderUnavailable)?;
    check_status(response.status())?;
    let body = Zeroizing::new(
        bounded_body(response, 2 * 1024 * 1024)
            .await
            .map_err(|_| Error::ProviderUnavailable)?,
    );
    serde_json::from_slice(&body).map_err(|_| Error::ProviderUnavailable)
}

fn count(value: Option<i64>) -> Option<i64> {
    value.filter(|count| *count >= 0)
}

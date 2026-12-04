mod bluesky;
mod vercel;

use super::MonitoringStore;
use crate::{
    BusinessStore,
    campaign::{bounded_body, provider_client},
    credentials::{self, Credential, Error, Payload, Provider, providers::check_status},
    publish,
    storage::LOCAL_WORKSPACE_ID,
    x::{PostMetrics, UserMetrics, X},
};
use reqwest::{Client, Proxy, RequestBuilder, Response};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};
use time::{OffsetDateTime, UtcOffset};
use url::{Host, Url};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub enum Platforms {
    Bluesky,
    Vercel,
    X,
    All,
}

impl Platforms {
    fn provider(self, name: &str) -> Option<Provider> {
        match (self, name) {
            (Self::Bluesky | Self::All, "bluesky") => Some(Provider::Bluesky),
            (Self::Vercel | Self::All, "vercel") => Some(Provider::Vercel),
            (Self::X | Self::All, "x") => Some(Provider::X),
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
    x: Result<X, Error>,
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
            x: X::live(),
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
            x: X::live(),
        })
    }

    /// Inject X endpoints into the existing collector for synthetic tests.
    pub fn with_x(mut self, x: X) -> Self {
        self.x = Ok(x);
        self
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
        let tracked =
            validate_tracked_paths(platforms, credentials, &credentials_to_use, track_paths)
                .await?;
        let confirmed_posts = if matches!(platforms, Platforms::Bluesky | Platforms::All) {
            confirmed_bluesky_posts(business).await?
        } else {
            BTreeMap::new()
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
            if !usable(&credential)
                || (provider == Provider::X
                    && !credential
                        .account_label
                        .strip_prefix("x:")
                        .is_some_and(crate::x::valid_id))
            {
                continue;
            }
            ran = true;
            let result = if provider == Provider::X {
                match &self.x {
                    Ok(x) => {
                        collect_x(
                            x,
                            credentials,
                            &credential.id,
                            &monitoring,
                            at.date(),
                            &mut total,
                        )
                        .await
                    }
                    Err(error) => Err(*error),
                }
            } else {
                credentials
                    .use_monitoring(&credential.id, provider, async |payload| match payload {
                        Payload::Bluesky { identifier, .. } => {
                            self.bluesky
                                .collect_bluesky(
                                    &monitoring,
                                    identifier,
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
                            let paths = tracked
                                .get(project_id.as_str())
                                .map_or(&[][..], Vec::as_slice);
                            self.vercel
                                .collect_vercel(&monitoring, target, at.date(), &mut total, paths)
                                .await
                        }
                        Payload::GitHub { .. }
                        | Payload::LinkedInApp { .. }
                        | Payload::LinkedInMember { .. }
                        | Payload::XApp { .. }
                        | Payload::XMember { .. }
                        | Payload::WechatApp { .. }
                        | Payload::BrowserSession { .. } => Err(Error::Target),
                    })
                    .await
            };
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if !ran && !matches!(platforms, Platforms::X) {
            return Err(Error::NotFound);
        }
        Ok(total)
    }
}

async fn collect_x(
    x: &X,
    credentials: &credentials::Store,
    credential_id: &str,
    monitoring: &MonitoringStore,
    day: time::Date,
    total: &mut Collection,
) -> Result<(), Error> {
    use super::store::{Account, Post};
    use credentials::{Actor, TargetAction};

    credentials
        .use_x_member(
            x,
            &Actor::system(),
            credential_id,
            TargetAction::MonitoringFetch,
            async |payload| {
                let Payload::XMember {
                    access_token,
                    user_id,
                    ..
                } = payload
                else {
                    return Err(Error::Target);
                };
                let user = x.user(access_token, true).await?;
                if user.id != *user_id {
                    return Err(Error::Target);
                }
                let label = format!("x:{user_id}");
                let snapshot_date = day.to_string();
                let account = Account {
                    platform: "x".into(),
                    actor_id: user.id,
                    handle: label.clone(),
                    label: label.clone(),
                    followers: user
                        .public_metrics
                        .as_ref()
                        .and_then(|m| count(m.followers_count)),
                    posts_count: user
                        .public_metrics
                        .as_ref()
                        .and_then(UserMetrics::post_count),
                    snapshot_date: snapshot_date.clone(),
                    collected_at: total.collected_at.clone(),
                };
                let receipt_times: BTreeMap<_, _> =
                    credentials.x_posts(user_id).await?.into_iter().collect();
                let ids: Vec<_> = receipt_times.keys().map(String::as_str).collect();
                let mut snapshots = Vec::new();
                for batch in ids.chunks(100) {
                    for post in x.owned_posts(access_token, user_id, batch).await? {
                        let url = format!("https://x.com/i/web/status/{}", post.id);
                        let metrics = post.public_metrics.as_ref();
                        snapshots.push((
                            Post {
                                published_at: receipt_times.get(&post.id).cloned(),
                                id: post.id,
                                platform: "x".into(),
                                uri: url.clone(),
                                actor_id: user_id.clone(),
                                handle: label.clone(),
                                product_slug: None,
                                label: None,
                                title: None,
                                text_excerpt: None,
                                url,
                                snapshot_date: snapshot_date.clone(),
                                collected_at: total.collected_at.clone(),
                                views: metrics.and_then(|m| count(m.impression_count)),
                                likes: metrics.and_then(|m| count(m.like_count)),
                                reposts: metrics.and_then(PostMetrics::repost_count),
                                replies: metrics.and_then(|m| count(m.reply_count)),
                                quotes: metrics.and_then(|m| count(m.quote_count)),
                                unreplied_comments_count: None,
                            },
                            None,
                        ));
                    }
                }
                monitoring.save_social(&account, &snapshots).await?;
                total.accounts += 1;
                total.posts += snapshots.len();
                Ok(())
            },
        )
        .await
}

fn usable(credential: &Credential) -> bool {
    matches!(credential.status.as_str(), "valid" | "expiring")
}

async fn validate_tracked_paths<'a>(
    platforms: Platforms,
    credentials: &credentials::Store,
    selected: &[Credential],
    specs: &'a [String],
) -> Result<BTreeMap<&'a str, Vec<&'a str>>, Error> {
    let mut tracked = BTreeMap::<_, Vec<_>>::new();
    if specs.is_empty() {
        return Ok(tracked);
    }
    if platforms.provider("vercel").is_none() {
        return Err(Error::Invalid);
    }
    for spec in specs {
        let (project, path) = spec.split_once('=').ok_or(Error::Invalid)?;
        if project.is_empty() || !vercel::is_request_path(path) {
            return Err(Error::Invalid);
        }
        tracked.entry(project).or_default().push(path);
    }
    // Validate the entire submission before persisting paths for any project.
    let mut enrolled = BTreeSet::new();
    for row in selected
        .iter()
        .filter(|row| row.provider == "vercel" && usable(row))
    {
        let project = credentials
            .use_monitoring(&row.id, Provider::Vercel, async |payload| {
                let Payload::Vercel {
                    project_id, token, ..
                } = payload
                else {
                    return Err(Error::Target);
                };
                if tracked
                    .values()
                    .flatten()
                    .any(|path| path.contains(token.as_str()))
                {
                    return Err(Error::Invalid);
                }
                Ok(project_id.clone())
            })
            .await?;
        enrolled.insert(project);
    }
    if tracked.keys().any(|project| !enrolled.contains(*project)) {
        return Err(Error::Invalid);
    }
    Ok(tracked)
}

async fn confirmed_bluesky_posts(
    business: &BusinessStore,
) -> Result<BTreeMap<String, Option<String>>, Error> {
    let mut posts = BTreeMap::new();
    let Some(workspace) = business
        .read_workspace(LOCAL_WORKSPACE_ID)
        .await
        .map_err(|_| Error::Database)?
    else {
        return Ok(posts);
    };
    for published in publish::status_filtered(&workspace, None, None, Some("bluesky")) {
        let Some(url) = published
            .public_url
            .filter(|_| published.state == "confirmed_public")
        else {
            continue;
        };
        let title = if let Some(article_id) = published.article_id {
            match workspace
                .articles
                .iter()
                .find(|article| article.id == article_id)
            {
                Some(article) => Some(article.title.clone()),
                None => business
                    .get_article(&article_id)
                    .await
                    .map_err(|_| Error::Database)?
                    .map(|article| article.title),
            }
        } else {
            None
        };
        posts.insert(url, title);
    }
    Ok(posts)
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
    read_response(response).await
}

async fn read_response<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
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

use super::{Collection, Endpoint, MonitoringStore, count, read, read_response};
use crate::{credentials::Error, monitoring::store::PageView};
use reqwest::{RequestBuilder, StatusCode};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use time::{Date, Duration};

const ANALYTICS_LIMIT: usize = 100;
const BACKFILL_BATCH_SIZE: usize = 10;
const BACKFILL_PATH_LIMIT: usize = 50;

pub(super) struct Target<'a> {
    pub token: &'a str,
    pub project_id: &'a str,
    pub team_id: Option<&'a str>,
}

impl Target<'_> {
    fn scope(&self, mut request: RequestBuilder) -> RequestBuilder {
        if let Some(team) = self.team_id {
            request = request.query(&[("teamId", team)]);
        }
        request.bearer_auth(self.token)
    }
}

impl Endpoint {
    pub(super) async fn collect_vercel(
        &self,
        monitoring: &MonitoringStore,
        target: Target<'_>,
        day: Date,
        total: &mut Collection,
        track_paths: &[&str],
    ) -> Result<(), Error> {
        let window_day = day
            .checked_sub(Duration::days(1))
            .ok_or(Error::Invalid)?
            .to_string();
        let window_start = day
            .checked_sub(Duration::days(7))
            .ok_or(Error::Invalid)?
            .to_string();
        let snapshot_date = day.to_string();
        let until = format!("{window_day}T23:59:59.999Z");
        let project: Project =
            read(target.scope(self.get(&format!("/v9/projects/{}", target.project_id)))).await?;
        if project.id != target.project_id
            || target
                .team_id
                .is_some_and(|team| project.account_id.as_deref() != Some(team))
        {
            return Err(Error::Target);
        }
        if project.name.is_empty()
            || !project
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
            || project.name.contains(target.token)
        {
            return Err(Error::ProviderUnavailable);
        }
        if track_paths.iter().any(|path| path.contains(target.token)) {
            return Err(Error::Invalid);
        }
        monitoring
            .track_vercel_paths(&project.id, track_paths)
            .await?;
        let project_slug = monitoring
            .register_vercel_project(&project.id, &project.name, &total.collected_at)
            .await?;

        let (daily, weekly) = tokio::try_join!(
            self.analytics(&target, &window_day, &until, None),
            self.analytics(&target, &window_start, &until, None)
        )?;
        // The provider can include an aggregate row such as "Others" in the limit.
        let weekly_at_limit = weekly.data.len() >= ANALYTICS_LIMIT;
        let daily = daily.paths();
        let mut weekly = weekly.paths();
        if weekly_at_limit {
            let tracked = monitoring.explicit_vercel_paths(&project.id).await?;
            let candidates: BTreeSet<_> = daily
                .keys()
                .chain(&tracked)
                .map(String::as_str)
                .filter(|path| {
                    !weekly.contains_key(*path)
                        && is_request_path(path)
                        && !path.contains('\'')
                        && !path.contains(target.token)
                })
                .collect();
            let candidates: Vec<_> = candidates.into_iter().take(BACKFILL_PATH_LIMIT).collect();
            for batch in candidates.chunks(BACKFILL_BATCH_SIZE) {
                let filter = batch
                    .iter()
                    .map(|path| format!("requestPath eq '{path}'"))
                    .collect::<Vec<_>>()
                    .join(" or ");
                let backfill = self
                    .analytics(&target, &window_start, &until, Some(&filter))
                    .await?;
                for row in backfill.data {
                    if batch.contains(&row.request_path.as_str()) {
                        weekly.entry(row.request_path.clone()).or_insert(row);
                    }
                }
            }
        }
        let known_paths = monitoring.vercel_paths(&project.id, &snapshot_date).await?;
        let paths: BTreeSet<_> = daily
            .keys()
            .chain(weekly.keys())
            .chain(known_paths.iter())
            .filter(|path| !path.contains(target.token))
            .collect();
        let pages: Vec<_> = paths
            .into_iter()
            .map(|path| {
                let day = daily.get(path);
                let week = weekly.get(path);
                PageView {
                    platform: "vercel".into(),
                    project_id: project.id.clone(),
                    project_slug: project_slug.clone(),
                    project_name: project.name.clone(),
                    request_path: path.clone(),
                    snapshot_date: snapshot_date.clone(),
                    collected_at: total.collected_at.clone(),
                    window_day: window_day.clone(),
                    window_7d_start: window_start.clone(),
                    window_7d_end: window_day.clone(),
                    pageviews_day: count(day.and_then(|row| row.pageviews)),
                    visitors_day: count(day.and_then(|row| row.visitors)),
                    pageviews_7d: count(week.and_then(|row| row.pageviews)),
                    visitors_7d: count(week.and_then(|row| row.visitors)),
                }
            })
            .collect();
        monitoring.save_page_views(&pages).await?;
        total.page_views += pages.len();
        Ok(())
    }

    async fn analytics(
        &self,
        target: &Target<'_>,
        start: &str,
        until: &str,
        filter: Option<&str>,
    ) -> Result<Analytics, Error> {
        let since = format!("{start}T00:00:00.000Z");
        let request = target
            .scope(self.get("/v1/query/web-analytics/visits/aggregate"))
            .query(&[
                ("projectId", target.project_id),
                ("since", since.as_str()),
                ("until", until),
                ("by", "requestPath"),
            ])
            .query(&[("limit", ANALYTICS_LIMIT)]);
        let Some(filter) = filter else {
            return read(request).await;
        };
        let response = request
            .query(&[("filter", filter)])
            .send()
            .await
            .map_err(|_| Error::ProviderUnavailable)?;
        if response.status() == StatusCode::BAD_REQUEST {
            eprintln!("Warning: Vercel rejected a weekly analytics backfill filter (HTTP 400)");
            return Ok(Analytics { data: Vec::new() });
        }
        read_response(response).await
    }
}

pub(super) fn is_request_path(path: &str) -> bool {
    path.starts_with('/') && !path.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: String,
    name: String,
    account_id: Option<String>,
}

#[derive(Deserialize)]
struct Analytics {
    data: Vec<PathCounts>,
}

impl Analytics {
    fn paths(self) -> BTreeMap<String, PathCounts> {
        self.data
            .into_iter()
            .filter(|row| is_request_path(&row.request_path))
            .map(|row| (row.request_path.clone(), row))
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathCounts {
    request_path: String,
    pageviews: Option<i64>,
    visitors: Option<i64>,
}

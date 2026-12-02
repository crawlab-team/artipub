// Portions ported from ArtiPub, Copyright (c) 2019 Crawlab Team.
// Licensed under the BSD-3-Clause License; see THIRD_PARTY_NOTICES.md.
mod approval;
mod bluesky;
mod card;
mod format;
mod github;
mod image;
mod run;
mod workspace;

pub use approval::{CampaignAction, approval_batch, approve_campaign, approved, in_window};
pub use bluesky::Bluesky;
pub use format::{
    ActionRecord, Approval, AspectRatio, Asset, BlueskyImage, BlueskyIntent, BlueskyReply,
    Campaign, ExecutionEntry, ImageIdentity, Intent, Milestone, Plan, PlanItem, RecordStatus,
    ReleaseIntent, RetiredIntent, Step, StrongRef, append_execution, parse_campaign,
};
pub use github::GitHubReleases;
pub use image::ApprovedImage;
pub use run::{
    CampaignCredentials, CampaignResult, reconcile_absent, run_campaign,
    run_campaign_with_credentials,
};
pub use workspace::{
    CampaignStore, campaign_approve, campaign_plan, campaign_status, read_campaign, with_campaign,
};

pub(crate) use approval::bluesky_handle as valid_bluesky_handle;
pub(crate) use approval::valid_bluesky_text;
pub(crate) use bluesky::Evidence as BlueskyEvidence;

pub(crate) fn provider_client(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    builder
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(std::time::Duration::from_secs(15))
}

#[derive(Debug)]
pub(crate) enum BodyError {
    Request(reqwest::Error),
    TooLarge,
}

pub(crate) async fn bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, BodyError> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(BodyError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(BodyError::Request)? {
        if chunk.len() > limit - body.len() {
            return Err(BodyError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn timestamp() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("current time fits RFC 3339")
}

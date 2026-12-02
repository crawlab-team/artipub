use super::{CHANNELS, Error, Result, assets::AssetInput};
use crate::credentials::Provider;
use serde::Deserialize;
use std::collections::HashSet;
use time::{
    Date, OffsetDateTime,
    format_description::well_known::{Iso8601, Rfc3339},
};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub id: Option<String>,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub start_date: String,
    pub end_date: String,
    pub posts: Vec<PostInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PostInput {
    pub id: Option<String>,
    pub seq: u32,
    pub slug: String,
    pub title: String,
    pub target_date: String,
    pub approval_ref: String,
    pub channels: Vec<ChannelInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ChannelInput {
    pub channel: String,
    pub mode: String,
    #[serde(default = "approved")]
    pub status: String,
    #[serde(default)]
    pub copy_text: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub target_url: Option<String>,
    #[serde(default)]
    pub alt_text: String,
    #[serde(default)]
    pub assets: Vec<AssetInput>,
    pub posted_url: Option<String>,
    pub posted_at: Option<String>,
    pub owner_steps: Option<u32>,
    pub pack_steps: Option<u32>,
    #[serde(default)]
    pub notes: String,
}

fn approved() -> String {
    "approved".into()
}

impl Manifest {
    pub(super) fn validate(&self, upsert: bool) -> Result<()> {
        validate_id(&self.slug)?;
        validate_id(self.id.as_deref().unwrap_or(&self.slug))?;
        let start = date(&self.start_date)?;
        let end = date(&self.end_date)?;
        if start > end || self.posts.is_empty() || self.title.trim().is_empty() {
            return Err(Error::invalid(
                "Campaign requires a title, date range and posts",
            ));
        }
        let mut ids = HashSet::new();
        let mut slugs = HashSet::new();
        let mut sequences = HashSet::new();
        for post in &self.posts {
            let id = post.id.as_deref().unwrap_or(&post.slug);
            validate_id(id)?;
            validate_id(&post.slug)?;
            if !ids.insert(id) || !slugs.insert(&post.slug) || !sequences.insert(post.seq) {
                return Err(Error::invalid(
                    "Post IDs, slugs and sequence numbers must be unique within the campaign",
                ));
            }
            if post.seq == 0
                || post.title.trim().is_empty()
                || post.approval_ref.trim().is_empty()
                || !(start..=end).contains(&date(&post.target_date)?)
            {
                return Err(Error::invalid(format!(
                    "Post {} requires a positive sequence, title, approval reference and target date within the campaign",
                    post.slug
                )));
            }
            let mut channels = HashSet::new();
            for item in &post.channels {
                item.validate()?;
                if !channels.insert(item.channel.as_str()) {
                    return Err(Error::invalid(format!(
                        "Duplicate channel {} for post {}",
                        item.channel, post.slug
                    )));
                }
            }
            if !upsert {
                post.require_all_channels()?;
            }
        }
        Ok(())
    }
}

impl PostInput {
    pub(super) fn require_all_channels(&self) -> Result<()> {
        if self.channels.len() != CHANNELS.len() {
            return Err(Error::invalid(format!(
                "Post {} must specify all eight channels",
                self.slug
            )));
        }
        Ok(())
    }
}

impl ChannelInput {
    fn validate(&self) -> Result<()> {
        if !CHANNELS.contains(&self.channel.as_str()) {
            return Err(Error::invalid(format!(
                "Unknown campaign channel: {}",
                self.channel
            )));
        }
        let allowed = match (self.channel.as_str(), self.mode.as_str()) {
            (channel, "prefill") => {
                Provider::parse(channel).is_ok_and(Provider::is_browser_session)
            }
            ("wechat_oa", mode) => mode == "pack",
            ("v2ex", mode) => mode == "manual_only",
            (_, mode) => matches!(mode, "auto" | "pack" | "manual_only"),
        };
        if !allowed {
            return Err(Error::invalid(format!(
                "Invalid mode {} for campaign channel {}",
                self.mode, self.channel
            )));
        }
        if !matches!(
            self.status.as_str(),
            "draft" | "approved" | "posted" | "failed"
        ) {
            return Err(Error::invalid(format!(
                "Invalid status for campaign channel {}",
                self.channel
            )));
        }
        validate_url(self.target_url.as_deref())?;
        validate_url(self.posted_url.as_deref())?;
        match (&self.posted_at, self.status.as_str()) {
            (Some(at), "posted") if OffsetDateTime::parse(at, &Rfc3339).is_ok() => Ok(()),
            (None, status)
                if status != "posted"
                    && self.posted_url.is_none()
                    && self.owner_steps.is_none() =>
            {
                Ok(())
            }
            _ => Err(Error::invalid(format!(
                "Only posted items have publication evidence, and posted_at must be RFC 3339: {}",
                self.channel
            ))),
        }
    }

    pub(super) fn language(&self) -> &'static str {
        match self.channel.as_str() {
            "bluesky" | "x" | "linkedin" => "EN",
            _ => "ZH",
        }
    }
}

fn validate_id(value: &str) -> Result<()> {
    if !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "Invalid campaign or post ID/slug: {value}"
    )))
}

fn date(value: &str) -> Result<Date> {
    let invalid = || Error::invalid(format!("Invalid calendar date {value}; use YYYY-MM-DD"));
    let date = Date::parse(value, &Iso8601::DATE).map_err(|_| invalid())?;
    if date.format(&Iso8601::DATE).ok().as_deref() != Some(value) {
        return Err(invalid());
    }
    Ok(date)
}

pub(super) fn validate_url(value: Option<&str>) -> Result<()> {
    if let Some(value) = value
        && (!value.starts_with("https://")
            || value.contains(|ch: char| ch.is_whitespace() || ch == '\\')
            || !Url::parse(value).is_ok_and(|url| {
                url.host().is_some() && url.username().is_empty() && url.password().is_none()
            }))
    {
        return Err(Error::invalid(
            "Campaign links must be HTTPS URLs without credentials",
        ));
    }
    Ok(())
}

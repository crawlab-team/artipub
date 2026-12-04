mod assets;
mod manifest;
mod prefill;
mod preflight;
mod publish_bluesky;
mod publish_x;
#[cfg(test)]
mod review_tests;

pub use preflight::PreflightReport;
pub use publish_bluesky::{
    BlueskyCampaignPost, BlueskyCampaignPublishError, BlueskyCampaignReceipt, BlueskyReplyReceipt,
    bluesky_campaign_credential, bluesky_reply_approval_hash, publish_bluesky_reply,
};
pub use publish_x::{
    XCampaignPost, XCampaignPublishError, XCampaignReceipt, x_campaign_credential,
};

use assets::{Asset, PublicAsset, StoredAsset, valid_digest};
use manifest::{Manifest, validate_url};
use serde::{Deserialize, Serialize};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::{fs, io, path::Path};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const CHANNELS: [&str; 8] = [
    "bluesky",
    "x",
    "linkedin",
    "wechat_oa",
    "v2ex",
    "juejin",
    "zhihu",
    "xiaohongshu",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("Campaign, post, channel or asset not found")]
    NotFound,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("Campaign database operation failed")]
    Database(#[from] sqlx::Error),
    #[error("Campaign file: {0}")]
    Io(#[from] io::Error),
    #[error("Campaign JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Campaign {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub start_date: String,
    pub end_date: String,
    pub created_at: String,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct Post {
    id: String,
    campaign_id: String,
    seq: i64,
    slug: String,
    title: String,
    target_date: String,
    approval_ref: String,
    status: String,
}

#[derive(Debug, Serialize)]
struct PostDetail {
    #[serde(flatten)]
    post: Post,
    channels: Vec<ChannelItem>,
    owner_steps: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct ChannelState {
    id: String,
    post_id: String,
    channel: String,
    lang: String,
    mode: String,
    status: String,
    copy_text: String,
    previous_copy_text: Option<String>,
    approved_copy_text: Option<String>,
    draft_version: i64,
    hold_reason: Option<String>,
    hold_at: Option<String>,
    revision_note: Option<String>,
    revision_requested_at: Option<String>,
    target_url: Option<String>,
    alt_text: String,
    posted_url: Option<String>,
    posted_at: Option<String>,
    owner_steps: i64,
    pack_steps: i64,
    notes: String,
}

#[derive(sqlx::FromRow)]
struct ChannelRow {
    #[sqlx(flatten)]
    state: ChannelState,
    campaign_id: String,
    tags_json: String,
    assets_json: String,
}

#[derive(Debug, Serialize)]
pub struct ChannelItem {
    #[serde(flatten)]
    state: ChannelState,
    tags: Vec<String>,
    assets: Vec<PublicAsset>,
}

impl TryFrom<ChannelRow> for ChannelItem {
    type Error = serde_json::Error;

    fn try_from(row: ChannelRow) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            state: row.state,
            tags: serde_json::from_str(&row.tags_json)?,
            assets: serde_json::from_str::<Vec<Asset>>(&row.assets_json)?
                .into_iter()
                .map(|asset| asset.into_public(&row.campaign_id))
                .collect(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct CampaignOverview {
    #[serde(flatten)]
    campaign: Campaign,
    #[serde(flatten)]
    progress: Rollup,
}

#[derive(Debug, Serialize)]
pub struct CampaignDetail {
    #[serde(flatten)]
    overview: CampaignOverview,
    posts: Vec<PostDetail>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Rollup {
    pub total_campaigns: i64,
    posts_tracked: i64,
    posts_published: i64,
    channel_items_posted: i64,
    channel_items_pending: i64,
    total_owner_steps: i64,
    avg_owner_steps_per_post: f64,
    automated_channels_count: i64,
    prefill_channels_count: i64,
    non_manual_channels_count: i64,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarkPosted {
    posted_url: Option<String>,
    owner_steps: Option<u32>,
    #[serde(skip)]
    confirmed_publish: bool,
    #[serde(skip)]
    allow_draft: bool,
}

pub(crate) enum Transition {
    MarkPosted(MarkPosted),
    Reopen,
    Approve { draft_version: Option<i64> },
    Hold { reason: String },
    ClearHold,
    RequestRevision { note: String, chips: Vec<String> },
}

pub struct CampaignStore {
    pool: SqlitePool,
}

impl CampaignStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn migrate_review(&self) -> std::result::Result<(), sqlx::Error> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('campaign_channel_items')")
                .fetch_all(&mut *tx)
                .await?;
        for (name, alter_sql) in [
            (
                "previous_copy_text",
                "ALTER TABLE campaign_channel_items ADD COLUMN previous_copy_text TEXT",
            ),
            (
                "approved_copy_text",
                "ALTER TABLE campaign_channel_items ADD COLUMN approved_copy_text TEXT",
            ),
            (
                "draft_version",
                "ALTER TABLE campaign_channel_items ADD COLUMN draft_version INTEGER NOT NULL DEFAULT 1",
            ),
            (
                "hold_reason",
                "ALTER TABLE campaign_channel_items ADD COLUMN hold_reason TEXT",
            ),
            (
                "hold_at",
                "ALTER TABLE campaign_channel_items ADD COLUMN hold_at TEXT",
            ),
            (
                "revision_note",
                "ALTER TABLE campaign_channel_items ADD COLUMN revision_note TEXT",
            ),
            (
                "revision_requested_at",
                "ALTER TABLE campaign_channel_items ADD COLUMN revision_requested_at TEXT",
            ),
        ] {
            if !existing.iter().any(|column| column == name) {
                sqlx::query(alter_sql).execute(&mut *tx).await?;
            }
        }
        tx.commit().await
    }

    pub async fn import(&self, manifest_path: &Path, data_dir: &Path) -> Result<CampaignDetail> {
        self.import_manifest(manifest_path, data_dir, false).await
    }

    pub async fn upsert(&self, manifest_path: &Path, data_dir: &Path) -> Result<CampaignDetail> {
        self.import_manifest(manifest_path, data_dir, true).await
    }

    async fn import_manifest(
        &self,
        manifest_path: &Path,
        data_dir: &Path,
        upsert: bool,
    ) -> Result<CampaignDetail> {
        let manifest: Manifest = serde_json::from_slice(&fs::read(manifest_path)?)?;
        manifest.validate(upsert)?;
        let path = manifest_path.canonicalize()?;
        let directory = path
            .parent()
            .ok_or_else(|| Error::invalid("Missing manifest directory"))?;
        let id = manifest.id.as_deref().unwrap_or(&manifest.slug);
        let now = now();
        let mut tx = self.pool.begin().await?;
        let written = sqlx::query(
            "INSERT INTO campaigns (id, slug, title, description, start_date, end_date, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title, description = excluded.description,
                 start_date = excluded.start_date, end_date = excluded.end_date
             WHERE ? AND campaigns.slug = excluded.slug
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(&manifest.slug)
        .bind(&manifest.title)
        .bind(&manifest.description)
        .bind(&manifest.start_date)
        .bind(&manifest.end_date)
        .bind(&now)
        .bind(upsert)
        .execute(&mut *tx)
        .await?;
        if written.rows_affected() == 0 {
            return Err(Error::Conflict("Campaign ID or slug already exists"));
        }
        if upsert {
            prepare_post_updates(&mut tx, id, &manifest).await?;
        }
        for post in &manifest.posts {
            let post_id = post.id.as_deref().unwrap_or(&post.slug);
            sqlx::query(
                "INSERT INTO campaign_posts (campaign_id, id, seq, slug, title, target_date, approval_ref, status)
                 VALUES (?, ?, ?, ?, ?, ?, ?, 'draft')
                 ON CONFLICT(campaign_id, id) DO UPDATE SET seq = excluded.seq,
                     title = excluded.title, target_date = excluded.target_date,
                     approval_ref = excluded.approval_ref",
            )
            .bind(id)
            .bind(post_id)
            .bind(i64::from(post.seq))
            .bind(&post.slug)
            .bind(&post.title)
            .bind(&post.target_date)
            .bind(&post.approval_ref)
            .execute(&mut *tx)
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_unique_violation() => {
                    Error::Conflict("Post slug or sequence already exists")
                }
                _ => Error::from(error),
            })?;
            for input in &post.channels {
                let existing = if upsert {
                    sqlx::query_as::<_, ChannelState>(
                        "SELECT * FROM campaign_channel_items
                         WHERE campaign_id = ? AND post_id = ? AND channel = ?",
                    )
                    .bind(id)
                    .bind(post_id)
                    .bind(&input.channel)
                    .fetch_optional(&mut *tx)
                    .await?
                } else {
                    None
                };
                if existing
                    .as_ref()
                    .is_some_and(|item| item.status == "posted")
                {
                    continue;
                }
                let status = match &existing {
                    _ if input.status == "posted" => "posted",
                    Some(item) if item.copy_text == input.copy_text => item.status.as_str(),
                    Some(item) if item.status == "approved" || item.revision_note.is_some() => {
                        "draft"
                    }
                    _ => input.status.as_str(),
                };
                let mut assets = Vec::with_capacity(input.assets.len());
                for source in &input.assets {
                    let asset = Asset::import(source, directory, data_dir)?;
                    sqlx::query(
                        "INSERT INTO campaign_assets (campaign_id, id, filename, stored_path, mime_type, size)
                         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(campaign_id, id) DO NOTHING",
                    )
                    .bind(id)
                    .bind(&asset.id)
                    .bind(&asset.filename)
                    .bind(&asset.stored_path)
                    .bind(&asset.mime_type)
                    .bind(asset.size)
                    .execute(&mut *tx)
                    .await?;
                    assets.push(asset);
                }
                let pack_steps = input.pack_steps.unwrap_or(match input.mode.as_str() {
                    "auto" => 0,
                    _ if assets.is_empty() => 2,
                    _ => 3,
                });
                let posted = status == "posted";
                let owner_steps = if posted {
                    input.owner_steps.unwrap_or(0)
                } else {
                    0
                };
                sqlx::query(
                    "INSERT INTO campaign_channel_items (campaign_id, post_id, channel, id, lang, mode, status,
                     copy_text, tags_json, target_url, alt_text, assets_json, posted_url, posted_at,
                     owner_steps, pack_steps, notes, approved_copy_text)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(campaign_id, post_id, channel) DO UPDATE SET
                         previous_copy_text = CASE WHEN copy_text <> excluded.copy_text THEN copy_text ELSE previous_copy_text END,
                         draft_version = draft_version + (copy_text <> excluded.copy_text),
                         revision_note = CASE WHEN copy_text = excluded.copy_text THEN revision_note END,
                         revision_requested_at = CASE WHEN copy_text = excluded.copy_text THEN revision_requested_at END,
                         mode = excluded.mode, status = excluded.status, copy_text = excluded.copy_text,
                         tags_json = excluded.tags_json, target_url = excluded.target_url,
                         alt_text = excluded.alt_text, assets_json = excluded.assets_json,
                         posted_url = excluded.posted_url, posted_at = excluded.posted_at,
                         owner_steps = excluded.owner_steps, pack_steps = excluded.pack_steps,
                         notes = excluded.notes,
                         approved_copy_text = CASE WHEN excluded.status = 'approved'
                             THEN excluded.copy_text ELSE approved_copy_text END",
                )
                .bind(id)
                .bind(post_id)
                .bind(&input.channel)
                .bind(format!("{post_id}:{}", input.channel))
                .bind(input.language())
                .bind(&input.mode)
                .bind(status)
                .bind(&input.copy_text)
                .bind(serde_json::to_string(&input.tags)?)
                .bind(&input.target_url)
                .bind(&input.alt_text)
                .bind(serde_json::to_string(&assets)?)
                .bind(input.posted_url.as_deref().filter(|_| posted))
                .bind(input.posted_at.as_deref().filter(|_| posted))
                .bind(i64::from(owner_steps))
                .bind(i64::from(pack_steps))
                .bind(&input.notes)
                .bind((status == "approved").then_some(input.copy_text.as_str()))
                .execute(&mut *tx)
                .await?;
                if posted {
                    log_friction(
                        &mut tx,
                        (id, post_id, &input.channel),
                        "imported_posted",
                        i64::from(owner_steps),
                        &now,
                    )
                    .await?;
                }
            }
            update_post_status(&mut tx, id, post_id).await?;
        }
        if upsert {
            // Manifest dates are stored in YYYY-MM-DD order.
            let outside_range = sqlx::query_scalar::<_, String>(
                "SELECT id FROM campaign_posts WHERE campaign_id = ?
                 AND (target_date < ? OR target_date > ?) ORDER BY seq LIMIT 1",
            )
            .bind(id)
            .bind(&manifest.start_date)
            .bind(&manifest.end_date)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(post_id) = outside_range {
                return Err(Error::invalid(format!(
                    "Post {post_id} has a target date outside the campaign date range"
                )));
            }
        }
        let detail = Self::read_detail(&mut tx, id).await?;
        tx.commit().await?;
        Ok(detail)
    }

    pub async fn list(&self) -> Result<Vec<CampaignOverview>> {
        let mut tx = self.pool.begin().await?;
        let campaigns =
            sqlx::query_as::<_, Campaign>("SELECT * FROM campaigns ORDER BY start_date DESC, id")
                .fetch_all(&mut *tx)
                .await?;
        let mut overviews = Vec::with_capacity(campaigns.len());
        for campaign in campaigns {
            let progress = rollup(&mut tx, Some(&campaign.id)).await?;
            overviews.push(CampaignOverview { campaign, progress });
        }
        tx.commit().await?;
        Ok(overviews)
    }

    pub async fn detail(&self, id: &str) -> Result<CampaignDetail> {
        let mut tx = self.pool.begin().await?;
        let detail = Self::read_detail(&mut tx, id).await?;
        tx.commit().await?;
        Ok(detail)
    }

    /// Records a founder-confirmed publication, accepting campaign and post IDs or slugs.
    pub async fn mark_posted(
        &self,
        campaign: &str,
        post: &str,
        channel: &str,
        posted_url: Option<String>,
        owner_steps: Option<u32>,
    ) -> Result<ChannelItem> {
        let campaign_id =
            sqlx::query_scalar::<_, String>("SELECT id FROM campaigns WHERE id = ? OR slug = ?")
                .bind(campaign)
                .bind(campaign)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(Error::NotFound)?;
        let post_id = sqlx::query_scalar::<_, String>(
            "SELECT id FROM campaign_posts WHERE campaign_id = ? AND (id = ? OR slug = ?)",
        )
        .bind(&campaign_id)
        .bind(post)
        .bind(post)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)?;
        self.transition(
            (&campaign_id, &post_id, channel),
            Transition::MarkPosted(MarkPosted {
                posted_url,
                owner_steps,
                ..MarkPosted::default()
            }),
        )
        .await
    }

    async fn read_detail(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<CampaignDetail> {
        let campaign = sqlx::query_as::<_, Campaign>("SELECT * FROM campaigns WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Error::NotFound)?;
        let posts = sqlx::query_as::<_, Post>(
            "SELECT * FROM campaign_posts WHERE campaign_id = ? ORDER BY seq",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        let rows = sqlx::query_as::<_, ChannelRow>(
            "SELECT item.* FROM campaign_channel_items item
             JOIN campaign_posts post ON item.campaign_id = post.campaign_id AND item.post_id = post.id
             WHERE item.campaign_id = ? ORDER BY post.seq",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        let progress = rollup(tx, Some(id)).await?;

        let mut rows = rows.into_iter().peekable();
        let posts = posts
            .into_iter()
            .map(|post| {
                let mut channels = Vec::<ChannelItem>::with_capacity(CHANNELS.len());
                while let Some(row) = rows.next_if(|row| row.state.post_id == post.id) {
                    channels.push(row.try_into()?);
                }
                channels.sort_by_key(|item| {
                    CHANNELS
                        .iter()
                        .position(|channel| *channel == item.state.channel)
                });
                let owner_steps = channels.iter().map(|item| item.state.owner_steps).sum();
                Ok(PostDetail {
                    post,
                    channels,
                    owner_steps,
                })
            })
            .collect::<Result<_>>()?;
        Ok(CampaignDetail {
            overview: CampaignOverview { campaign, progress },
            posts,
        })
    }

    pub(crate) async fn transition(
        &self,
        ids: (&str, &str, &str),
        transition: Transition,
    ) -> Result<ChannelItem> {
        let (campaign, post, channel) = ids;
        let now = now();
        if !matches!(transition, Transition::MarkPosted(_) | Transition::Reopen) {
            return self.review_transition(ids, transition, &now).await;
        }
        let mut tx = self.pool.begin().await?;
        let (row, event, unchanged) = match &transition {
            Transition::MarkPosted(input) => {
                validate_url(input.posted_url.as_deref())?;
                let row = sqlx::query_as::<_, ChannelRow>(
                    "UPDATE campaign_channel_items SET status = 'posted', posted_url = ?, posted_at = ?,
                        owner_steps = coalesce(?, pack_steps)
                     WHERE campaign_id = ? AND post_id = ? AND channel = ?
                        AND (status IN ('approved', 'failed') OR (? AND status = 'draft'))
                     RETURNING *",
                )
                .bind(input.posted_url.as_deref())
                .bind(&now)
                .bind(input.owner_steps.map(i64::from))
                .bind(campaign)
                .bind(post)
                .bind(channel)
                .bind(input.allow_draft)
                .fetch_optional(&mut *tx)
                .await?;
                (row, "mark_posted", "posted")
            }
            Transition::Reopen => {
                let row = sqlx::query_as::<_, ChannelRow>(
                    "UPDATE campaign_channel_items SET status = 'approved', posted_url = NULL,
                        posted_at = NULL, owner_steps = 0
                     WHERE campaign_id = ? AND post_id = ? AND channel = ? AND status = 'posted'
                     RETURNING *",
                )
                .bind(campaign)
                .bind(post)
                .bind(channel)
                .fetch_optional(&mut *tx)
                .await?;
                (row, "reopen", "approved")
            }
            _ => unreachable!(),
        };
        let row = if let Some(row) = row {
            update_post_status(&mut tx, campaign, post).await?;
            log_friction(&mut tx, ids, event, row.state.owner_steps, &now).await?;
            row
        } else {
            let row = sqlx::query_as::<_, ChannelRow>(
                "SELECT * FROM campaign_channel_items WHERE campaign_id = ? AND post_id = ? AND channel = ?",
            )
            .bind(campaign)
            .bind(post)
            .bind(channel)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::NotFound)?;
            if row.state.status != unchanged {
                return Err(Error::Conflict(
                    "Channel is not in a state that permits this action",
                ));
            }
            if let Transition::MarkPosted(input) = &transition
                && input.confirmed_publish
                && row.state.posted_url != input.posted_url
            {
                return Err(Error::Conflict(
                    "Campaign item already has different publication evidence",
                ));
            }
            row
        };
        let item = row.try_into()?;
        tx.commit().await?;
        Ok(item)
    }

    async fn review_transition(
        &self,
        (campaign, post, channel): (&str, &str, &str),
        transition: Transition,
        now: &str,
    ) -> Result<ChannelItem> {
        // Serialize the decision with imports and publication state changes.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut row = sqlx::query_as::<_, ChannelRow>(
            "SELECT * FROM campaign_channel_items WHERE campaign_id = ? AND post_id = ? AND channel = ?",
        )
        .bind(campaign)
        .bind(post)
        .bind(channel)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;
        let item = &mut row.state;
        if item.status == "posted" {
            return Err(Error::Conflict("Posted channels cannot be reviewed"));
        }
        let previous_status = item.status.clone();
        match transition {
            Transition::Approve { draft_version } => {
                if draft_version.is_some_and(|version| version != item.draft_version) {
                    return Err(Error::Conflict(
                        "Copy changed. Review the latest draft before approving.",
                    ));
                }
                if item.hold_reason.is_some() {
                    return Err(Error::Conflict("Clear the hold before approving"));
                }
                let limit = match channel {
                    "bluesky" => Some(300),
                    "x" => Some(280),
                    _ => None,
                };
                if let Some(limit) = limit
                    && item.copy_text.chars().count() > limit
                {
                    return Err(Error::invalid(format!(
                        "Copy exceeds the {limit}-character limit"
                    )));
                }
                item.status = "approved".into();
                item.approved_copy_text = Some(item.copy_text.clone());
                item.revision_note = None;
                item.revision_requested_at = None;
            }
            Transition::Hold { reason } => {
                if !matches!(
                    reason.as_str(),
                    "Timing" | "Wording" | "Waiting on launch" | "Platform gate"
                ) {
                    return Err(Error::invalid("Invalid hold reason"));
                }
                item.hold_reason = Some(reason);
                item.hold_at = Some(now.into());
            }
            Transition::ClearHold => {
                item.hold_reason = None;
                item.hold_at = None;
            }
            Transition::RequestRevision { note, chips } => {
                let note = chips
                    .iter()
                    .map(String::as_str)
                    .chain(std::iter::once(note.as_str()))
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                if note.is_empty() || note.chars().count() > 300 {
                    return Err(Error::invalid(
                        "Enter a revision request of 1 to 300 characters",
                    ));
                }
                item.revision_note = Some(note);
                item.revision_requested_at = Some(now.into());
                if item.status == "approved" {
                    item.status = "draft".into();
                }
            }
            Transition::MarkPosted(_) | Transition::Reopen => unreachable!(),
        }
        sqlx::query(
            "UPDATE campaign_channel_items SET status = ?, approved_copy_text = ?,
                 hold_reason = ?, hold_at = ?, revision_note = ?, revision_requested_at = ?
             WHERE campaign_id = ? AND post_id = ? AND channel = ?",
        )
        .bind(&item.status)
        .bind(&item.approved_copy_text)
        .bind(&item.hold_reason)
        .bind(&item.hold_at)
        .bind(&item.revision_note)
        .bind(&item.revision_requested_at)
        .bind(campaign)
        .bind(post)
        .bind(channel)
        .execute(&mut *tx)
        .await?;
        if previous_status != item.status {
            update_post_status(&mut tx, campaign, post).await?;
        }
        let item = row.try_into()?;
        tx.commit().await?;
        Ok(item)
    }

    pub(crate) async fn asset(&self, campaign: &str, id: &str) -> Result<StoredAsset> {
        if !valid_digest(id) {
            return Err(Error::NotFound);
        }
        sqlx::query_as(
            "SELECT filename, stored_path, mime_type, size FROM campaign_assets
             WHERE campaign_id = ? AND id = ?",
        )
        .bind(campaign)
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)
    }
}

fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .expect("UTC timestamp")
}

async fn prepare_post_updates(
    tx: &mut Transaction<'_, Sqlite>,
    campaign: &str,
    manifest: &Manifest,
) -> Result<()> {
    for post in &manifest.posts {
        let id = post.id.as_deref().unwrap_or(&post.slug);
        let existing = sqlx::query_as::<_, (String, i64)>(
            "SELECT slug, seq FROM campaign_posts WHERE campaign_id = ? AND id = ?",
        )
        .bind(campaign)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
        let Some((slug, seq)) = existing else {
            post.require_all_channels()?;
            continue;
        };
        if slug != post.slug {
            return Err(Error::Conflict("Post ID or slug already exists"));
        }
        if seq != i64::from(post.seq) {
            // Free the previous sequence for another post, including during swaps.
            sqlx::query("UPDATE campaign_posts SET seq = ? WHERE campaign_id = ? AND id = ?")
                .bind(i64::from(u32::MAX) + seq)
                .bind(campaign)
                .bind(id)
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(())
}

async fn update_post_status(
    tx: &mut Transaction<'_, Sqlite>,
    campaign: &str,
    post: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE campaign_posts SET status = (
            SELECT CASE
                WHEN count(*) FILTER (WHERE status = 'posted') > 0 THEN 'posted'
                WHEN count(*) FILTER (WHERE status = 'approved') > 0 THEN 'approved'
                WHEN count(*) FILTER (WHERE status = 'failed') > 0 THEN 'failed'
                ELSE 'draft'
            END
            FROM campaign_channel_items WHERE campaign_id = ?1 AND post_id = ?2
         ) WHERE campaign_id = ?1 AND id = ?2",
    )
    .bind(campaign)
    .bind(post)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn log_friction(
    tx: &mut Transaction<'_, Sqlite>,
    (campaign, post, channel): (&str, &str, &str),
    action: &str,
    steps: i64,
    at: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO campaign_friction_counts (campaign_id, post_id, channel, action, owner_steps, recorded_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(campaign).bind(post).bind(channel).bind(action).bind(steps).bind(at)
    .execute(&mut **tx).await?;
    Ok(())
}

pub(crate) async fn rollup(
    tx: &mut Transaction<'_, Sqlite>,
    campaign: Option<&str>,
) -> std::result::Result<Rollup, sqlx::Error> {
    sqlx::query_as(
        "WITH items AS (
            SELECT * FROM campaign_channel_items WHERE ?1 IS NULL OR campaign_id = ?1
         ), post_totals AS (
            SELECT count(*) AS tracked, count(*) FILTER (WHERE status = 'posted') AS published
            FROM campaign_posts WHERE ?1 IS NULL OR campaign_id = ?1
         )
         SELECT (SELECT count(*) FROM campaigns WHERE ?1 IS NULL OR id = ?1) AS total_campaigns,
                tracked AS posts_tracked,
                published AS posts_published,
                count(*) FILTER (WHERE status = 'posted') AS channel_items_posted,
                count(*) FILTER (WHERE status != 'posted') AS channel_items_pending,
                coalesce(sum(owner_steps), 0) AS total_owner_steps,
                coalesce(CAST(sum(owner_steps) AS REAL) / nullif(tracked, 0), 0.0) AS avg_owner_steps_per_post,
                count(DISTINCT channel) FILTER (WHERE mode = 'auto') AS automated_channels_count,
                count(DISTINCT channel) FILTER (WHERE mode = 'prefill') AS prefill_channels_count,
                count(DISTINCT channel) FILTER (WHERE mode IN ('auto', 'prefill')) AS non_manual_channels_count
         FROM post_totals LEFT JOIN items ON true GROUP BY tracked, published",
    )
    .bind(campaign)
    .fetch_one(&mut **tx).await
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub(crate) struct PublicationEvent {
    pub(crate) id: String,
    pub(crate) campaign_id: String,
    pub(crate) campaign_slug: String,
    pub(crate) post_id: String,
    pub(crate) post_slug: String,
    pub(crate) title: String,
    pub(crate) channel: String,
    pub(crate) lang: String,
    pub(crate) mode: String,
    pub(crate) status: String,
    pub(crate) target_url: Option<String>,
    pub(crate) posted_url: Option<String>,
    pub(crate) posted_at: Option<String>,
}

pub(crate) async fn publications(
    tx: &mut Transaction<'_, Sqlite>,
) -> std::result::Result<Vec<PublicationEvent>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id, i.campaign_id, c.slug AS campaign_slug, i.post_id,
                p.slug AS post_slug, p.title, i.channel, i.lang, i.mode, i.status,
                i.target_url, i.posted_url, i.posted_at
         FROM campaign_channel_items i
         JOIN campaign_posts p ON p.campaign_id = i.campaign_id AND p.id = i.post_id
         JOIN campaigns c ON c.id = i.campaign_id
         WHERE i.status = 'posted'
         ORDER BY i.posted_at DESC, i.campaign_id, i.post_id, i.channel",
    )
    .fetch_all(&mut **tx)
    .await
}

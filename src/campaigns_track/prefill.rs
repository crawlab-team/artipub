use super::{CampaignStore, Error, Result, assets::Asset, valid_digest};
use crate::{browser_runner::Draft, credentials::Provider};
use std::{fs, path::Path};

impl CampaignStore {
    pub async fn prefill_draft(
        &self,
        campaign_slug: &str,
        post_slug: &str,
        provider: Provider,
        data_dir: &Path,
        allow_draft: bool,
        allow_held: bool,
    ) -> Result<Draft> {
        if !provider.is_browser_session() {
            return Err(Error::invalid(
                "Unsupported campaign browser prefill channel",
            ));
        }
        let item = sqlx::query_as::<_, PrefillItem>(
            "SELECT post.title, item.copy_text, item.tags_json, item.assets_json, item.status, item.notes
             FROM campaign_channel_items item
             JOIN campaign_posts post ON post.campaign_id = item.campaign_id AND post.id = item.post_id
             JOIN campaigns campaign ON campaign.id = item.campaign_id
             WHERE campaign.slug = ? AND post.slug = ? AND item.channel = ?",
        )
        .bind(campaign_slug)
        .bind(post_slug)
        .bind(provider.as_str())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)?;
        item.into_draft(data_dir, allow_draft, allow_held)
    }
}

#[derive(sqlx::FromRow)]
struct PrefillItem {
    title: String,
    copy_text: String,
    tags_json: String,
    assets_json: String,
    status: String,
    notes: String,
}

impl PrefillItem {
    fn into_draft(self, data_dir: &Path, allow_draft: bool, allow_held: bool) -> Result<Draft> {
        if self.status == "posted" {
            return Err(Error::invalid("Refusing to prefill a posted campaign item"));
        }
        if self.status == "draft" && !allow_draft {
            return Err(Error::invalid(
                "Campaign item is a draft. Pass --allow-draft to prefill it.",
            ));
        }
        if !allow_held && self.notes.lines().any(hold_note) {
            return Err(Error::invalid(
                "Campaign item is on hold. Pass --allow-held to prefill it.",
            ));
        }
        let assets = serde_json::from_str::<Vec<Asset>>(&self.assets_json)?;
        let directory = std::path::absolute(data_dir)?.join("files");
        let images = assets
            .into_iter()
            .map(|asset| {
                let path = directory.join(&asset.id);
                if !valid_digest(&asset.id) || asset.stored_path != format!("files/{}", asset.id) {
                    return Err(Error::invalid(format!(
                        "Invalid campaign asset path: {}",
                        asset.relative_path
                    )));
                }
                if !fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.is_dir())
                    || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
                {
                    return Err(Error::invalid(format!(
                        "Campaign asset is missing or not a regular file: {}",
                        path.display()
                    )));
                }
                Ok(path)
            })
            .collect::<Result<_>>()?;
        Ok(Draft {
            title: self.title,
            body: self.copy_text,
            tags: serde_json::from_str(&self.tags_json)?,
            images,
        })
    }
}

fn hold_note(line: &str) -> bool {
    let note = line.trim().to_ascii_lowercase();
    let (marker, _) = note.split_once(':').unwrap_or((&note, ""));
    matches!(marker.trim(), "hold" | "held" | "on hold" | "operator hold")
        || matches!(note.as_str(), "status: hold" | "status: held")
        || note.starts_with("[hold]")
        || note.starts_with("[held]")
}

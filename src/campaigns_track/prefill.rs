use super::{CampaignStore, Error, Result, assets::Asset, valid_digest};
use crate::{browser_runner::Draft, credentials::Provider};
use regex::Regex;
use std::{
    fs,
    path::Path,
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
};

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
            "SELECT post.title, item.*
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
    #[sqlx(default)]
    hold_reason: Option<String>,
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
        if !allow_held && (self.hold_reason.is_some() || self.notes.lines().any(hold_note)) {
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

pub(super) fn hold_note(line: &str) -> bool {
    static HOLD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)
            ^status\s*:\s*(?:hold|held|on\s+hold)(?:$|[^\p{Alphabetic}\p{N}])
            | ^(?:hold|held|on\s+hold|operator\s+hold)
                (?:$|\s*[:(—–-]|\s+(?:until|pending|for)(?:$|[^\p{Alphabetic}\p{N}]))
            | ^on\s+hold\s+
            | (?:^|[.!?,;:。！？、，；—–]|\s-\s)\s*(?:\[(?:hold|held)\]|(?:hold|held)\s*:)",
        )
        .expect("hold note pattern")
    });
    let note = line
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '*' | '•'))
        .trim_end()
        .replace('：', ":");
    HOLD.is_match(&note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BusinessStore, storage::sha256};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "kirzner-prefill-test-{}-{}-{nonce}",
                std::process::id(),
                NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn resolves_staged_slugs_and_detects_missing_assets() {
        let data = Fixture::new();
        let first = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC").unwrap();
        let second = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaHAAAAFEAMERbpc7AAAAAElFTkSuQmCC").unwrap();
        fs::write(data.0.join("first.png"), &first).unwrap();
        fs::write(data.0.join("second.png"), &second).unwrap();
        let manifest_path = data.0.join("campaign.json");
        let channels = super::super::CHANNELS.map(|channel| {
            let mut item = json!({
                "channel": channel,
                "mode": if channel == "v2ex" { "manual_only" } else { "pack" },
                "copy_text": "Synthetic channel body",
                "tags": ["#second", "#first"],
            });
            if channel == "xiaohongshu" {
                item["assets"] = json!([{"path": "second.png"}, {"path": "first.png"}]);
            }
            item
        });
        let manifest = json!({
            "id": "campaign-id",
            "slug": "warmup",
            "title": "Synthetic campaign",
            "start_date": "2026-12-02",
            "end_date": "2026-12-02",
            "posts": [{
                "id": "post-id", "slug": "first-post", "seq": 1,
                "title": "Synthetic post", "target_date": "2026-12-02",
                "approval_ref": "synthetic-review", "channels": channels,
            }],
        });
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let business = BusinessStore::connect("sqlite::memory:").await.unwrap();
        let store = business.campaign_store();
        store.import(&manifest_path, &data.0).await.unwrap();
        let resolve = || {
            store.prefill_draft(
                "warmup",
                "first-post",
                Provider::Xiaohongshu,
                &data.0,
                false,
                false,
            )
        };

        let draft = resolve().await.unwrap();
        assert_eq!(draft.title, "Synthetic post");
        assert_eq!(draft.body, "Synthetic channel body");
        assert_eq!(draft.tags, ["#second", "#first"]);
        let files = std::path::absolute(&data.0).unwrap().join("files");
        let missing = files.join(sha256(&first));
        assert_eq!(draft.images, [files.join(sha256(&second)), missing.clone()]);

        fs::remove_file(&missing).unwrap();
        let error = resolve().await.err().expect("missing asset must fail");
        assert!(error.to_string().contains("Campaign asset is missing"));
        assert!(error.to_string().contains(missing.to_str().unwrap()));
    }

    #[test]
    fn explicit_hold_notes_are_detected() {
        for note in [
            "Status: hold",
            "Status: held — waiting for review",
            "Status: on hold (pending screenshots)",
            "Status：held",
            "Hold pending review",
            "Held until 2026-12-05",
            "Hold - awaiting review",
            "Hold — do not post",
            "Hold for review",
            "Hold：等待审核",
            "- Hold: awaiting review",
            "* On hold – awaiting review",
            "On hold because screenshots are missing",
            "• Operator hold (legal review)",
            "Operator hold until tomorrow",
            "Updated cover. Hold: await sign-off",
            "Updated cover; held: awaiting review",
            "Updated cover. [Hold] awaiting approval",
            "Updated cover。 [Held] awaiting approval",
            "Updated cover - [hold] awaiting approval",
        ] {
            assert!(hold_note(note), "missed hold note {note:?}");
        }
        for note in [
            "Review held yesterday",
            "Threshold passed",
            "Status: holder",
            "Holdings pending review",
            "Hold format instructions",
            "Updated cover. Review held yesterday",
        ] {
            assert!(!hold_note(note), "normal note treated as a hold: {note:?}");
        }
    }

    #[tokio::test]
    async fn prefill_rejects_non_browser_provider() {
        let business = BusinessStore::connect("sqlite::memory:").await.unwrap();
        let result = business
            .campaign_store()
            .prefill_draft(
                "warmup",
                "first-post",
                Provider::Bluesky,
                Path::new("."),
                false,
                false,
            )
            .await;
        assert!(matches!(result, Err(Error::Invalid(message)) if message.contains("Unsupported")));
    }

    #[test]
    fn guards_apply_to_the_selected_channel() {
        let resolve = |status: &str, notes: &str, allow_draft, allow_held| {
            PrefillItem {
                title: "Synthetic post".into(),
                copy_text: "Synthetic body".into(),
                tags_json: "[]".into(),
                assets_json: "[]".into(),
                status: status.into(),
                notes: notes.into(),
                hold_reason: None,
            }
            .into_draft(Path::new("."), allow_draft, allow_held)
        };

        assert!(
            matches!(resolve("posted", "", true, true), Err(Error::Invalid(message)) if message.contains("posted"))
        );
        assert!(
            matches!(resolve("draft", "", false, true), Err(Error::Invalid(message)) if message.contains("--allow-draft"))
        );
        assert!(
            matches!(resolve("draft", "Operator hold: review", true, false), Err(Error::Invalid(message)) if message.contains("--allow-held"))
        );
        assert!(resolve("draft", "Status: held", true, true).is_ok());
        assert!(resolve("approved", "Review held yesterday", false, false).is_ok());
    }
}

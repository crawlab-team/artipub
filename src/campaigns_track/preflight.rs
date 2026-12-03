use super::{
    CampaignStore, Error, Result,
    assets::{Asset, StoredAsset},
    prefill::hold_note,
};
use crate::credentials::Provider;
use serde::Serialize;
use sqlx::{Sqlite, Transaction};
use std::{fmt, path::Path};
use unicode_segmentation::UnicodeSegmentation;

const BLUESKY_IMAGE_LIMIT: usize = 950_000;

impl CampaignStore {
    pub async fn preflight(
        &self,
        campaign_slug: &str,
        post_slug: Option<&str>,
        data_dir: &Path,
    ) -> Result<PreflightReport> {
        let mut tx = self.pool.begin().await?;
        let campaign_id = sqlx::query_scalar::<_, String>(
            "SELECT id FROM campaigns WHERE slug = ?1 AND (
                ?2 IS NULL OR EXISTS (
                    SELECT 1 FROM campaign_posts WHERE campaign_id = campaigns.id AND slug = ?2
                )
            )",
        )
        .bind(campaign_slug)
        .bind(post_slug)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;
        let rows = sqlx::query_as::<_, PreflightItem>(
            "SELECT post.slug AS post, item.*
             FROM campaign_posts post
             JOIN campaign_channel_items item ON item.campaign_id = post.campaign_id
                 AND item.post_id = post.id
             WHERE post.campaign_id = ?1 AND (?2 IS NULL OR post.slug = ?2)
             ORDER BY post.seq, item.channel",
        )
        .bind(campaign_id)
        .bind(post_slug)
        .fetch_all(&mut *tx)
        .await?;
        let credentials = active_credentials(&mut tx).await?;
        tx.commit().await?;

        let mut report = PreflightReport {
            campaign: campaign_slug.into(),
            post: post_slug.map(str::to_owned),
            summary: Summary::default(),
            items: Vec::with_capacity(rows.len()),
        };
        for row in rows {
            report.push(row.check(data_dir, &credentials));
        }
        Ok(report)
    }
}

async fn active_credentials(tx: &mut Transaction<'_, Sqlite>) -> Result<Vec<(String, String)>> {
    // X and LinkedIn OAuth app registrations cannot publish as a member.
    Ok(sqlx::query_as(
        "WITH current_credentials AS (
             SELECT c.provider, c.kind, c.expires_at, b.account
             FROM credentials c LEFT JOIN credential_account_bindings b
               ON b.credential_id = c.id AND b.provider = c.provider
             WHERE c.status IN ('valid', 'expiring') AND c.current_version IS NOT NULL
         )
         SELECT DISTINCT c.provider, c.kind FROM current_credentials c
         WHERE (c.provider NOT IN ('x', 'linkedin') OR c.account IS NOT 'oauth:app')
           AND (c.expires_at IS NULL OR julianday(c.expires_at) > julianday('now') OR (
               c.provider = 'x' AND julianday(c.expires_at) <= julianday('now') AND EXISTS (
                   SELECT 1 FROM current_credentials app
                   WHERE app.provider = 'x' AND app.kind = 'oauth_token' AND app.account = 'oauth:app'
                     AND (app.expires_at IS NULL OR julianday(app.expires_at) > julianday('now'))
               )
           ))",
    )
    .fetch_all(&mut **tx)
    .await?)
}

#[derive(Debug, Serialize)]
pub struct PreflightReport {
    campaign: String,
    post: Option<String>,
    summary: Summary,
    items: Vec<ItemReport>,
}

impl PreflightReport {
    pub fn has_blocking_errors(&self) -> bool {
        self.summary.blocking_errors > 0
    }

    fn push(&mut self, item: ItemReport) {
        match item.classification {
            Classification::Ready => self.summary.ready += 1,
            Classification::Blocked => self.summary.blocked += 1,
            Classification::Held => self.summary.held += 1,
            Classification::Draft => self.summary.draft += 1,
            Classification::Posted => self.summary.posted += 1,
        }
        for finding in &item.findings {
            match finding.severity {
                Severity::Error => {
                    self.summary.errors += 1;
                    if item.classification == Classification::Blocked && item.status == "approved" {
                        self.summary.blocking_errors += 1;
                    }
                }
                Severity::Warning => self.summary.warnings += 1,
            }
        }
        self.items.push(item);
    }
}

impl fmt::Display for PreflightReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let summary = &self.summary;
        write!(f, "Campaign preflight for {}", self.campaign)?;
        if let Some(post) = &self.post {
            write!(f, " / {post}")?;
        }
        writeln!(
            f,
            "\n{} ready, {} blocked, {} held, {} draft, {} posted | {} errors ({} blocking), {} warnings",
            summary.ready,
            summary.blocked,
            summary.held,
            summary.draft,
            summary.posted,
            summary.errors,
            summary.blocking_errors,
            summary.warnings,
        )?;
        for item in &self.items {
            let status = match item.classification {
                Classification::Ready => "ready",
                Classification::Blocked => "blocked",
                Classification::Held => "held",
                Classification::Draft => "draft — awaiting approval",
                Classification::Posted => "posted — skipped",
            };
            writeln!(f, "{} / {} — {status}", item.post, item.channel)?;
            if let Some(note) = &item.hold_note {
                writeln!(f, "  Hold note {note:?}")?;
            }
            for finding in &item.findings {
                let severity = match finding.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                };
                writeln!(f, "  {severity} — {}", finding.message)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default, Serialize)]
struct Summary {
    ready: usize,
    blocked: usize,
    held: usize,
    draft: usize,
    posted: usize,
    errors: usize,
    blocking_errors: usize,
    warnings: usize,
}

#[derive(Debug, Serialize)]
struct ItemReport {
    post: String,
    channel: String,
    status: String,
    classification: Classification,
    hold_note: Option<String>,
    findings: Vec<Finding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Classification {
    Ready,
    Blocked,
    Held,
    Draft,
    Posted,
}

#[derive(Debug, Serialize)]
struct Finding {
    severity: Severity,
    code: &'static str,
    message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Severity {
    Error,
    Warning,
}

#[derive(sqlx::FromRow)]
struct PreflightItem {
    post: String,
    channel: String,
    mode: String,
    status: String,
    copy_text: String,
    alt_text: String,
    assets_json: String,
    notes: String,
    #[sqlx(default)]
    hold_reason: Option<String>,
}

impl PreflightItem {
    fn check(self, data_dir: &Path, credentials: &[(String, String)]) -> ItemReport {
        let hold_note = self.hold_reason.clone().or_else(|| {
            self.notes
                .lines()
                .find(|line| hold_note(line))
                .map(|line| line.trim().to_owned())
        });
        let mut findings = Vec::new();
        if self.status != "posted" {
            self.check_copy(&mut findings);
            self.check_assets(data_dir, &mut findings);
            self.check_credential(credentials, &mut findings);
            if self.status == "failed" {
                findings.push(Finding::error(
                    "previously_failed",
                    "Campaign channel status is failed",
                ));
            }
        }
        let classification = match self.status.as_str() {
            "posted" => Classification::Posted,
            _ if hold_note.is_some() => Classification::Held,
            "draft" => Classification::Draft,
            _ if findings
                .iter()
                .any(|finding| finding.severity == Severity::Error) =>
            {
                Classification::Blocked
            }
            _ => Classification::Ready,
        };
        ItemReport {
            post: self.post,
            channel: self.channel,
            status: self.status,
            classification,
            hold_note,
            findings,
        }
    }

    fn check_copy(&self, findings: &mut Vec<Finding>) {
        if self.status != "draft" && self.copy_text.trim().is_empty() {
            findings.push(Finding::error("empty_body", "Post body is empty"));
        }
        if self.channel == "bluesky" && self.copy_text.len() > 3000 {
            findings.push(Finding::error(
                "body_too_many_bytes",
                format!(
                    "Post body has {} UTF-8 bytes, exceeding the limit of 3000",
                    self.copy_text.len()
                ),
            ));
        }
        let (length, limit, unit) = match self.channel.as_str() {
            "bluesky" => (self.copy_text.graphemes(true).count(), 300, "graphemes"),
            "x" => {
                // Use the same Unicode weights as x::publish::within_text_limit.
                let weight = self
                    .copy_text
                    .chars()
                    .map(|ch| match ch as u32 {
                        0..=0x10ff | 0x2000..=0x200d | 0x2010..=0x201f | 0x2032..=0x2037 => 1,
                        _ => 2,
                    })
                    .sum::<usize>();
                (weight, 280, "weighted characters")
            }
            _ => return,
        };
        if length > limit {
            findings.push(Finding::error(
                "body_too_long",
                format!("Post body has {length} {unit}, exceeding the limit of {limit}"),
            ));
        }
    }

    fn check_assets(&self, data_dir: &Path, findings: &mut Vec<Finding>) {
        let Ok(assets) = serde_json::from_str::<Vec<Asset>>(&self.assets_json) else {
            findings.push(Finding::error(
                "invalid_assets",
                "Stored image list is invalid",
            ));
            return;
        };
        if matches!(self.channel.as_str(), "bluesky" | "x") && assets.len() > 4 {
            findings.push(Finding::error(
                "too_many_images",
                format!("Post has {} images, exceeding the limit of 4", assets.len()),
            ));
        }
        let check_alt = matches!(self.channel.as_str(), "bluesky" | "x" | "juejin");
        for asset in assets {
            if check_alt && asset.alt_text.trim().is_empty() && self.alt_text.trim().is_empty() {
                findings.push(Finding {
                    severity: Severity::Warning,
                    code: "blank_alt_text",
                    message: format!("Image {:?} has blank alt text", asset.relative_path),
                });
            }
            if asset.sha256 != asset.id {
                findings.push(Finding::error(
                    "invalid_asset",
                    format!(
                        "Image {:?} has a stored SHA-256 that differs from its ID",
                        asset.relative_path
                    ),
                ));
                continue;
            }
            let stored = StoredAsset {
                filename: asset.filename,
                stored_path: asset.stored_path,
                mime_type: asset.mime_type,
                size: asset.size,
            };
            match stored.read(data_dir, &asset.id) {
                Ok(bytes) if self.channel == "bluesky" && bytes.len() > BLUESKY_IMAGE_LIMIT => {
                    findings.push(Finding::error(
                        "image_too_large",
                        format!(
                            "Image {:?} is {} bytes, exceeding the Bluesky limit of {BLUESKY_IMAGE_LIMIT}",
                            asset.relative_path,
                            bytes.len()
                        ),
                    ));
                }
                Ok(_) => {}
                Err(_) => findings.push(Finding::error(
                    "invalid_asset",
                    format!(
                        "Image {:?} is missing or failed local path, size, or integrity validation",
                        asset.relative_path
                    ),
                )),
            }
        }
    }

    fn check_credential(&self, credentials: &[(String, String)], findings: &mut Vec<Finding>) {
        if self.mode == "manual_only" {
            return;
        }
        let Ok(provider) = Provider::parse(&self.channel) else {
            return;
        };
        if credentials
            .iter()
            .any(|(name, kind)| name == provider.as_str() && kind == provider.kind())
        {
            return;
        }
        if provider.is_browser_session() {
            findings.push(Finding {
                severity: Severity::Warning,
                code: "missing_browser_session",
                message: "No active browser session in the credential store".into(),
            });
        } else {
            findings.push(Finding::error(
                "missing_credential",
                "No active publishing credential in the credential store",
            ));
        }
    }
}

impl Finding {
    fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BusinessStore,
        campaigns_track::CHANNELS,
        credentials::{
            Actor, Payload,
            crypto::{Keys, MasterKey, random},
            providers::{Verification, VerifiedIdentity},
        },
        storage::sha256,
    };
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::json;
    use std::{fs, path::PathBuf};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let suffix = URL_SAFE_NO_PAD.encode(random::<16>().unwrap());
            let path = std::env::temp_dir().join(format!("kirzner-preflight-{suffix}"));
            fs::create_dir_all(path.join("files")).unwrap();
            Self(path)
        }

        fn image(&self, size: usize, alt_text: &str) -> Asset {
            // Synthetic WebP container with a VP8L header for the local validator.
            let mut bytes = vec![0; size];
            bytes[..4].copy_from_slice(b"RIFF");
            bytes[4..8].copy_from_slice(&u32::try_from(size - 8).unwrap().to_le_bytes());
            bytes[8..16].copy_from_slice(b"WEBPVP8L");
            bytes[16..20].copy_from_slice(&u32::try_from(size - 20).unwrap().to_le_bytes());
            bytes[20] = 0x2f;
            let id = sha256(&bytes);
            let stored_path = format!("files/{id}");
            fs::write(self.0.join(&stored_path), bytes).unwrap();
            Asset {
                sha256: id.clone(),
                id,
                filename: "synthetic.webp".into(),
                relative_path: "synthetic.webp".into(),
                stored_path,
                mime_type: "image/webp".into(),
                width: 1,
                height: 1,
                size: i64::try_from(size).unwrap(),
                alt_text: alt_text.into(),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn item(channel: &str, status: &str) -> PreflightItem {
        PreflightItem {
            post: "synthetic-post".into(),
            channel: channel.into(),
            mode: "auto".into(),
            status: status.into(),
            copy_text: "Synthetic post body".into(),
            alt_text: String::new(),
            assets_json: "[]".into(),
            notes: String::new(),
            hold_reason: None,
        }
    }

    #[test]
    fn bluesky_checks_graphemes_at_the_limit() {
        let mut item = item("bluesky", "approved");
        item.copy_text = "e\u{301}".repeat(300);
        let mut findings = Vec::new();
        item.check_copy(&mut findings);
        assert!(findings.is_empty());

        item.copy_text.push('x');
        item.check_copy(&mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "body_too_long");
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn bluesky_checks_utf8_bytes_independently_of_graphemes() {
        let mut item = item("bluesky", "approved");
        item.copy_text = format!("aa{}", "\u{301}".repeat(1499));
        let mut findings = Vec::new();
        item.check_copy(&mut findings);
        assert!(findings.is_empty());

        item.copy_text.push('\u{301}');
        item.check_copy(&mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "body_too_many_bytes");
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn x_checks_weighted_characters_and_image_count_at_the_limit() {
        let data = Scratch::new();
        let image = data.image(26, "Synthetic image description");
        let mut item = item("x", "approved");
        item.copy_text = format!("{}🙂", "a".repeat(278));
        item.assets_json = serde_json::to_string(&[&image; 4]).unwrap();
        let mut findings = Vec::new();
        item.check_copy(&mut findings);
        item.check_assets(&data.0, &mut findings);
        assert!(findings.is_empty());

        item.copy_text.insert(0, 'a');
        item.assets_json = serde_json::to_string(&[&image; 5]).unwrap();
        item.check_copy(&mut findings);
        item.check_assets(&data.0, &mut findings);
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].code, "body_too_long");
        assert_eq!(findings[1].code, "too_many_images");
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == Severity::Error)
        );
    }

    #[test]
    fn bluesky_checks_image_count_and_size_at_the_limit() {
        let data = Scratch::new();
        let mut item = item("bluesky", "approved");
        let at_limit = data.image(BLUESKY_IMAGE_LIMIT, "Synthetic image description");
        let mut assets = vec![&at_limit; 4];
        item.assets_json = serde_json::to_string(&assets).unwrap();
        let mut findings = Vec::new();
        item.check_assets(&data.0, &mut findings);
        assert!(findings.is_empty());

        let over_limit = data.image(BLUESKY_IMAGE_LIMIT + 1, "Synthetic image description");
        assets.push(&over_limit);
        item.assets_json = serde_json::to_string(&assets).unwrap();
        item.check_assets(&data.0, &mut findings);
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].code, "too_many_images");
        assert_eq!(findings[1].code, "image_too_large");
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == Severity::Error)
        );
    }

    #[test]
    fn missing_image_is_an_error_and_blank_alt_text_is_a_warning() {
        let data = Scratch::new();
        let image = data.image(26, " ");
        let mut item = item("juejin", "approved");
        item.assets_json = serde_json::to_string(&[&image]).unwrap();
        let mut findings = Vec::new();
        item.check_assets(&data.0, &mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "blank_alt_text");
        assert_eq!(findings[0].severity, Severity::Warning);

        fs::remove_file(data.0.join(image.stored_path)).unwrap();
        item.alt_text = "Channel fallback description".into();
        findings.clear();
        item.check_assets(&data.0, &mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "invalid_asset");
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn rejects_mismatched_asset_digest_even_when_the_file_is_valid() {
        let data = Scratch::new();
        let mut image = data.image(26, "Synthetic image description");
        image.sha256 = "0".repeat(64);
        let mut item = item("bluesky", "approved");
        item.assets_json = serde_json::to_string(&[image]).unwrap();
        let mut findings = Vec::new();
        item.check_assets(&data.0, &mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "invalid_asset");
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn only_approved_items_without_a_hold_can_fail_readiness() {
        let mut report = PreflightReport {
            campaign: "synthetic".into(),
            post: None,
            summary: Summary::default(),
            items: Vec::new(),
        };
        let checked = |status, notes: &str| {
            let mut item = item("bluesky", status);
            item.notes = notes.into();
            item.check(Path::new("."), &[])
        };

        let held = checked("approved", "Synthetic note\n• Status：on hold (review)");
        assert_eq!(held.classification, Classification::Held);
        assert_eq!(
            held.hold_note.as_deref(),
            Some("• Status：on hold (review)")
        );
        report.push(held);
        for (status, expected) in [
            ("draft", Classification::Draft),
            ("posted", Classification::Posted),
            ("failed", Classification::Blocked),
        ] {
            let channel = checked(status, "");
            assert_eq!(channel.classification, expected);
            report.push(channel);
        }
        assert_eq!(report.summary.errors, 4);
        assert!(!report.has_blocking_errors());

        let approved = checked("approved", "Review held yesterday");
        assert_eq!(approved.classification, Classification::Blocked);
        assert!(approved.hold_note.is_none());
        report.push(approved);
        assert_eq!(report.summary.blocking_errors, 1);
        assert!(report.has_blocking_errors());
    }

    #[tokio::test]
    async fn expired_x_member_requires_an_active_oauth_app() {
        let business = BusinessStore::connect("sqlite::memory:").await.unwrap();
        let campaigns = business.campaign_store();
        // Synthetic member metadata and a placeholder envelope. Preflight only reads metadata.
        let mut tx = campaigns.pool.begin().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO credentials (id, provider, account_label, kind, status, expires_at,
                                      current_version, created_at, updated_at)
             VALUES ('synthetic-member', 'x', 'Synthetic member', 'oauth_token', 'expiring',
                     '2000-01-01T00:00:00Z', 1, '', '');
             INSERT INTO credential_versions (credential_id, version, kek_id, payload_kek_id,
                                              cipher_alg, dek_nonce, wrapped_dek, payload_nonce,
                                              ciphertext, created_at)
             VALUES ('synthetic-member', 1, 'synthetic', 'synthetic', 'aes-256-gcm',
                     zeroblob(12), zeroblob(48), zeroblob(12), zeroblob(17), '');
             INSERT INTO credential_account_bindings (credential_id, provider, account)
             VALUES ('synthetic-member', 'x', '1234');",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let check = || async {
            let mut tx = campaigns.pool.begin().await.unwrap();
            let credentials = active_credentials(&mut tx).await.unwrap();
            tx.commit().await.unwrap();
            item("x", "approved").check(Path::new("."), &credentials)
        };
        let missing = check().await;
        assert_eq!(missing.classification, Classification::Blocked);
        assert_eq!(missing.findings[0].code, "missing_credential");

        let key = MasterKey::parse(&"01".repeat(32)).unwrap();
        let store = business
            .credential_database()
            .open(Keys::new(key, None).unwrap())
            .await
            .unwrap();
        let app = store
            .import_x_app(
                &Actor::system(),
                br#"{"client_id":"fixture","client_secret":"synthetic"}"#,
            )
            .await
            .unwrap();
        assert_eq!(check().await.classification, Classification::Ready);

        sqlx::query("UPDATE credentials SET expires_at = ? WHERE id = ?")
            .bind("2000-01-01T00:00:00Z")
            .bind(app.id)
            .execute(&campaigns.pool)
            .await
            .unwrap();
        let expired = check().await;
        assert_eq!(expired.classification, Classification::Blocked);
        assert_eq!(expired.findings[0].code, "missing_credential");
    }

    #[tokio::test]
    async fn reads_selected_posts_and_current_credential_metadata() {
        let data = Scratch::new();
        let url = format!("sqlite://{}", data.0.join("kirzner.sqlite3").display());
        let business = BusinessStore::connect(&url).await.unwrap();
        let manifest_path = data.0.join("campaign.json");
        let channels = CHANNELS.map(|channel| {
            json!({
                "channel": channel,
                "mode": match channel {
                    "v2ex" => "manual_only",
                    "bluesky" | "x" | "linkedin" => "auto",
                    _ => "pack",
                },
                "copy_text": "Synthetic body",
            })
        });
        let posts = [(1, "first"), (2, "second")].map(|(seq, slug)| {
            json!({
                "seq": seq, "slug": slug, "title": "Synthetic post",
                "target_date": "2026-12-02", "approval_ref": "synthetic-approval",
                "channels": channels,
            })
        });
        fs::write(
            &manifest_path,
            serde_json::to_vec(&json!({
                "id": "campaign-id", "slug": "synthetic",
                "title": "Synthetic campaign", "start_date": "2026-12-02",
                "end_date": "2026-12-02", "posts": posts,
            }))
            .unwrap(),
        )
        .unwrap();
        let writable = business.campaign_store();
        writable.import(&manifest_path, &data.0).await.unwrap();
        let readonly = BusinessStore::connect_readonly(&url)
            .await
            .unwrap()
            .campaign_store();
        let check = |post| readonly.preflight("synthetic", post, &data.0);
        let all = check(None).await.unwrap();
        assert_eq!(all.items.len(), 16);
        assert_eq!(all.summary.blocking_errors, 6);
        assert_eq!(all.summary.warnings, 8);
        assert!(matches!(check(Some("unknown")).await, Err(Error::NotFound)));

        let key = MasterKey::parse(&"01".repeat(32)).unwrap();
        let store = business
            .credential_database()
            .open(Keys::new(key, None).unwrap())
            .await
            .unwrap();
        let actor = Actor::system();
        let bluesky = store
            .create(
                &actor,
                &Payload::Bluesky {
                    identifier: "synthetic.bsky.social".into(),
                    password: "fixture-password".into(),
                },
                &Verification {
                    identity: VerifiedIdentity::Bluesky {
                        handle: "synthetic.bsky.social".into(),
                    },
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        store
            .import_x_app(
                &actor,
                br#"{"client_id":"fixture","client_secret":"synthetic"}"#,
            )
            .await
            .unwrap();
        store
            .import_browser_session(
                &actor,
                Provider::Zhihu,
                "fixture",
                br#"{
                    "cookies":[{"name":"synthetic","value":"fixture","domain":".zhihu.com",
                        "path":"/","expires":-1,"httpOnly":true,"secure":true,"sameSite":"Lax"}],
                    "origins":[]
                }"#,
            )
            .await
            .unwrap();

        let selected = check(Some("second")).await.unwrap();
        assert_eq!(selected.items.len(), 8);
        assert!(selected.items.iter().all(|item| item.post == "second"));
        assert_eq!(selected.summary.blocking_errors, 2);
        assert_eq!(selected.summary.warnings, 3);
        assert!(selected.items.iter().any(|item| {
            item.channel == "bluesky" && item.classification == Classification::Ready
        }));
        assert!(
            selected.items.iter().any(|item| {
                item.channel == "x" && item.classification == Classification::Blocked
            })
        );

        sqlx::query("UPDATE credentials SET status = 'expiring', expires_at = ? WHERE id = ?")
            .bind("2000-01-01T00:00:00.000Z")
            .bind(bluesky.id)
            .execute(&writable.pool)
            .await
            .unwrap();
        let expired = check(Some("second")).await.unwrap();
        assert_eq!(expired.summary.blocking_errors, 3);
    }
}

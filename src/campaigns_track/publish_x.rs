use super::{CampaignStore, Error, MarkPosted, Result, Transition, assets, prefill::hold_note};
use crate::{credentials, storage::sha256, x};
use serde::Serialize;
use std::{fs, path::Path};

pub struct XCampaignPost {
    campaign_id: String,
    post_id: String,
    allow_draft: bool,
    publication: x::Publication,
}

impl XCampaignPost {
    pub fn publication(&self) -> &x::Publication {
        &self.publication
    }
}

#[derive(Debug, Serialize)]
pub struct XCampaignReceipt {
    #[serde(flatten)]
    pub x_receipt: x::Receipt,
    pub published_url: String,
}

#[derive(Debug, thiserror::Error)]
pub enum XCampaignPublishError {
    #[error(transparent)]
    Credential(#[from] credentials::Error),
    #[error("Supply an X member credential with --credential <id>")]
    NotMember,
    #[error("No active X member credential. Connect an X account first.")]
    NoActiveMember,
    #[error("Multiple active X member credentials. Pass --credential <id>.")]
    MultipleActiveMembers,
    #[error(transparent)]
    Publish(#[from] x::PublishError),
    #[error(
        "X confirmed post IDs {ids} at {url}. Campaign recording failed: {source}. Record the URL manually without rerunning the publish command.",
        ids = .receipt.x_receipt.tweet_ids.join(", "),
        url = .receipt.published_url
    )]
    Reconcile {
        receipt: XCampaignReceipt,
        #[source]
        source: Error,
    },
}

pub async fn x_campaign_credential(
    store: &credentials::Store,
    id: Option<&str>,
) -> std::result::Result<String, XCampaignPublishError> {
    if id.is_some_and(|id| !credentials::crypto::valid_id(id)) {
        return Err(credentials::Error::Invalid.into());
    }
    let members = store.x_members().await?;
    let is_active = |member: &credentials::Credential| {
        matches!(member.status.as_str(), "valid" | "expiring") && member.current_version.is_some()
    };
    if let Some(id) = id {
        let member = members
            .into_iter()
            .find(|member| member.id == id)
            .ok_or(XCampaignPublishError::NotMember)?;
        if !is_active(&member) {
            return Err(credentials::Error::Unavailable.into());
        }
        return Ok(member.id);
    }
    let mut active = members.into_iter().filter(is_active);
    let member = active.next().ok_or(XCampaignPublishError::NoActiveMember)?;
    if active.next().is_some() {
        return Err(XCampaignPublishError::MultipleActiveMembers);
    }
    Ok(member.id)
}

impl CampaignStore {
    pub async fn resolve_x_post(
        &self,
        campaign_slug: &str,
        post_slug: &str,
        data_dir: &Path,
        allow_draft: bool,
        allow_held: bool,
        reply_to_tweet_id: Option<String>,
    ) -> Result<XCampaignPost> {
        let item = sqlx::query_as::<_, StagedItem>(
            "SELECT item.campaign_id, item.post_id, item.copy_text, item.assets_json,
                    item.status, item.notes
             FROM campaign_channel_items item
             JOIN campaign_posts post ON post.campaign_id = item.campaign_id AND post.id = item.post_id
             JOIN campaigns campaign ON campaign.id = item.campaign_id
             WHERE campaign.slug = ? AND post.slug = ? AND item.channel = 'x'",
        )
        .bind(campaign_slug)
        .bind(post_slug)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)?;
        item.into_publication(data_dir, allow_draft, allow_held, reply_to_tweet_id)
    }

    pub async fn publish_x(
        &self,
        client: &x::X,
        credentials: &credentials::Store,
        actor: &credentials::Actor,
        credential_id: &str,
        post: XCampaignPost,
        hash: &str,
    ) -> std::result::Result<XCampaignReceipt, XCampaignPublishError> {
        let x_receipt = client
            .publish(credentials, actor, credential_id, post.publication(), hash)
            .await?;
        let first = x_receipt
            .tweet_ids
            .first()
            .ok_or_else(|| x::PublishError::from(credentials::Error::XPublishUnknown))?;
        let receipt = XCampaignReceipt {
            published_url: format!("https://x.com/i/status/{first}"),
            x_receipt,
        };
        let result = self
            .transition(
                (&post.campaign_id, &post.post_id, "x"),
                Transition::MarkPosted(MarkPosted {
                    posted_url: Some(receipt.published_url.clone()),
                    confirmed_x: true,
                    allow_draft: post.allow_draft,
                    ..MarkPosted::default()
                }),
            )
            .await;
        match result {
            Ok(_) => Ok(receipt),
            Err(source) => Err(XCampaignPublishError::Reconcile { receipt, source }),
        }
    }
}

#[derive(sqlx::FromRow)]
struct StagedItem {
    campaign_id: String,
    post_id: String,
    copy_text: String,
    assets_json: String,
    status: String,
    notes: String,
}

impl StagedItem {
    fn into_publication(
        self,
        data_dir: &Path,
        allow_draft: bool,
        allow_held: bool,
        reply_to_tweet_id: Option<String>,
    ) -> Result<XCampaignPost> {
        if self.status == "posted" {
            return Err(Error::invalid(
                "Refusing to publish an already-posted campaign item",
            ));
        }
        if self.status == "draft" && !allow_draft {
            return Err(Error::invalid(
                "Campaign item is a draft. Pass --allow-draft to publish it.",
            ));
        }
        if !allow_held && self.notes.lines().any(hold_note) {
            return Err(Error::invalid(
                "Campaign item is on hold. Pass --allow-held to publish it.",
            ));
        }
        if self.copy_text.trim().is_empty() {
            return Err(Error::invalid("Campaign X copy is empty"));
        }
        if !reply_to_tweet_id.as_deref().is_none_or(x::valid_id) {
            return Err(Error::invalid("Invalid --reply-to tweet ID"));
        }
        let directory = std::path::absolute(data_dir)?.join("files");
        let images = serde_json::from_str::<Vec<assets::Asset>>(&self.assets_json)?
            .into_iter()
            .map(|asset| resolve_image(&directory, asset))
            .collect::<Result<_>>()?;
        Ok(XCampaignPost {
            campaign_id: self.campaign_id,
            post_id: self.post_id,
            allow_draft: self.status == "draft",
            publication: x::Publication {
                posts: vec![x::Post {
                    text: self.copy_text,
                    images,
                }],
                reply_to_tweet_id,
            },
        })
    }
}

fn resolve_image(directory: &Path, asset: assets::Asset) -> Result<x::Image> {
    if !assets::valid_digest(&asset.id)
        || asset.sha256 != asset.id
        || asset.stored_path != format!("files/{}", asset.id)
    {
        return Err(Error::invalid(format!(
            "Invalid campaign asset metadata: {}",
            asset.relative_path
        )));
    }
    let path = directory.join(&asset.id);
    if !fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.is_dir())
        || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
    {
        return Err(Error::invalid(format!(
            "Campaign asset is missing or not a regular file: {}",
            path.display()
        )));
    }
    if sha256(&assets::read_image(&path)?) != asset.id {
        return Err(Error::invalid(format!(
            "Campaign asset SHA-256 does not match: {}",
            path.display()
        )));
    }
    if asset.alt_text.trim().is_empty() {
        return Err(Error::invalid(format!(
            "Campaign X asset requires alt text: {}",
            asset.relative_path
        )));
    }
    Ok(x::Image {
        path,
        alt: asset.alt_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_staged_status_hold_and_copy() {
        let resolve = |status: &str, notes: &str, copy: &str, draft, held| {
            StagedItem {
                campaign_id: "campaign-id".into(),
                post_id: "post-id".into(),
                copy_text: copy.into(),
                assets_json: "[]".into(),
                status: status.into(),
                notes: notes.into(),
            }
            .into_publication(Path::new("."), draft, held, Some("10".into()))
        };
        assert!(
            matches!(resolve("posted", "", "Copy", true, true), Err(Error::Invalid(message)) if message.contains("already-posted"))
        );
        assert!(
            matches!(resolve("draft", "", "Copy", false, false), Err(Error::Invalid(message)) if message.contains("--allow-draft"))
        );
        assert!(
            matches!(resolve("approved", "Status: held", "Copy", false, false), Err(Error::Invalid(message)) if message.contains("--allow-held"))
        );
        assert!(
            matches!(resolve("approved", "", "  ", false, false), Err(Error::Invalid(message)) if message.contains("copy is empty"))
        );
        assert!(resolve("draft", "", "Copy", true, false).is_ok());
        let post = resolve("approved", "Status: held", " Copy ", false, true).unwrap();
        assert_eq!(post.publication().posts[0].text, " Copy ");
        assert_eq!(post.publication().reply_to_tweet_id.as_deref(), Some("10"));
    }

    #[test]
    fn rejects_invalid_reply_id_before_loading_assets() {
        let item = StagedItem {
            campaign_id: "campaign-id".into(),
            post_id: "post-id".into(),
            copy_text: "Copy".into(),
            assets_json: "invalid JSON".into(),
            status: "approved".into(),
            notes: String::new(),
        };
        let result = item.into_publication(Path::new("."), false, false, Some("not-an-id".into()));
        assert!(
            matches!(result, Err(Error::Invalid(message)) if message == "Invalid --reply-to tweet ID")
        );
    }

    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new() -> Self {
            let suffix = base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                credentials::crypto::random::<16>().unwrap(),
            );
            let path = std::env::temp_dir().join(format!("kirzner-campaign-x-{suffix}"));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn requires_matching_regular_assets_with_alt_text() {
        let scratch = Scratch::new();
        let files = scratch.0.join("files");
        fs::create_dir(&files).unwrap();
        let bytes = b"\x89PNG\r\n\x1a\nsynthetic fixture";
        let digest = sha256(bytes);
        let path = files.join(&digest);
        let asset = |alt: &str| assets::Asset {
            id: digest.clone(),
            filename: "test.png".into(),
            relative_path: "test.png".into(),
            stored_path: format!("files/{digest}"),
            sha256: digest.clone(),
            mime_type: "image/png".into(),
            width: 1,
            height: 1,
            size: bytes.len() as i64,
            alt_text: alt.into(),
        };
        assert!(
            matches!(resolve_image(&files, asset("Alt")), Err(Error::Invalid(message)) if message.contains("missing"))
        );
        fs::write(&path, b"tampered").unwrap();
        assert!(
            matches!(resolve_image(&files, asset("Alt")), Err(Error::Invalid(message)) if message.contains("SHA-256"))
        );
        fs::write(&path, bytes).unwrap();
        assert!(
            matches!(resolve_image(&files, asset("  ")), Err(Error::Invalid(message)) if message.contains("alt text"))
        );
        let mut incorrect = asset("Alt");
        incorrect.sha256 = "0".repeat(64);
        assert!(
            matches!(resolve_image(&files, incorrect), Err(Error::Invalid(message)) if message.contains("metadata"))
        );
        let image = resolve_image(&files, asset("Alt")).unwrap();
        assert_eq!(image.path, path);
        assert_eq!(image.alt, "Alt");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let elsewhere = scratch.0.join("elsewhere");
            fs::rename(&files, &elsewhere).unwrap();
            symlink(&elsewhere, &files).unwrap();
            assert!(
                matches!(resolve_image(&files, asset("Alt")), Err(Error::Invalid(message)) if message.contains("regular file"))
            );
            fs::remove_file(&files).unwrap();
            fs::create_dir(&files).unwrap();
            symlink(elsewhere.join(digest.clone()), &path).unwrap();
            assert!(
                matches!(resolve_image(&files, asset("Alt")), Err(Error::Invalid(message)) if message.contains("regular file"))
            );
        }
    }
}

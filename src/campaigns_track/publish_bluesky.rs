use super::{CampaignStore, Error, MarkPosted, Result, Transition, assets, prefill::hold_note};
use crate::{
    campaign::{ApprovedImage, BlueskyEvidence, BlueskyImage, BlueskyReply, valid_bluesky_text},
    credentials,
    storage::sha256,
};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct BlueskyCampaignPost {
    campaign_id: String,
    post_id: String,
    allow_draft: bool,
    text: String,
    directory: PathBuf,
    images: Vec<ApprovedImage>,
}

impl BlueskyCampaignPost {
    pub fn approval_hash(&self, credential: &credentials::Credential) -> Result<String> {
        let images: Vec<_> = self.images.iter().map(|image| &image.identity).collect();
        Ok(sha256(&serde_json::to_vec(&(
            "kirzner-campaign-bluesky-v1",
            &self.campaign_id,
            &self.post_id,
            self.allow_draft,
            &credential.id,
            &credential.account_label,
            &self.text,
            images,
        ))?))
    }

    fn request_key(&self) -> Result<String> {
        // Keep the key stable if the item is edited before an earlier write is reconciled.
        let bytes =
            serde_json::to_vec(&("kirzner-campaign-bluesky", &self.campaign_id, &self.post_id))?;
        Ok(format!("sha256:{}", sha256(&bytes)))
    }
}

#[derive(Debug, Serialize)]
pub struct BlueskyCampaignReceipt {
    pub uri: String,
    pub cid: String,
    pub url: String,
    pub approval_hash: String,
    pub campaign_recorded: bool,
}

#[derive(Debug, Serialize)]
pub struct BlueskyReplyReceipt {
    pub uri: String,
    pub cid: String,
    pub url: String,
    pub approval_hash: String,
    pub reply: BlueskyReply,
}

pub fn bluesky_reply_approval_hash(
    credential: &credentials::Credential,
    reply: &BlueskyReply,
    text: &str,
) -> Result<String> {
    if !valid_bluesky_text(text) || !reply.root.valid_external() || !reply.parent.valid_external() {
        return Err(Error::invalid("Invalid Bluesky reply text or reference"));
    }
    let bytes = serde_json::to_vec(&(
        "kirzner-bluesky-reply-v1",
        &credential.id,
        &credential.account_label,
        &reply.root.uri,
        &reply.root.cid,
        &reply.parent.uri,
        &reply.parent.cid,
        text,
    ))?;
    Ok(sha256(&bytes))
}

pub async fn publish_bluesky_reply(
    database: &credentials::Database,
    actor: &credentials::Actor,
    credential: &credentials::Credential,
    reply: BlueskyReply,
    text: &str,
    hash: &str,
) -> PublishResult<BlueskyReplyReceipt> {
    if bluesky_reply_approval_hash(credential, &reply, text)
        .map_err(BlueskyCampaignPublishError::Campaign)?
        != hash
    {
        return Err(BlueskyCampaignPublishError::ApprovalMismatch);
    }
    let request_key_json = serde_json::to_vec(&(
        "kirzner-bluesky-reply-v1",
        &credential.id,
        &reply.root.uri,
        &reply.root.cid,
        &reply.parent.uri,
        &reply.parent.cid,
        text,
    ))
    .map_err(Error::from)?;
    let request_key = format!("sha256:{}", sha256(&request_key_json));
    let store = database
        .open(credentials::crypto::Keys::from_env()?)
        .await?;
    let mut outcome = None;
    let audit = store
        .use_bluesky(
            actor,
            &credential.id,
            &credential.account_label,
            async |client| {
                let result = client
                    .publish_staged_reply(
                        &credential.account_label,
                        text,
                        &request_key,
                        reply.clone(),
                    )
                    .await;
                let status = result
                    .as_ref()
                    .map(|_| ())
                    .map_err(|_| credentials::Error::ProviderUnavailable);
                outcome = Some(result);
                status
            },
        )
        .await;
    match outcome {
        Some(Ok(evidence)) => {
            let receipt = BlueskyReplyReceipt {
                uri: evidence.receipt.uri,
                cid: evidence.receipt.cid,
                url: evidence.url,
                approval_hash: hash.to_owned(),
                reply,
            };
            match audit {
                Ok(()) => Ok(receipt),
                Err(source) => Err(BlueskyCampaignPublishError::ReplyReconcile {
                    receipt: Box::new(receipt),
                    source: Box::new(source),
                }),
            }
        }
        Some(Err(reason)) => Err(BlueskyCampaignPublishError::Publish(reason)),
        None => {
            audit?;
            unreachable!("credential admission must either run the Bluesky operation or fail");
        }
    }
}

impl BlueskyCampaignReceipt {
    fn confirmed(evidence: BlueskyEvidence, hash: &str) -> Self {
        Self {
            uri: evidence.receipt.uri,
            cid: evidence.receipt.cid,
            url: evidence.url,
            approval_hash: hash.into(),
            campaign_recorded: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BlueskyCampaignPublishError {
    #[error(transparent)]
    Credential(#[from] credentials::Error),
    #[error(transparent)]
    Campaign(#[from] Error),
    #[error("Supply a Bluesky app-password credential with --credential <id>")]
    NotBluesky,
    #[error("No active Bluesky app-password credential. Connect a Bluesky account first.")]
    NoActiveBluesky,
    #[error("Multiple active Bluesky app-password credentials. Pass --credential <id>.")]
    MultipleActiveBluesky,
    #[error("Bluesky approval hash does not match the campaign post")]
    ApprovalMismatch,
    #[error("{0}")]
    Publish(String),
    #[error(
        "Bluesky confirmed {uri}, CID {cid}, URL {url}. {source}. Record the URL manually without rerunning the publish command.",
        uri = .receipt.uri,
        cid = .receipt.cid,
        url = .receipt.url,
    )]
    Reconcile {
        receipt: Box<BlueskyCampaignReceipt>,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error(
        "Bluesky confirmed {uri}, CID {cid}, URL {url}. {source}. Preserve this receipt; do not rerun the publish command.",
        uri = .receipt.uri,
        cid = .receipt.cid,
        url = .receipt.url,
    )]
    ReplyReconcile {
        receipt: Box<BlueskyReplyReceipt>,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

type PublishResult<T> = std::result::Result<T, BlueskyCampaignPublishError>;

pub async fn bluesky_campaign_credential(
    database: &credentials::Database,
    id: Option<&str>,
) -> PublishResult<credentials::Credential> {
    if id.is_some_and(|id| !credentials::crypto::valid_id(id)) {
        return Err(credentials::Error::Invalid.into());
    }
    let credentials = database.bluesky_app_passwords().await?;
    let is_active = |credential: &credentials::Credential| {
        matches!(credential.status.as_str(), "valid" | "expiring")
            && credential.current_version.is_some()
    };
    if let Some(id) = id {
        let credential = credentials
            .into_iter()
            .find(|credential| credential.id == id)
            .ok_or(BlueskyCampaignPublishError::NotBluesky)?;
        if !is_active(&credential) {
            return Err(credentials::Error::Unavailable.into());
        }
        return Ok(credential);
    }
    let mut active = credentials.into_iter().filter(is_active);
    let credential = active
        .next()
        .ok_or(BlueskyCampaignPublishError::NoActiveBluesky)?;
    if active.next().is_some() {
        return Err(BlueskyCampaignPublishError::MultipleActiveBluesky);
    }
    Ok(credential)
}

impl CampaignStore {
    pub async fn resolve_bluesky_post(
        &self,
        campaign_slug: &str,
        post_slug: &str,
        data_dir: &Path,
        allow_draft: bool,
        allow_held: bool,
    ) -> Result<BlueskyCampaignPost> {
        let item = sqlx::query_as::<_, StagedItem>(
            "SELECT item.*
             FROM campaign_channel_items item
             JOIN campaign_posts post ON post.campaign_id = item.campaign_id AND post.id = item.post_id
             JOIN campaigns campaign ON campaign.id = item.campaign_id
             WHERE campaign.slug = ? AND post.slug = ? AND item.channel = 'bluesky'",
        )
        .bind(campaign_slug)
        .bind(post_slug)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)?;
        item.into_publication(data_dir, allow_draft, allow_held)
    }

    pub async fn publish_bluesky(
        &self,
        database: &credentials::Database,
        actor: &credentials::Actor,
        credential: &credentials::Credential,
        post: BlueskyCampaignPost,
        hash: &str,
    ) -> PublishResult<BlueskyCampaignReceipt> {
        self.publish_bluesky_with(credential, post, hash, async |post| {
            let request_key = post.request_key()?;
            let store = database
                .open(credentials::crypto::Keys::from_env()?)
                .await?;
            let mut outcome = None;
            let audit = store
                .use_bluesky(
                    actor,
                    &credential.id,
                    &credential.account_label,
                    async |client| {
                        let result = client
                            .publish_staged(
                                &credential.account_label,
                                &post.text,
                                &request_key,
                                &post.directory,
                                &post.images,
                            )
                            .await;
                        let status = result
                            .as_ref()
                            .map(|_| ())
                            .map_err(|_| credentials::Error::ProviderUnavailable);
                        outcome = Some(result);
                        status
                    },
                )
                .await;
            // The network result survives an audit failure after the write.
            match outcome {
                Some(Ok(evidence)) => match audit {
                    Ok(()) => Ok(evidence),
                    Err(source) => Err(BlueskyCampaignPublishError::Reconcile {
                        receipt: Box::new(BlueskyCampaignReceipt::confirmed(evidence, hash)),
                        source: Box::new(source),
                    }),
                },
                Some(Err(reason)) => Err(BlueskyCampaignPublishError::Publish(reason)),
                None => {
                    audit?;
                    unreachable!(
                        "credential admission must either run the Bluesky operation or fail"
                    );
                }
            }
        })
        .await
    }

    async fn publish_bluesky_with(
        &self,
        credential: &credentials::Credential,
        post: BlueskyCampaignPost,
        hash: &str,
        publish: impl AsyncFnOnce(&BlueskyCampaignPost) -> PublishResult<BlueskyEvidence>,
    ) -> PublishResult<BlueskyCampaignReceipt> {
        if post.approval_hash(credential)? != hash {
            return Err(BlueskyCampaignPublishError::ApprovalMismatch);
        }
        let evidence = publish(&post).await?;
        let mut receipt = BlueskyCampaignReceipt::confirmed(evidence, hash);
        let result = self
            .transition(
                (&post.campaign_id, &post.post_id, "bluesky"),
                Transition::MarkPosted(MarkPosted {
                    posted_url: Some(receipt.url.clone()),
                    confirmed_publish: true,
                    allow_draft: post.allow_draft,
                    ..MarkPosted::default()
                }),
            )
            .await;
        match result {
            Ok(_) => {
                receipt.campaign_recorded = true;
                Ok(receipt)
            }
            Err(source) => Err(BlueskyCampaignPublishError::Reconcile {
                receipt: Box::new(receipt),
                source: Box::new(source),
            }),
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
    #[sqlx(default)]
    hold_reason: Option<String>,
}

impl StagedItem {
    fn into_publication(
        self,
        data_dir: &Path,
        allow_draft: bool,
        allow_held: bool,
    ) -> Result<BlueskyCampaignPost> {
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
        if !allow_held && (self.hold_reason.is_some() || self.notes.lines().any(hold_note)) {
            return Err(Error::invalid(
                "Campaign item is on hold. Pass --allow-held to publish it.",
            ));
        }
        if self.copy_text.trim().is_empty() {
            return Err(Error::invalid("Campaign Bluesky copy is empty"));
        }
        if !valid_bluesky_text(&self.copy_text) {
            return Err(Error::invalid(
                "Campaign Bluesky copy must be at most 300 graphemes and 3,000 UTF-8 bytes and contain no NUL",
            ));
        }
        let assets = serde_json::from_str::<Vec<assets::Asset>>(&self.assets_json)?;
        if assets.len() > 4 {
            return Err(Error::invalid(
                "Campaign Bluesky posts support up to 4 images",
            ));
        }
        let directory = std::path::absolute(data_dir)?.join("files");
        let images = assets
            .into_iter()
            .map(|asset| resolve_image(&directory, asset))
            .collect::<Result<_>>()?;
        Ok(BlueskyCampaignPost {
            campaign_id: self.campaign_id,
            post_id: self.post_id,
            allow_draft: self.status == "draft",
            text: self.copy_text,
            directory,
            images,
        })
    }
}

fn resolve_image(directory: &Path, asset: assets::Asset) -> Result<ApprovedImage> {
    asset.checked_content_path(directory)?;
    let image = ApprovedImage::inspect(
        directory,
        &BlueskyImage {
            path: asset.id.clone(),
            alt: asset.alt_text,
            aspect_ratio: None,
        },
    )
    .map_err(Error::invalid)?;
    if image.identity.sha256 != format!("sha256:{}", asset.id) {
        return Err(Error::invalid(format!(
            "Campaign asset SHA-256 does not match: {}",
            asset.relative_path
        )));
    }
    if image.identity.mime_type != asset.mime_type {
        return Err(Error::invalid(format!(
            "Campaign Bluesky asset MIME type does not match: {}",
            asset.relative_path
        )));
    }
    if !image.identity.is_valid() {
        return Err(Error::invalid(format!(
            "Campaign Bluesky asset requires valid image data and alt text: {}",
            asset.relative_path
        )));
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BusinessStore,
        campaign::StrongRef,
        credentials::{
            Actor, Credential, Payload, Store,
            crypto::{Keys, MasterKey},
            providers::{Verification, VerifiedIdentity},
        },
    };
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::fs;

    #[test]
    fn external_reply_hash_requires_valid_refs_and_tracks_approved_fields() {
        let credential = Credential {
            id: "credential-id".into(),
            provider: "bluesky".into(),
            kind: "app_password".into(),
            account_label: "founder.example".into(),
            status: "valid".into(),
            current_version: Some(1),
            expires_at: None,
            last_used_at: None,
            last_checked_at: None,
            last_error_code: None,
            last_error_summary: None,
            created_at: String::new(),
            updated_at: String::new(),
            revoked_at: None,
        };
        let reference = |did: &str| StrongRef {
            uri: format!("at://{did}/app.bsky.feed.post/2222222222222"),
            cid: "bafkreiaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        };
        let reply = BlueskyReply {
            root: reference("did:plc:abcdefgh"),
            parent: reference("did:plc:abcdefgh"),
        };
        let hash = bluesky_reply_approval_hash(&credential, &reply, "hello").unwrap();
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&credential, &reply, "hello!").unwrap()
        );
        let mut changed = reply.clone();
        changed.parent.uri = reference("did:plc:bcdefghi").uri;
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&credential, &changed, "hello").unwrap()
        );
        let mut changed = reply.clone();
        changed.root.uri = reference("did:plc:bcdefghi").uri;
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&credential, &changed, "hello").unwrap()
        );
        let other_cid = "bafkreibaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut changed = reply.clone();
        changed.parent.cid = other_cid.into();
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&credential, &changed, "hello").unwrap()
        );
        let mut changed = reply.clone();
        changed.root.cid = other_cid.into();
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&credential, &changed, "hello").unwrap()
        );
        let mut bad_padding = reply.clone();
        bad_padding.parent.cid.pop();
        bad_padding.parent.cid.push('b');
        assert!(bluesky_reply_approval_hash(&credential, &bad_padding, "hello").is_err());
        let mut changed_credential = credential.clone();
        changed_credential.id.push_str("-other");
        assert_ne!(
            hash,
            bluesky_reply_approval_hash(&changed_credential, &reply, "hello").unwrap()
        );
        let mut changed = reply.clone();
        changed.parent.cid.push('a');
        assert!(bluesky_reply_approval_hash(&credential, &changed, "hello").is_err());
        let mut invalid = reply.clone();
        invalid.parent.uri = "https://example.com/post".into();
        assert!(bluesky_reply_approval_hash(&credential, &invalid, "hello").is_err());
        assert!(bluesky_reply_approval_hash(&credential, &reply, &"a".repeat(301)).is_err());
    }

    #[tokio::test]
    async fn external_reply_approval_mismatch_precedes_key_or_network_use() {
        let business = BusinessStore::connect("sqlite::memory:").await.unwrap();
        let credential = Credential {
            id: "credential-id".into(),
            provider: "bluesky".into(),
            kind: "app_password".into(),
            account_label: "founder.example".into(),
            status: "valid".into(),
            current_version: Some(1),
            expires_at: None,
            last_used_at: None,
            last_checked_at: None,
            last_error_code: None,
            last_error_summary: None,
            created_at: String::new(),
            updated_at: String::new(),
            revoked_at: None,
        };
        let strong_ref = StrongRef {
            uri: "at://did:plc:abcdefgh/app.bsky.feed.post/2222222222222".into(),
            cid: "bafkreiaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        };
        let reply = BlueskyReply {
            root: strong_ref.clone(),
            parent: strong_ref,
        };
        let error = publish_bluesky_reply(
            &business.credential_database(),
            &Actor::system(),
            &credential,
            reply,
            "hello",
            "not-the-approval-hash",
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error,
            BlueskyCampaignPublishError::ApprovalMismatch
        ));
    }

    fn staged(status: &str, notes: &str, copy: &str) -> StagedItem {
        StagedItem {
            campaign_id: "campaign-id".into(),
            post_id: "post-id".into(),
            copy_text: copy.into(),
            assets_json: "[]".into(),
            status: status.into(),
            notes: notes.into(),
            hold_reason: None,
        }
    }

    #[test]
    fn validates_staged_status_hold_and_text() {
        let resolve = |status, notes, copy, draft, held| {
            staged(status, notes, copy).into_publication(Path::new("."), draft, held)
        };
        assert!(
            matches!(resolve("posted", "", "Copy", true, true), Err(Error::Invalid(message)) if message.contains("already-posted"))
        );
        assert!(
            matches!(resolve("draft", "", "Copy", false, false), Err(Error::Invalid(message)) if message.contains("--allow-draft"))
        );
        assert!(resolve("draft", "", "Copy", true, false).is_ok());
        assert!(
            matches!(resolve("approved", "Status: held", "Copy", false, false), Err(Error::Invalid(message)) if message.contains("--allow-held"))
        );
        assert_eq!(
            resolve("approved", "Status: held", " Copy ", false, true)
                .unwrap()
                .text,
            " Copy "
        );
        assert!(
            matches!(resolve("approved", "", "  ", false, false), Err(Error::Invalid(message)) if message.contains("copy is empty"))
        );
        for copy in ["a".repeat(301), format!("a{}", "\u{0301}".repeat(1500))] {
            let result =
                staged("approved", "", &copy).into_publication(Path::new("."), false, false);
            assert!(
                matches!(result, Err(Error::Invalid(message)) if message.contains("300 graphemes"))
            );
        }
        let limit = "👩‍💻".repeat(272);
        assert!(
            staged("approved", "", &limit)
                .into_publication(Path::new("."), false, false)
                .is_ok()
        );
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let suffix = URL_SAFE_NO_PAD.encode(credentials::crypto::random::<16>().unwrap());
            let path = std::env::temp_dir().join(format!("kirzner-campaign-bluesky-{suffix}"));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn png_header() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x01".to_vec();
        bytes.resize(33, 0);
        bytes
    }

    fn asset(bytes: &[u8], alt: &str) -> assets::Asset {
        let id = sha256(bytes);
        assets::Asset {
            stored_path: format!("files/{id}"),
            sha256: id.clone(),
            id,
            filename: "image.png".into(),
            relative_path: "image.png".into(),
            mime_type: "image/png".into(),
            width: 2,
            height: 1,
            size: bytes.len() as i64,
            alt_text: alt.into(),
        }
    }

    #[test]
    fn validates_ordered_assets_and_bluesky_image_rules() {
        let scratch = Scratch::new();
        let files = scratch.0.join("files");
        fs::create_dir(&files).unwrap();
        let bytes = png_header();
        let digest = sha256(&bytes);
        let path = files.join(&digest);
        let mut staged = staged("approved", "", "Copy");
        staged.assets_json = serde_json::to_string(&[0; 5].map(|_| asset(&bytes, "Alt"))).unwrap();
        assert!(
            matches!(staged.into_publication(&scratch.0, false, false), Err(Error::Invalid(message)) if message.contains("up to 4 images"))
        );

        assert!(
            matches!(resolve_image(&files, asset(&bytes, "Alt")), Err(Error::Invalid(message)) if message.contains("missing"))
        );
        let mut tampered = bytes.clone();
        tampered[19] = 3;
        fs::write(&path, tampered).unwrap();
        assert!(
            matches!(resolve_image(&files, asset(&bytes, "Alt")), Err(Error::Invalid(message)) if message.contains("SHA-256"))
        );
        fs::write(&path, &bytes).unwrap();
        assert!(
            matches!(resolve_image(&files, asset(&bytes, " ")), Err(Error::Invalid(message)) if message.contains("alt text"))
        );
        let mut wrong_mime = asset(&bytes, "Alt");
        wrong_mime.mime_type = "image/jpeg".into();
        assert!(
            matches!(resolve_image(&files, wrong_mime), Err(Error::Invalid(message)) if message.contains("MIME type"))
        );
        let mut wrong_path = asset(&bytes, "Alt");
        wrong_path.stored_path = "files/another-file".into();
        assert!(
            matches!(resolve_image(&files, wrong_path), Err(Error::Invalid(message)) if message.contains("metadata"))
        );
        let resolved = resolve_image(&files, asset(&bytes, "Alt")).unwrap();
        assert_eq!(resolved.identity.aspect_ratio.width, 2);
        assert_eq!(resolved.identity.aspect_ratio.height, 1);
        assert_eq!(resolved.identity.alt, "Alt");
        let mut large = bytes.clone();
        large.resize(976_561, 0);
        let oversized = asset(&large, "Alt");
        fs::write(files.join(&oversized.id), large).unwrap();
        assert!(
            matches!(resolve_image(&files, oversized), Err(Error::Invalid(message)) if message.contains("exceeds 976560 bytes"))
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let elsewhere = scratch.0.join("elsewhere");
            fs::rename(&files, &elsewhere).unwrap();
            symlink(&elsewhere, &files).unwrap();
            assert!(resolve_image(&files, asset(&bytes, "Alt")).is_err());
            fs::remove_file(&files).unwrap();
            fs::create_dir(&files).unwrap();
            symlink(elsewhere.join(digest), &path).unwrap();
            assert!(resolve_image(&files, asset(&bytes, "Alt")).is_err());
        }
    }

    async fn fixture() -> (BusinessStore, Store) {
        let business = BusinessStore::connect("sqlite::memory:").await.unwrap();
        let key = MasterKey::parse(&"ab".repeat(32)).unwrap();
        let store = business
            .credential_database()
            .open(Keys::new(key, None).unwrap())
            .await
            .unwrap();
        (business, store)
    }

    async fn account(store: &Store, handle: &str) -> Credential {
        store
            .create(
                &Actor::system(),
                &Payload::Bluesky {
                    identifier: handle.into(),
                    password: "synthetic-app-password".into(),
                },
                &Verification {
                    identity: VerifiedIdentity::Bluesky {
                        handle: handle.into(),
                    },
                    expires_at: None,
                },
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn selects_only_active_bluesky_app_passwords() {
        use BlueskyCampaignPublishError::*;
        let (business, store) = fixture().await;
        let database = business.credential_database();
        let campaigns = business.campaign_store();
        assert!(matches!(
            bluesky_campaign_credential(&database, None).await,
            Err(NoActiveBluesky)
        ));
        let first = account(&store, "first.bsky.social").await;
        assert_eq!(
            bluesky_campaign_credential(&database, None)
                .await
                .unwrap()
                .id,
            first.id
        );
        let second = account(&store, "second.bsky.social").await;
        sqlx::query("UPDATE credentials SET status = 'expiring' WHERE id = ?")
            .bind(&second.id)
            .execute(&campaigns.pool)
            .await
            .unwrap();
        assert!(matches!(
            bluesky_campaign_credential(&database, None).await,
            Err(MultipleActiveBluesky)
        ));
        assert_eq!(
            bluesky_campaign_credential(&database, Some(&second.id))
                .await
                .unwrap()
                .id,
            second.id
        );

        sqlx::query("UPDATE credentials SET status = 'failed' WHERE id = ?")
            .bind(&first.id)
            .execute(&campaigns.pool)
            .await
            .unwrap();
        store.revoke(&Actor::system(), &second.id).await.unwrap();
        for id in [&first.id, &second.id] {
            assert!(matches!(
                bluesky_campaign_credential(&database, Some(id)).await,
                Err(Credential(credentials::Error::Unavailable))
            ));
        }
        assert!(matches!(
            bluesky_campaign_credential(&database, None).await,
            Err(NoActiveBluesky)
        ));
        let github = store
            .create(
                &Actor::system(),
                &Payload::GitHub {
                    token: "synthetic-github-token".into(),
                },
                &Verification {
                    identity: VerifiedIdentity::GitHub {
                        login: "synthetic".into(),
                    },
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            bluesky_campaign_credential(&database, Some(&github.id)).await,
            Err(NotBluesky)
        ));
        assert!(matches!(
            bluesky_campaign_credential(&database, Some("bad-id")).await,
            Err(Credential(credentials::Error::Invalid))
        ));
    }

    async fn seed_post(campaigns: &CampaignStore) {
        sqlx::query(
            "INSERT INTO campaigns VALUES ('campaign-id', 'campaign', 'Title', '', '', '', '')",
        )
        .execute(&campaigns.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO campaign_posts VALUES ('campaign-id', 'post-id', 1, 'post', 'Title', '', '', 'approved')")
            .execute(&campaigns.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO campaign_channel_items
                (campaign_id, post_id, channel, id, lang, mode, status, copy_text, tags_json,
                 alt_text, assets_json, pack_steps, notes)
             VALUES ('campaign-id', 'post-id', 'bluesky', 'channel-id', 'EN', 'auto', 'approved',
                 'Copy', '[]', '', '[]', 0, '')",
        )
        .execute(&campaigns.pool)
        .await
        .unwrap();
    }

    const URI: &str = "at://did:plc:synthetic/app.bsky.feed.post/2222222222222";
    const CID: &str = "bafkreiaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const URL: &str = "https://bsky.app/profile/example.bsky.social/post/2222222222222";

    fn evidence() -> BlueskyEvidence {
        BlueskyEvidence {
            receipt: serde_json::from_value(serde_json::json!({"uri": URI, "cid": CID})).unwrap(),
            url: URL.into(),
        }
    }

    #[tokio::test]
    async fn verifies_hash_then_records_only_confirmed_publication() {
        let (business, store) = fixture().await;
        let campaigns = business.campaign_store();
        seed_post(&campaigns).await;
        let credential = account(&store, "example.bsky.social").await;
        let resolve =
            || campaigns.resolve_bluesky_post("campaign", "post", Path::new("."), false, false);
        let post = resolve().await.unwrap();
        let hash = post.approval_hash(&credential).unwrap();
        assert_eq!(
            resolve().await.unwrap().approval_hash(&credential).unwrap(),
            hash
        );
        let other = account(&store, "other.bsky.social").await;
        assert_ne!(post.approval_hash(&other).unwrap(), hash);
        let edited = staged("approved", "", "Edited copy")
            .into_publication(Path::new("."), false, false)
            .unwrap();
        assert_ne!(edited.approval_hash(&credential).unwrap(), hash);
        assert_eq!(edited.request_key().unwrap(), post.request_key().unwrap());

        let result = campaigns
            .publish_bluesky_with(&credential, post, "wrong", async |_| {
                panic!("hash mismatch must stop dispatch")
            })
            .await;
        assert!(matches!(
            result,
            Err(BlueskyCampaignPublishError::ApprovalMismatch)
        ));

        for status in ["pending", "unverified_view", "conflict", "unknown write"] {
            let result = campaigns
                .publish_bluesky_with(&credential, resolve().await.unwrap(), &hash, async |_| {
                    Err(BlueskyCampaignPublishError::Publish(status.into()))
                })
                .await;
            assert!(
                matches!(result, Err(BlueskyCampaignPublishError::Publish(reason)) if reason == status)
            );
        }

        let receipt = campaigns
            .publish_bluesky_with(&credential, resolve().await.unwrap(), &hash, async |_| {
                Ok(evidence())
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(receipt).unwrap(),
            serde_json::json!({"uri": URI, "cid": CID, "url": URL, "approval_hash": hash, "campaign_recorded": true})
        );
        let row: (String, String, String) =
            sqlx::query_as("SELECT status, posted_url, posted_at FROM campaign_channel_items")
                .fetch_one(&campaigns.pool)
                .await
                .unwrap();
        assert_eq!(row.0, "posted");
        assert_eq!(row.1, URL);
        assert!(
            time::OffsetDateTime::parse(&row.2, &time::format_description::well_known::Rfc3339)
                .is_ok()
        );
        assert!(
            matches!(resolve().await, Err(Error::Invalid(message)) if message.contains("already-posted"))
        );
    }

    #[tokio::test]
    async fn preserves_confirmed_evidence_when_campaign_recording_conflicts() {
        let (business, store) = fixture().await;
        let campaigns = business.campaign_store();
        seed_post(&campaigns).await;
        let credential = account(&store, "example.bsky.social").await;
        let post = campaigns
            .resolve_bluesky_post("campaign", "post", Path::new("."), false, false)
            .await
            .unwrap();
        let hash = post.approval_hash(&credential).unwrap();
        let existing = "https://bsky.app/profile/example.bsky.social/post/2222222222223";
        let result = campaigns
            .publish_bluesky_with(&credential, post, &hash, async |_| {
                campaigns
                    .transition(
                        ("campaign-id", "post-id", "bluesky"),
                        Transition::MarkPosted(MarkPosted {
                            posted_url: Some(existing.into()),
                            ..MarkPosted::default()
                        }),
                    )
                    .await
                    .unwrap();
                Ok(evidence())
            })
            .await;
        let error = result.unwrap_err();
        let message = error.to_string();
        assert!(message.contains(URI) && message.contains(CID) && message.contains(URL));
        let BlueskyCampaignPublishError::Reconcile { receipt, source } = error else {
            panic!("expected reconciliation error");
        };
        assert_eq!(receipt.url, URL);
        assert!(!receipt.campaign_recorded);
        assert!(matches!(
            source.downcast_ref::<Error>(),
            Some(Error::Conflict(_))
        ));
        let url: String = sqlx::query_scalar("SELECT posted_url FROM campaign_channel_items")
            .fetch_one(&campaigns.pool)
            .await
            .unwrap();
        assert_eq!(url, existing);
    }
}

use super::*;
use sqlx::sqlite::SqlitePoolOptions;

async fn legacy_store() -> CampaignStore {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../migrations/sqlite/0004_campaign_tracking.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO campaigns VALUES ('campaign', 'campaign', 'Synthetic campaign', '', '2026-12-01',
             '2026-12-02', '2026-12-01');
         INSERT INTO campaign_posts VALUES ('campaign', 'post', 1, 'post', 'Synthetic post',
             '2026-12-01', 'synthetic-approval', 'draft');
         INSERT INTO campaign_channel_items VALUES
             ('campaign', 'post', 'x', 'item-x', 'EN', 'pack', 'draft', 'Synthetic X copy',
                 '[]', NULL, '', '[]', NULL, NULL, 0, 2, ''),
             ('campaign', 'post', 'bluesky', 'item-bsky', 'EN', 'auto', 'draft', 'Synthetic Bluesky copy',
                 '[]', NULL, '', '[]', NULL, NULL, 0, 0, '');",
    )
    .execute(&pool)
    .await
    .unwrap();
    CampaignStore::new(pool)
}

async fn store() -> CampaignStore {
    let store = legacy_store().await;
    store.migrate_review().await.unwrap();
    store
}

const APPROVE: Transition = Transition::Approve {
    draft_version: None,
};
const X: (&str, &str, &str) = ("campaign", "post", "x");

fn hold(reason: &str) -> Transition {
    Transition::Hold {
        reason: reason.into(),
    }
}

fn revise(note: &str, chips: &[&str]) -> Transition {
    Transition::RequestRevision {
        note: note.into(),
        chips: chips.iter().map(|chip| (*chip).into()).collect(),
    }
}

#[tokio::test]
async fn review_migration_is_additive_and_idempotent() {
    let store = store().await;
    let detail = store.detail("campaign").await.unwrap();
    let old = &detail.posts[0].channels[1].state;
    assert_eq!(old.copy_text, "Synthetic X copy");
    assert_eq!(old.draft_version, 1);
    assert!(old.previous_copy_text.is_none());
    assert!(old.approved_copy_text.is_none());
    assert!(old.hold_reason.is_none() && old.hold_at.is_none());
    assert!(old.revision_note.is_none() && old.revision_requested_at.is_none());

    store.transition(X, hold("Timing")).await.unwrap();
    store.migrate_review().await.unwrap();
    let detail = store.detail("campaign").await.unwrap();
    assert_eq!(
        detail.posts[0].channels[1].state.hold_reason.as_deref(),
        Some("Timing")
    );
}

#[tokio::test]
async fn upsert_imports_posted_manifest_state_and_publication_details() {
    let store = store().await;
    let dir = std::env::temp_dir().join(format!("kirzner-upsert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let manifest_path = dir.join("manifest.json");
    let manifest = serde_json::json!({
        "id":"campaign", "slug":"campaign", "title":"Synthetic campaign",
        "description":"", "start_date":"2026-12-01", "end_date":"2026-12-02",
        "posts":[{"seq":1, "slug":"post", "title":"Synthetic post",
            "target_date":"2026-12-01", "approval_ref":"synthetic-approval",
            "channels":[{"channel":"x", "mode":"pack", "status":"approved",
                "copy_text":"Synthetic X copy"}]}]
    });
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let initial = store.upsert(&manifest_path, &dir).await.unwrap();
    let initial_channel = initial.posts[0]
        .channels
        .iter()
        .find(|channel| channel.state.channel == "x")
        .unwrap();
    assert_ne!(initial_channel.state.status, "posted");

    let mut posted_manifest = manifest;
    posted_manifest["posts"][0]["channels"][0]["status"] = serde_json::json!("posted");
    posted_manifest["posts"][0]["channels"][0]["posted_url"] =
        serde_json::json!("https://example.com/live");
    posted_manifest["posts"][0]["channels"][0]["posted_at"] =
        serde_json::json!("2026-12-01T09:00:00Z");
    posted_manifest["posts"][0]["channels"][0]["owner_steps"] = serde_json::json!(4);
    std::fs::write(
        &manifest_path,
        serde_json::to_vec(&posted_manifest).unwrap(),
    )
    .unwrap();

    let detail = store.upsert(&manifest_path, &dir).await.unwrap();
    let posted = detail.posts[0]
        .channels
        .iter()
        .find(|channel| channel.state.channel == "x")
        .unwrap();
    assert_eq!(posted.state.status, "posted");
    assert_eq!(posted.state.copy_text, "Synthetic X copy");
    assert_eq!(
        posted.state.posted_url.as_deref(),
        Some("https://example.com/live")
    );
    assert_eq!(posted.state.owner_steps, 4);
    assert_eq!(
        posted.state.posted_at.as_deref(),
        Some("2026-12-01T09:00:00Z")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn review_approval_snapshots_copy_and_respects_character_limits() {
    let store = store().await;
    for (channel, limit) in [("x", 280), ("bluesky", 300)] {
        let ids = ("campaign", "post", channel);
        let over = "界".repeat(limit + 1);
        sqlx::query("UPDATE campaign_channel_items SET copy_text = ? WHERE channel = ?")
            .bind(over)
            .bind(channel)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store.transition(ids, APPROVE).await,
            Err(Error::Invalid(_))
        ));
        let copy = "界".repeat(limit);
        sqlx::query("UPDATE campaign_channel_items SET copy_text = ? WHERE channel = ?")
            .bind(&copy)
            .bind(channel)
            .execute(&store.pool)
            .await
            .unwrap();
        store
            .transition(ids, revise("Synthetic revision", &[]))
            .await
            .unwrap();
        let approved = store.transition(ids, APPROVE).await.unwrap().state;
        assert_eq!(approved.status, "approved");
        assert_eq!(approved.approved_copy_text.as_deref(), Some(copy.as_str()));
        assert!(approved.revision_note.is_none() && approved.revision_requested_at.is_none());
    }
}

#[tokio::test]
async fn holds_require_a_reason_and_posted_channels_refuse_review_actions() {
    let store = store().await;
    for reason in ["Timing", "Wording", "Waiting on launch", "Platform gate"] {
        let held = store.transition(X, hold(reason)).await.unwrap().state;
        assert_eq!(held.hold_reason.as_deref(), Some(reason));
        assert!(OffsetDateTime::parse(held.hold_at.as_deref().unwrap(), &Rfc3339).is_ok());
    }
    assert!(matches!(
        store.transition(X, hold("Other")).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        store.transition(X, APPROVE).await,
        Err(Error::Conflict(_))
    ));
    let cleared = store
        .transition(X, Transition::ClearHold)
        .await
        .unwrap()
        .state;
    assert!(cleared.hold_reason.is_none() && cleared.hold_at.is_none());
    store.transition(X, APPROVE).await.unwrap();
    store
        .transition(X, Transition::MarkPosted(MarkPosted::default()))
        .await
        .unwrap();
    for action in [
        APPROVE,
        hold("Timing"),
        Transition::ClearHold,
        revise("Update", &[]),
    ] {
        assert!(matches!(
            store.transition(X, action).await,
            Err(Error::Conflict(_))
        ));
    }
}

#[tokio::test]
async fn revisions_accept_trimmed_chips_and_notes_and_reset_approval() {
    let store = store().await;
    store.transition(X, APPROVE).await.unwrap();
    for (note, chips, expected) in [
        (" ", &[" Less hype ", " "][..], "Less hype"),
        (" Update the date ", &[][..], "Update the date"),
        (
            " Use the release URL ",
            &["Add release link"][..],
            "Add release link · Use the release URL",
        ),
    ] {
        let revised = store
            .transition(X, revise(note, chips))
            .await
            .unwrap()
            .state;
        assert_eq!(revised.revision_note.as_deref(), Some(expected));
        assert!(
            OffsetDateTime::parse(revised.revision_requested_at.as_deref().unwrap(), &Rfc3339)
                .is_ok()
        );
        assert_eq!(revised.status, "draft");
        assert_eq!(
            revised.approved_copy_text.as_deref(),
            Some("Synthetic X copy")
        );
    }
    for note in [" ".into(), "界".repeat(301)] {
        assert!(matches!(
            store.transition(X, revise(&note, &[" "])).await,
            Err(Error::Invalid(_))
        ));
    }
}

#[tokio::test]
async fn new_copy_requires_review_and_fulfills_pending_revision() {
    let store = store().await;
    let bluesky = ("campaign", "post", "bluesky");
    store.transition(bluesky, APPROVE).await.unwrap();
    store
        .transition(X, revise("Use a concrete example", &[]))
        .await
        .unwrap();

    let directory = std::env::temp_dir();
    let path = directory.join(format!(
        "kirzner-review-{}-{}.json",
        std::process::id(),
        OffsetDateTime::now_utc().unix_timestamp_nanos()
    ));
    fs::write(
        &path,
        r#"{
            "slug": "campaign", "title": "Synthetic campaign",
            "start_date": "2026-12-01", "end_date": "2026-12-02",
            "posts": [{
                "seq": 1, "slug": "post", "title": "Synthetic post",
                "target_date": "2026-12-01", "approval_ref": "synthetic-approval",
                "channels": [
                    {"channel":"bluesky", "mode":"auto", "copy_text":"Updated Bluesky copy"},
                    {"channel":"x", "mode":"pack", "copy_text":"Updated X copy"}
                ]
            }]
        }"#,
    )
    .unwrap();
    let updated = store.upsert(&path, &directory).await;
    fs::remove_file(&path).unwrap();
    let updated = updated.unwrap();
    let channels = &updated.posts[0].channels;
    for (item, original) in channels
        .iter()
        .zip(["Synthetic Bluesky copy", "Synthetic X copy"])
    {
        assert_eq!(item.state.draft_version, 2);
        assert_eq!(item.state.previous_copy_text.as_deref(), Some(original));
        assert_eq!(item.state.status, "draft");
        assert!(item.state.revision_note.is_none() && item.state.revision_requested_at.is_none());
    }
    assert_eq!(
        channels[0].state.approved_copy_text.as_deref(),
        Some("Synthetic Bluesky copy")
    );
}

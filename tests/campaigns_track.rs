use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::BodyExt;
use kirzner::{
    AppState, BusinessStore,
    campaigns_track::{CHANNELS, Error},
    credentials::{Provider, auth::Scope},
    router,
};
use serde_json::{Value, json};
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqliteConnectOptions};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const NEW_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=";
const DETAIL: &str = "/api/campaigns/synthetic-warmup";
const MARK_X: &str = "/api/campaigns/synthetic-warmup/posts/post-1/channels/x/mark-posted";
const REOPEN_X: &str = "/api/campaigns/synthetic-warmup/posts/post-1/channels/x/reopen";
const SUMMARY: &str = "/api/monitoring/summary";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "kirzner-campaign-track-{}-{}-{nanos}",
            std::process::id(),
            NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("slide.png"), STANDARD.decode(PNG).unwrap()).unwrap();
        Self { root }
    }

    fn database(&self) -> String {
        format!("sqlite://{}", self.root.join("kirzner.sqlite3").display())
    }

    async fn store(&self) -> BusinessStore {
        BusinessStore::connect(&self.database()).await.unwrap()
    }

    fn app(&self, store: &BusinessStore) -> Router {
        router(
            AppState::new(store.clone(), self.root.clone()),
            self.root.clone(),
        )
    }

    fn manifest(&self, value: &Value) -> PathBuf {
        let path = self.root.join("manifest.json");
        fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn manifest() -> Value {
    let posts: Vec<_> = (1..=2)
        .map(|seq| {
            let channels: Vec<_> = CHANNELS
                .iter()
                .map(|channel| {
                    let mode = match *channel {
                        "bluesky" => "auto",
                        "v2ex" => "manual_only",
                        _ => "pack",
                    };
                    let mut item = json!({
                        "channel": channel,
                        "mode": mode,
                        "copy_text": "Synthetic post copy",
                        "tags": ["#synthetic", "#campaign"],
                        "target_url": "https://example.com/warmup",
                    });
                    if *channel == "xiaohongshu" {
                        item["assets"] = json!([{"path":"slide.png","alt_text":"Synthetic slide"}]);
                    }
                    item
                })
                .collect();
            json!({
                "seq":seq, "slug":format!("post-{seq}"), "title":format!("Synthetic post {seq}"),
                "target_date":format!("2026-12-0{}", seq + 1),
                "approval_ref":"synthetic-owner-approval", "channels":channels,
            })
        })
        .collect();
    json!({
        "slug":"synthetic-warmup", "title":"Synthetic warm-up",
        "description":"Fixture content only", "start_date":"2026-12-02", "end_date":"2026-12-07",
        "posts":posts,
    })
}

struct Reply(StatusCode, HeaderMap, Bytes);

impl Reply {
    fn json(&self) -> Value {
        assert_eq!(self.0, StatusCode::OK, "{:?}", self.2);
        serde_json::from_slice(&self.2).unwrap()
    }
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    bearer: Option<&str>,
) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:4317")
        .header(header::ORIGIN, "http://127.0.0.1:4317");
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    let body = if let Some(body) = body {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let (parts, body) = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap()
        .into_parts();
    Reply(
        parts.status,
        parts.headers,
        body.collect().await.unwrap().to_bytes(),
    )
}

#[tokio::test]
async fn imported_matrix_persists_and_only_registered_campaign_images_are_served() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let path = fixture.manifest(&manifest());
    let campaigns = store.campaign_store();
    campaigns.import(&path, &fixture.root).await.unwrap();
    assert!(matches!(
        campaigns.import(&path, &fixture.root).await,
        Err(Error::Conflict("Campaign ID or slug already exists"))
    ));
    store.close().await;

    let store = fixture.store().await;
    let app = fixture.app(&store);
    let list = request(&app, "GET", "/api/campaigns", None, None)
        .await
        .json();
    let overview = &list["campaigns"][0];
    assert_eq!(overview["posts_tracked"], 2);
    assert_eq!(overview["posts_published"], 0);
    assert_eq!(overview["automated_channels_count"], 1);
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    let channels = detail["posts"][0]["channels"].as_array().unwrap();
    assert_eq!(
        channels
            .iter()
            .map(|item| item["channel"].as_str().unwrap())
            .collect::<Vec<_>>(),
        CHANNELS
    );
    assert_eq!(channels[3]["mode"], "pack");
    assert_eq!(channels[4]["mode"], "manual_only");
    assert_eq!(channels[3]["lang"], "ZH");
    let asset = &channels[7]["assets"][0];
    assert!(asset.get("relative_path").is_none());
    assert!(asset.get("stored_path").is_none());
    assert_eq!(asset["alt_text"], "Synthetic slide");
    assert_eq!(asset["mime_type"], "image/png");
    assert_eq!(asset["byte_len"], STANDARD.decode(PNG).unwrap().len());
    assert_eq!(asset["width"], 1);
    assert_eq!(asset["height"], 1);
    assert_eq!(asset["id"], asset["sha256"]);
    let digest = asset["id"].as_str().unwrap();
    let src = format!("{DETAIL}/assets/{digest}");
    let inline = request(&app, "GET", &src, None, None).await;
    assert_eq!(inline.0, StatusCode::OK);
    assert_eq!(inline.1[header::CONTENT_TYPE], "image/png");
    assert_eq!(inline.1[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(
        inline.1[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("inline; filename=")
    );
    assert_eq!(inline.2.as_ref(), STANDARD.decode(PNG).unwrap().as_slice());
    assert_eq!(asset["download_url"], format!("{src}?download=1"));
    let download = request(
        &app,
        "GET",
        asset["download_url"].as_str().unwrap(),
        None,
        None,
    )
    .await;
    assert_eq!(download.0, StatusCode::OK);
    assert!(
        download.1[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=")
    );

    for path in [
        format!("{DETAIL}/assets/%2e%2e%2fmanifest.json"),
        format!("{DETAIL}/assets/%2Fetc%2Fpasswd"),
        format!("{DETAIL}/assets/{}", "a".repeat(64)),
        src.replace("synthetic-warmup", "different-campaign"),
    ] {
        assert_eq!(
            request(&app, "GET", &path, None, None).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let stored = fixture.root.join("files").join(digest);
    fs::write(stored, b"tampered content").unwrap();
    assert_eq!(
        request(&app, "GET", &src, None, None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn cli_upsert_updates_pending_content_and_preserves_owner_publication() {
    let fixture = Fixture::new();
    let mut original = manifest();
    for post in original["posts"].as_array_mut().unwrap() {
        post["channels"][1]["assets"] = json!([{"path":"slide.png"}]);
        post["channels"][7]["assets"] = json!([]);
    }
    original["posts"][1]["channels"][2]["status"] = json!("draft");
    let mut omitted = original["posts"][0].clone();
    omitted["slug"] = json!("post-3");
    omitted["seq"] = json!(3);
    omitted["channels"][1]["assets"] = json!([]);
    original["posts"].as_array_mut().unwrap().push(omitted);

    let run_import = |flags: &[&str], value: &Value| {
        Command::new(env!("CARGO_BIN_EXE_kirzner"))
            .env("KIRZNER_DATA_DIR", &fixture.root)
            .args(["campaign-track", "import"])
            .args(flags)
            .arg(fixture.manifest(value))
            .output()
            .unwrap()
    };
    let output = run_import(&[], &original);
    assert!(output.status.success(), "{:?}", output.stderr);
    let duplicate = run_import(&[], &original);
    assert!(!duplicate.status.success());
    assert!(
        String::from_utf8_lossy(&duplicate.stderr)
            .contains(r#"Conflict("Campaign ID or slug already exists")"#)
    );

    let store = fixture.store().await;
    let app = fixture.app(&store);
    let posted = request(
        &app,
        "POST",
        MARK_X,
        Some(json!({"posted_url":"https://example.com/live-post","owner_steps":7})),
        None,
    )
    .await
    .json();
    assert_eq!(posted["status"], "posted");
    assert!(posted["posted_at"].as_str().is_some());
    let before = request(&app, "GET", DETAIL, None, None).await.json();
    let original_x = &before["posts"][1]["channels"][1];
    assert_eq!(original_x["status"], "approved");
    assert_eq!(
        original_x["assets"][0]["sha256"],
        posted["assets"][0]["sha256"]
    );

    let png = STANDARD.decode(NEW_PNG).unwrap();
    fs::write(fixture.root.join("launch.png"), &png).unwrap();
    let mut update = original.clone();
    update["title"] = json!("Synthetic launch");
    update["description"] = json!("Updated synthetic description");
    update["start_date"] = json!("2026-12-01");
    update["end_date"] = json!("2026-12-08");
    let posts = update["posts"].as_array_mut().unwrap();
    posts.truncate(2);
    let mut launch = original["posts"][0].clone();
    launch["slug"] = json!("post-6");
    launch["seq"] = json!(6);
    launch["title"] = json!("Post 6 Launch");
    launch["target_date"] = json!("2026-12-08");
    launch["channels"][1]["assets"] = json!([]);
    posts.push(launch);
    posts[0]["seq"] = json!(2);
    posts[0]["channels"] = json!([{
        "channel":"x", "mode":"auto", "status":"posted", "copy_text":"Stale manifest copy",
        "posted_url":"https://example.com/stale", "posted_at":"2026-12-01T09:00:00Z",
        "owner_steps":1
    }]);
    posts[1]["seq"] = json!(1);
    posts[1]["title"] = json!("Post 2 revised");
    posts[1]["target_date"] = json!("2026-12-04");
    posts[1]["approval_ref"] = json!("synthetic-revised-approval");
    posts[1]["channels"] = json!([{
        "channel":"x", "mode":"manual_only", "status":"approved", "copy_text":"Revised copy",
        "tags":["#launch"], "target_url":"https://example.com/launch", "alt_text":"Launch image",
        "assets":[{"path":"launch.png","alt_text":"Synthetic launch PNG"}],
        "pack_steps":5, "notes":"Updated instructions"
    }, {
        "channel":"linkedin", "mode":"pack", "status":"approved", "copy_text":"Approved copy"
    }]);
    let output = run_import(&["--upsert"], &update);
    assert!(output.status.success(), "{:?}", output.stderr);
    let after: Value = serde_json::from_slice(&output.stdout).unwrap();
    for key in ["title", "description", "start_date", "end_date"] {
        assert_eq!(after[key], update[key]);
    }
    assert_eq!(after["created_at"], before["created_at"]);
    assert_eq!(after["posts_tracked"], 4);
    assert_eq!(after["posts"][1]["status"], "posted");
    assert_eq!(after["posts"][1]["channels"][1], posted);
    assert_eq!(
        after["posts"][1]["channels"][7],
        before["posts"][0]["channels"][7]
    );
    assert_eq!(after["posts"][2], before["posts"][2]);
    assert_eq!(after["posts"][3]["title"], "Post 6 Launch");
    assert_eq!(after["posts"][3]["channels"].as_array().unwrap().len(), 8);
    assert_eq!(after["channel_items_posted"], 1);
    assert_eq!(after["total_owner_steps"], 7);

    let revised = &after["posts"][0];
    for key in ["seq", "title", "target_date", "approval_ref"] {
        assert_eq!(revised[key], update["posts"][1][key]);
    }
    assert_eq!(revised["id"], "post-2");
    assert_eq!(revised["channels"][2]["status"], "approved");
    assert_eq!(revised["channels"][2]["copy_text"], "Approved copy");
    let item = &revised["channels"][1];
    assert_eq!(item["status"], "draft");
    assert_eq!(item["previous_copy_text"], original_x["copy_text"]);
    assert_eq!(item["draft_version"], 2);
    for key in [
        "mode",
        "copy_text",
        "tags",
        "target_url",
        "alt_text",
        "pack_steps",
        "notes",
    ] {
        assert_eq!(item[key], update["posts"][1]["channels"][0][key]);
    }
    let assets = item["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["alt_text"], "Synthetic launch PNG");
    let posted_asset = &after["posts"][1]["channels"][1]["assets"][0];
    assert_ne!(assets[0]["sha256"], posted_asset["sha256"]);
    for (asset, expected_bytes) in [
        (&assets[0], png),
        (posted_asset, STANDARD.decode(PNG).unwrap()),
    ] {
        let download = request(
            &app,
            "GET",
            asset["download_url"].as_str().unwrap(),
            None,
            None,
        )
        .await;
        assert_eq!(download.0, StatusCode::OK);
        assert_eq!(download.2.as_ref(), expected_bytes.as_slice());
    }

    let retry = run_import(&["--upsert"], &update);
    assert!(retry.status.success(), "{:?}", retry.stderr);
    assert_eq!(
        serde_json::from_slice::<Value>(&retry.stdout).unwrap(),
        after
    );
    let sql = sqlx::SqlitePool::connect(&fixture.database())
        .await
        .unwrap();
    let events: Vec<(String, i64)> =
        sqlx::query_as("SELECT action, owner_steps FROM campaign_friction_counts")
            .fetch_all(&sql)
            .await
            .unwrap();
    assert_eq!(events, [("mark_posted".to_owned(), 7)]);
    let assets: i64 = sqlx::query_scalar("SELECT count(*) FROM campaign_assets")
        .fetch_one(&sql)
        .await
        .unwrap();
    assert_eq!(assets, 2);
    sql.close().await;
}

#[tokio::test]
async fn review_routes_require_owner_and_upsert_only_fulfills_a_revision_when_copy_changes() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    let app = fixture.app(&store);
    let db = store.credential_database();
    let owner = db
        .issue_token(Scope::Owner, "synthetic-owner", &[])
        .await
        .unwrap();
    let agent = db
        .issue_token(Scope::Agent, "synthetic-agent", &[])
        .await
        .unwrap();
    let mut input = manifest();
    campaigns
        .import(&fixture.manifest(&input), &fixture.root)
        .await
        .unwrap();
    let route = |action: &str| MARK_X.replace("mark-posted", action);
    let post = |action, body| {
        let path = route(action);
        let app = &app;
        let token = owner.as_str();
        async move { request(app, "POST", &path, body, Some(token)).await.json() }
    };
    for action in ["approve", "hold", "clear-hold", "request-revision"] {
        assert_eq!(
            request(&app, "POST", &route(action), None, Some(agent.as_str()))
                .await
                .0,
            StatusCode::FORBIDDEN,
        );
    }
    let approved = post("approve", None).await;
    let held = post("hold", Some(json!({"reason":"Timing"}))).await;
    let revised = post("request-revision", Some(json!({"chips":["Less hype"]}))).await;
    assert_eq!(revised["status"], "draft");
    assert_eq!(revised["revision_note"], "Less hype");
    assert_eq!(revised["approved_copy_text"], approved["copy_text"]);

    campaigns
        .upsert(&fixture.manifest(&input), &fixture.root)
        .await
        .unwrap();
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    assert_eq!(detail["posts"][0]["channels"][1], revised);

    input["posts"][0]["channels"][1]["copy_text"] = json!("Synthetic revised copy");
    campaigns
        .upsert(&fixture.manifest(&input), &fixture.root)
        .await
        .unwrap();
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    let updated = &detail["posts"][0]["channels"][1];
    assert_eq!(updated["draft_version"], 2);
    assert_eq!(updated["previous_copy_text"], approved["copy_text"]);
    assert_eq!(updated["approved_copy_text"], approved["copy_text"]);
    assert_eq!(updated["hold_reason"], "Timing");
    assert_eq!(updated["hold_at"], held["hold_at"]);
    assert_eq!(updated["status"], "draft");
    assert!(updated["revision_note"].is_null() && updated["revision_requested_at"].is_null());
    assert!(post("clear-hold", None).await["hold_reason"].is_null());
    assert_eq!(
        request(
            &app,
            "POST",
            &route("approve"),
            Some(json!({"draft_version":1})),
            Some(owner.as_str())
        )
        .await
        .0,
        StatusCode::CONFLICT,
    );
    let approved = post("approve", Some(json!({"draft_version":2}))).await;
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["approved_copy_text"], updated["copy_text"]);
}

#[tokio::test]
async fn bad_png_idat_crc_rolls_back_campaign_post_and_channel_updates() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    let mut update = manifest();
    let original = campaigns
        .upsert(&fixture.manifest(&update), &fixture.root)
        .await
        .unwrap();
    update["title"] = json!("Changed campaign title");
    update["posts"][0]["seq"] = json!(3);
    update["posts"][0]["channels"][1]["copy_text"] = json!("Changed copy");
    update["posts"][1]["channels"][7]["assets"][0]["path"] = json!("invalid.png");
    let mut corrupt = STANDARD.decode(NEW_PNG).unwrap();
    // Flip the last byte of the IDAT CRC, immediately before the 12-byte IEND chunk.
    let idat_crc_last_byte = corrupt.len() - 13;
    corrupt[idat_crc_last_byte] ^= 1;
    fs::write(fixture.root.join("invalid.png"), corrupt).unwrap();
    assert!(matches!(
        campaigns
            .upsert(&fixture.manifest(&update), &fixture.root)
            .await,
        Err(Error::Invalid(message)) if message.contains("Invalid PNG")
    ));
    let current = campaigns.detail("synthetic-warmup").await.unwrap();
    assert_eq!(
        serde_json::to_value(current).unwrap(),
        serde_json::to_value(original).unwrap()
    );
}

#[tokio::test]
async fn upsert_campaign_date_range_must_include_omitted_posts() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    let mut update = manifest();
    let original = campaigns
        .import(&fixture.manifest(&update), &fixture.root)
        .await
        .unwrap();
    update["title"] = json!("Shortened campaign");
    update["end_date"] = json!("2026-12-02");
    update["posts"].as_array_mut().unwrap().truncate(1);
    update["posts"][0]["title"] = json!("Changed post title");
    assert!(matches!(
        campaigns
            .upsert(&fixture.manifest(&update), &fixture.root)
            .await,
        Err(Error::Invalid(message)) if message.contains("Post post-2 has a target date outside")
    ));
    let current = campaigns.detail("synthetic-warmup").await.unwrap();
    assert_eq!(
        serde_json::to_value(current).unwrap(),
        serde_json::to_value(original).unwrap()
    );
}

#[tokio::test]
async fn manifest_validation_rejects_wrong_modes_paths_and_content_without_partial_imports() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    fs::write(
        fixture.root.join("not-an-image.png"),
        "<html>not an image</html>",
    )
    .unwrap();
    for (pointer, result) in [
        ("/posts/0/channels/3/mode", json!("auto")),
        ("/posts/0/channels/4/mode", json!("pack")),
        ("/posts/0/channels/7/channel", json!("foreign-channel")),
        ("/posts/1/channels/7/assets/0/path", json!("../slide.png")),
        (
            "/posts/1/channels/7/assets/0/path",
            json!("not-an-image.png"),
        ),
        (
            "/posts/1/channels/7/assets/0",
            json!({"path":"slide.png","sha256":"0000"}),
        ),
        ("/posts/0/target_date", json!("2026-12-35")),
    ] {
        let mut value = manifest();
        *value.pointer_mut(pointer).unwrap() = result;
        assert!(
            matches!(
                campaigns
                    .import(&fixture.manifest(&value), &fixture.root)
                    .await,
                Err(kirzner::campaigns_track::Error::Invalid(_))
            ),
            "{pointer}"
        );
        assert!(campaigns.list().await.unwrap().is_empty());
    }
    campaigns
        .import(&fixture.manifest(&manifest()), &fixture.root)
        .await
        .unwrap();
}

#[tokio::test]
async fn owner_publication_is_idempotent_reversible_and_adds_only_the_campaign_rollup() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let app = fixture.app(&store);
    let db = store.credential_database();
    let owner = db
        .issue_token(Scope::Owner, "synthetic-owner", &[])
        .await
        .unwrap();
    let agent = db
        .issue_token(Scope::Agent, "synthetic-agent", &[])
        .await
        .unwrap();
    let monitor = db
        .issue_token(Scope::Monitoring, "synthetic-monitor", &[])
        .await
        .unwrap();
    let before = request(&app, "GET", SUMMARY, None, Some(monitor.as_str()))
        .await
        .json();
    assert_eq!(before.as_object().unwrap().len(), 7);
    assert_eq!(before["publications"], json!([]));
    for key in [
        "collected_at",
        "accounts",
        "posts",
        "page_views",
        "attention",
        "daily_series",
    ] {
        assert!(before.get(key).is_some());
    }
    store
        .campaign_store()
        .import(&fixture.manifest(&manifest()), &fixture.root)
        .await
        .unwrap();
    for path in [MARK_X, REOPEN_X] {
        for (token, status) in [
            (agent.as_str(), StatusCode::FORBIDDEN),
            (monitor.as_str(), StatusCode::FORBIDDEN),
            ("kz_owner_invalid", StatusCode::UNAUTHORIZED),
        ] {
            assert_eq!(
                request(&app, "POST", path, None, Some(token)).await.0,
                status
            );
        }
    }
    assert_eq!(
        request(
            &app,
            "POST",
            MARK_X,
            Some(json!({"posted_url":"javascript:bad"})),
            None
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request(&app, "POST", MARK_X, Some(json!({"owner_steps":-1})), None)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let (first, retry) = tokio::join!(
        request(&app, "POST", MARK_X, None, None),
        request(&app, "POST", MARK_X, None, None),
    );
    let first = first.json();
    assert_eq!(first, retry.json());
    assert_eq!(first["status"], "posted");
    assert_eq!(first["owner_steps"], 2);
    assert!(first["posted_at"].as_str().is_some());
    let with_options = request(
        &app,
        "POST",
        &MARK_X.replace("/x/", "/xiaohongshu/"),
        Some(json!({"posted_url":"https://example.com/synthetic-post","owner_steps":4})),
        Some(owner.as_str()),
    )
    .await
    .json();
    assert_eq!(with_options["pack_steps"], 3);
    assert_eq!(with_options["owner_steps"], 4);
    assert_eq!(
        with_options["posted_url"],
        "https://example.com/synthetic-post"
    );
    let asset = &with_options["assets"][0];
    assert!(asset.get("relative_path").is_none());
    assert!(asset.get("stored_path").is_none());
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    assert_eq!(detail["posts"][0]["owner_steps"], 6);
    let mut after = request(&app, "GET", SUMMARY, None, Some(monitor.as_str()))
        .await
        .json();
    assert_eq!(
        after
            .as_object_mut()
            .unwrap()
            .remove("campaign_rollup")
            .unwrap(),
        json!({
            "total_campaigns":1, "posts_tracked":2, "posts_published":1, "channel_items_posted":2,
            "channel_items_pending":14, "total_owner_steps":6, "avg_owner_steps_per_post":3.0,
            "automated_channels_count":1,
            "prefill_channels_count":0, "non_manual_channels_count":1,
        })
    );
    let publications = after["publications"].as_array().unwrap();
    assert_eq!(publications.len(), 2);
    for channel in ["x", "xiaohongshu"] {
        assert!(publications.iter().any(|publication| {
            publication["post_id"] == "post-1"
                && publication["channel"] == channel
                && publication["status"] == "posted"
        }));
    }
    after["publications"] = json!([]);
    assert_eq!(after, before);

    let reopened = request(&app, "POST", REOPEN_X, None, Some(owner.as_str()))
        .await
        .json();
    assert_eq!(reopened["status"], "approved");
    assert!(reopened["posted_url"].is_null());
    assert!(reopened["posted_at"].is_null());
    assert_eq!(reopened["owner_steps"], 0);
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    assert_eq!(detail["posts"][0]["owner_steps"], 4);
    let sql = sqlx::SqlitePool::connect(&fixture.database())
        .await
        .unwrap();
    let events: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, owner_steps FROM campaign_friction_counts WHERE channel = 'x' ORDER BY id",
    )
    .fetch_all(&sql)
    .await
    .unwrap();
    assert_eq!(
        events,
        [("mark_posted".to_owned(), 2), ("reopen".to_owned(), 0)]
    );
    sql.close().await;
}

#[tokio::test]
async fn prefill_mode_is_limited_to_browser_channels() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    for channel in ["v2ex", "bluesky", "x", "linkedin"] {
        let mut value = manifest();
        let item = value["posts"][0]["channels"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|item| item["channel"] == channel)
            .unwrap();
        item["mode"] = json!("prefill");
        assert!(matches!(
            campaigns.import(&fixture.manifest(&value), &fixture.root).await,
            Err(Error::Invalid(message))
                if message == format!("Invalid mode prefill for campaign channel {channel}")
        ));
    }
    assert!(campaigns.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn prefill_manifest_runs_preflight_and_loads_browser_drafts() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    let providers = [
        Provider::Juejin,
        Provider::Zhihu,
        Provider::Xiaohongshu,
        Provider::WechatOa,
    ];
    let mut value = manifest();
    for item in value["posts"][0]["channels"].as_array_mut().unwrap() {
        if providers
            .iter()
            .any(|provider| item["channel"] == provider.as_str())
        {
            item["mode"] = json!("prefill");
        }
    }
    campaigns
        .import(&fixture.manifest(&value), &fixture.root)
        .await
        .unwrap();

    let report = campaigns
        .preflight("synthetic-warmup", None, &fixture.root)
        .await
        .unwrap();
    let report = serde_json::to_value(report).unwrap();
    for provider in providers {
        let draft = campaigns
            .prefill_draft(
                "synthetic-warmup",
                "post-1",
                provider,
                &fixture.root,
                false,
                false,
            )
            .await
            .unwrap();
        assert_eq!(draft.body, "Synthetic post copy");
        // The two posts use prefill and pack, respectively.
        let items: Vec<_> = report["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["channel"] == provider.as_str())
            .collect();
        assert_eq!(items.len(), 2);
        for item in items {
            assert!(item["findings"].as_array().unwrap().iter().any(|finding| {
                finding["code"] == "missing_browser_session" && finding["severity"] == "warning"
            }));
        }
    }
}

#[tokio::test]
async fn campaign_rollups_count_distinct_auto_prefill_and_non_manual_channels() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let campaigns = store.campaign_store();
    let mut value = manifest();
    for post in value["posts"].as_array_mut().unwrap() {
        let first = post["seq"] == 1;
        for item in post["channels"].as_array_mut().unwrap() {
            match (item["channel"].as_str().unwrap(), first) {
                ("juejin" | "xiaohongshu" | "wechat_oa", true) | ("zhihu", _) => {
                    item["mode"] = json!("prefill");
                }
                ("juejin", false) | ("x", true) => item["mode"] = json!("auto"),
                _ => {}
            }
        }
    }
    campaigns
        .import(&fixture.manifest(&value), &fixture.root)
        .await
        .unwrap();

    let mut packs = manifest();
    packs["slug"] = json!("synthetic-packs");
    for post in packs["posts"].as_array_mut().unwrap() {
        post["channels"][0]["mode"] = json!("pack");
    }
    campaigns
        .import(&fixture.manifest(&packs), &fixture.root)
        .await
        .unwrap();

    let app = fixture.app(&store);
    let detail = request(&app, "GET", DETAIL, None, None).await.json();
    assert_eq!(detail["automated_channels_count"], 3);
    assert_eq!(detail["prefill_channels_count"], 4);
    assert_eq!(detail["non_manual_channels_count"], 6);
    let packs = request(&app, "GET", "/api/campaigns/synthetic-packs", None, None)
        .await
        .json();
    assert_eq!(packs["automated_channels_count"], 0);
    assert_eq!(packs["prefill_channels_count"], 0);
    assert_eq!(packs["non_manual_channels_count"], 0);
}

#[tokio::test]
async fn migration_0007_preserves_channel_items_and_friction() {
    let fixture = Fixture::new();
    let options: SqliteConnectOptions = fixture.database().parse().unwrap();
    let pool = SqlitePool::connect_with(options.create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let current = sqlx::migrate!("./migrations/sqlite");
    let previous = Migrator::with_migrations(
        current
            .iter()
            .filter(|migration| migration.version <= 6)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO campaigns VALUES ('old', 'old', 'Synthetic campaign', '', '2026-12-01',
            '2026-12-02', '2026-12-01');
         INSERT INTO campaign_posts VALUES ('old', 'post', 1, 'post', 'Synthetic post',
            '2026-12-02', 'synthetic-approval', 'posted');
         INSERT INTO campaign_channel_items VALUES
            ('old', 'post', 'bluesky', 'auto-item', 'EN', 'auto', 'approved', 'Synthetic copy',
                '[]', NULL, '', '[]', NULL, NULL, 0, 0, ''),
            ('old', 'post', 'wechat_oa', 'pack-item', 'ZH', 'pack', 'posted', 'Synthetic copy',
                '[]', NULL, '', '[]', 'https://example.com/post', '2026-12-02T00:00:00Z', 2, 2, '');
         INSERT INTO campaign_friction_counts VALUES
            (42, 'old', 'post', 'wechat_oa', 'mark_posted', 2, '2026-12-02T00:00:00Z');",
    )
    .execute(&pool)
    .await
    .unwrap();

    current.run(&pool).await.unwrap();
    let rows: Vec<(String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT id, mode, status, posted_url, owner_steps FROM campaign_channel_items ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (
                "auto-item".to_owned(),
                "auto".to_owned(),
                "approved".to_owned(),
                None,
                0,
            ),
            (
                "pack-item".to_owned(),
                "pack".to_owned(),
                "posted".to_owned(),
                Some("https://example.com/post".to_owned()),
                2,
            ),
        ]
    );
    let friction: (i64, String, String, i64) =
        sqlx::query_as("SELECT id, channel, action, owner_steps FROM campaign_friction_counts")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(friction, (42, "wechat_oa".into(), "mark_posted".into(), 2));
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    assert!(
        sqlx::query("DELETE FROM campaign_channel_items WHERE id = 'pack-item'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE campaign_channel_items SET mode = 'prefill' WHERE id = 'auto-item'")
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query(
        "INSERT INTO campaign_channel_items VALUES
            ('old', 'post', 'juejin', 'prefill-item', 'ZH', 'prefill', 'approved',
                'Synthetic copy', '[]', NULL, '', '[]', NULL, NULL, 0, 2, '')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mode: String =
        sqlx::query_scalar("SELECT mode FROM campaign_channel_items WHERE id = 'prefill-item'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(mode, "prefill");
}

#[test]
fn cli_mark_posted_records_and_repeats_owner_publication_evidence() {
    let fixture = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_kirzner"))
        .env("KIRZNER_DATA_DIR", &fixture.root)
        .args(["campaign-track", "import"])
        .arg(fixture.manifest(&manifest()))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);

    let mark = || {
        Command::new(env!("CARGO_BIN_EXE_kirzner"))
            .env("KIRZNER_DATA_DIR", &fixture.root)
            .args([
                "campaign-track",
                "mark-posted",
                "--campaign",
                "synthetic-warmup",
                "--post",
                "post-1",
                "--channel",
                "x",
                "--posted-url",
                "https://example.com/live",
                "--owner-steps",
                "7",
            ])
            .output()
            .unwrap()
    };
    let first = mark();
    assert!(first.status.success(), "{:?}", first.stderr);
    let first: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(first["status"], "posted");
    assert_eq!(first["posted_url"], "https://example.com/live");
    assert!(first["posted_at"].as_str().is_some());
    assert_eq!(first["owner_steps"], 7);

    let second = mark();
    assert!(second.status.success(), "{:?}", second.stderr);
    let second: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(second, first);
}

#[test]
fn cli_mark_posted_rejects_invalid_url_nonapproved_and_missing_channel() {
    let fixture = Fixture::new();
    let mut value = manifest();
    value["posts"][0]["channels"][1]["status"] = json!("draft");
    let output = Command::new(env!("CARGO_BIN_EXE_kirzner"))
        .env("KIRZNER_DATA_DIR", &fixture.root)
        .args(["campaign-track", "import"])
        .arg(fixture.manifest(&value))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);

    let run = |channel: &str, url: &str| {
        Command::new(env!("CARGO_BIN_EXE_kirzner"))
            .env("KIRZNER_DATA_DIR", &fixture.root)
            .args([
                "campaign-track",
                "mark-posted",
                "--campaign",
                "synthetic-warmup",
                "--post",
                "post-1",
                "--channel",
                channel,
                "--posted-url",
                url,
            ])
            .output()
            .unwrap()
    };
    let invalid_url = run("x", "javascript:alert(1)");
    assert!(!invalid_url.status.success());
    let nonapproved = run("x", "https://example.com/live");
    assert!(!nonapproved.status.success());
    let missing_channel = run("missing", "https://example.com/live");
    assert!(!missing_channel.status.success());
}

#[tokio::test]
async fn monitoring_summary_lists_posted_campaign_publications() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let app = fixture.app(&store);
    let db = store.credential_database();
    let owner = db
        .issue_token(Scope::Owner, "synthetic-owner", &[])
        .await
        .unwrap();
    let monitor = db
        .issue_token(Scope::Monitoring, "synthetic-monitor", &[])
        .await
        .unwrap();
    let campaigns = store.campaign_store();
    let mut input = manifest();
    input["posts"][1]["id"] = json!("post-2");
    input["posts"][1]["slug"] = json!("second-post");
    for item in input["posts"][0]["channels"].as_array_mut().unwrap() {
        match item["channel"].as_str().unwrap() {
            "x" => item["target_url"] = Value::Null,
            "linkedin" => item["status"] = json!("draft"),
            "v2ex" => item["status"] = json!("failed"),
            _ => {}
        }
    }
    campaigns
        .import(&fixture.manifest(&input), &fixture.root)
        .await
        .unwrap();
    let summary = request(&app, "GET", SUMMARY, None, Some(monitor.as_str()))
        .await
        .json();
    assert_eq!(summary["campaign_rollup"]["total_campaigns"], 1);
    assert_eq!(summary["publications"], json!([]));

    let mut other_campaign = manifest();
    other_campaign["id"] = json!("z-campaign");
    other_campaign["slug"] = json!("a-campaign");
    campaigns
        .import(&fixture.manifest(&other_campaign), &fixture.root)
        .await
        .unwrap();

    let sql = sqlx::SqlitePool::connect(&fixture.database())
        .await
        .unwrap();
    let earlier = "2026-12-02T00:00:00Z";
    let later = "2026-12-03T00:00:00Z";
    let posted_url = "https://example.com/synthetic-post";
    for (campaign, post, channel, url, posted_at) in [
        ("z-campaign", "post-1", "bluesky", None, earlier),
        ("synthetic-warmup", "post-2", "bluesky", None, earlier),
        ("synthetic-warmup", "post-1", "x", None, earlier),
        ("synthetic-warmup", "post-1", "bluesky", None, earlier),
        (
            "synthetic-warmup",
            "post-2",
            "xiaohongshu",
            Some(posted_url),
            later,
        ),
    ] {
        let path = format!("/api/campaigns/{campaign}/posts/{post}/channels/{channel}/mark-posted");
        let body = url.map(|url| json!({"posted_url": url}));
        let posted = request(&app, "POST", &path, body, Some(owner.as_str()))
            .await
            .json();
        assert_eq!(posted["status"], "posted");
        sqlx::query(
            "UPDATE campaign_channel_items SET posted_at = ?
             WHERE campaign_id = ? AND post_id = ? AND channel = ?",
        )
        .bind(posted_at)
        .bind(campaign)
        .bind(post)
        .bind(channel)
        .execute(&sql)
        .await
        .unwrap();
    }
    sql.close().await;

    let summary = request(&app, "GET", SUMMARY, None, Some(monitor.as_str()))
        .await
        .json();
    let target_url = "https://example.com/warmup";
    assert_eq!(
        summary["publications"],
        json!([
            {
                "id": "post-2:xiaohongshu", "campaign_id": "synthetic-warmup",
                "campaign_slug": "synthetic-warmup", "post_id": "post-2",
                "post_slug": "second-post", "title": "Synthetic post 2",
                "channel": "xiaohongshu", "lang": "ZH", "mode": "pack", "status": "posted",
                "target_url": target_url, "posted_url": posted_url, "posted_at": later,
            },
            {
                "id": "post-1:bluesky", "campaign_id": "synthetic-warmup",
                "campaign_slug": "synthetic-warmup", "post_id": "post-1",
                "post_slug": "post-1", "title": "Synthetic post 1",
                "channel": "bluesky", "lang": "EN", "mode": "auto", "status": "posted",
                "target_url": target_url, "posted_url": null, "posted_at": earlier,
            },
            {
                "id": "post-1:x", "campaign_id": "synthetic-warmup",
                "campaign_slug": "synthetic-warmup", "post_id": "post-1",
                "post_slug": "post-1", "title": "Synthetic post 1",
                "channel": "x", "lang": "EN", "mode": "pack", "status": "posted",
                "target_url": null, "posted_url": null, "posted_at": earlier,
            },
            {
                "id": "post-2:bluesky", "campaign_id": "synthetic-warmup",
                "campaign_slug": "synthetic-warmup", "post_id": "post-2",
                "post_slug": "second-post", "title": "Synthetic post 2",
                "channel": "bluesky", "lang": "EN", "mode": "auto", "status": "posted",
                "target_url": target_url, "posted_url": null, "posted_at": earlier,
            },
            {
                "id": "post-1:bluesky", "campaign_id": "z-campaign",
                "campaign_slug": "a-campaign", "post_id": "post-1",
                "post_slug": "post-1", "title": "Synthetic post 1",
                "channel": "bluesky", "lang": "EN", "mode": "auto", "status": "posted",
                "target_url": target_url, "posted_url": null, "posted_at": earlier,
            },
        ])
    );
}

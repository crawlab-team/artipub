use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::BodyExt;
use kirzner::{
    AppState, BusinessStore, campaigns_track::CHANNELS, credentials::auth::Scope, router,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const DETAIL: &str = "/api/campaigns/synthetic-warmup";
const MARK_X: &str = "/api/campaigns/synthetic-warmup/posts/post-1/channels/x/mark-posted";
const REOPEN_X: &str = "/api/campaigns/synthetic-warmup/posts/post-1/channels/x/reopen";
const SUMMARY: &str = "/api/monitoring/summary";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "kirzner-campaign-track-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("slide.png"), STANDARD.decode(PNG).unwrap()).unwrap();
        Self { root }
    }

    fn database(&self) -> String {
        format!("sqlite://{}", self.root.join("test.sqlite3").display())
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
        Err(kirzner::campaigns_track::Error::Conflict(_))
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
    assert_eq!(before.as_object().unwrap().len(), 6);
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
        })
    );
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

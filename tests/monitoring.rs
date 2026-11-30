use axum::{
    Json, Router,
    body::Body,
    extract::{Query, State},
    http::{HeaderMap, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use http_body_util::BodyExt;
use kirzner::{
    AppState, BusinessStore,
    credentials::{
        Actor, AuditFilter, Error, Payload, Store,
        auth::{Capability, Scope},
        crypto::{Keys, MasterKey},
        providers::{Verification, VerifiedIdentity},
    },
    monitoring::{Collector, Platforms},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;
use url::Url;

const HANDLE: &str = "kirzner.bsky.social";
const DID: &str = "did:plc:abcdefghijklmnopqrstuvwxyz";
const POST: &str = "at://did:plc:abcdefghijklmnopqrstuvwxyz/app.bsky.feed.post/one";
const PASSWORD: &str = "local synthetic app password";
const VERCEL_TOKEN: &str = "synthetic-vercel-token";

struct Metrics {
    followers: AtomicI64,
    replies: AtomicI64,
    views: AtomicI64,
}

struct Mock {
    collector: Collector,
    metrics: Arc<Metrics>,
    server: JoinHandle<()>,
}

impl Mock {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let metrics = Arc::new(Metrics {
            followers: AtomicI64::new(5),
            replies: AtomicI64::new(1),
            views: AtomicI64::new(4),
        });
        let app = Router::new().fallback(mock_api).with_state(metrics.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let collector = Collector::loopback(base.clone(), base).unwrap();
        Self {
            collector,
            metrics,
            server,
        }
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn author(did: &str, handle: &str) -> Value {
    json!({"did": did, "handle": handle})
}

async fn mock_api(
    State(metrics): State<Arc<Metrics>>,
    uri: Uri,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let followers = metrics.followers.load(Relaxed);
    let replies = metrics.replies.load(Relaxed);
    let views = metrics.views.load(Relaxed);
    if uri.path().starts_with("/xrpc/") {
        assert!(!headers.contains_key(header::AUTHORIZATION));
    }
    let result = match uri.path() {
        "/xrpc/app.bsky.actor.getProfile" => {
            assert_eq!(query["actor"], HANDLE);
            if followers < 0 {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            json!({"handle": HANDLE, "did": DID, "followersCount": followers})
        }
        "/xrpc/app.bsky.feed.getAuthorFeed" => {
            assert_eq!(query["actor"], DID);
            assert_eq!(query["filter"], "posts_no_replies");
            let text = format!(
                "<b>Launch</b>\nme@example.org @other.bsky.social {PASSWORD}\n{}",
                "字".repeat(160)
            );
            let own = author(DID, HANDLE);
            json!({"feed": [
                {"post": {"uri": format!("at://{HANDLE}/app.bsky.feed.post/one"),
                    "author": own, "record": {"text": text, "createdAt": "2026-11-01T12:00:00Z"},
                    "indexedAt": "2026-11-26T00:00:00Z", "likeCount": followers, "repostCount": 0,
                    "replyCount": 3}},
                {"post": {"uri": format!("at://{DID}/app.bsky.feed.post/two"),
                    "author": own, "record": {"text": "No createdAt"},
                    "indexedAt": "2026-11-26T00:00:00Z"}},
                {"post": {"uri": POST, "author": own}},
                {"post": {"uri": "at://did:plc:someone/app.bsky.feed.post/reposted",
                    "author": author("did:plc:someone", "someone.bsky.social")}}
            ]})
        }
        "/xrpc/app.bsky.feed.getPostThread" => {
            assert_eq!(query["depth"], "2");
            assert_eq!(query["parentHeight"], "0");
            if query["uri"] != POST || replies < 0 {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let reply = json!({"post": {"uri": format!("at://{DID}/app.bsky.feed.post/answered"),
                "author": author(DID, HANDLE), "replyCount": 0}});
            let newly_answered = if replies == 0 {
                vec![reply.clone()]
            } else {
                Vec::new()
            };
            json!({"thread": {
                "post": {"uri": POST, "author": author(DID, HANDLE), "replyCount": 3},
                "replies": [
                    {"post": {"uri": "at://did:plc:readerone/app.bsky.feed.post/comment",
                        "author": author("did:plc:readerone", "reader.bsky.social"),
                        "replyCount": newly_answered.len(),
                        "record": {"text": "commenter@example.com PRIVATE COMMENT TEXT"}},
                        "replies": newly_answered},
                    {"post": {"uri": "at://did:plc:readertwo/app.bsky.feed.post/comment",
                        "author": author("did:plc:readertwo", "reader2.bsky.social"),
                        "replyCount": 1}, "replies": [reply]},
                    {"post": {"uri": format!("at://{DID}/app.bsky.feed.post/selfreply"),
                        "author": author(DID, HANDLE), "replyCount": 0}}
                ]
            }})
        }
        "/v9/projects/prj_synthetic" => {
            verify_vercel(&headers, &query);
            json!({"id": "prj_synthetic", "name": "kirzner-staging", "accountId": "team_synthetic"})
        }
        "/v1/query/web-analytics/visits/aggregate" => {
            verify_vercel(&headers, &query);
            assert_eq!(query["projectId"], "prj_synthetic");
            assert_eq!(query["by"], "requestPath");
            assert_eq!(query["limit"], "100");
            let since = parse_time(&query["since"]);
            let until = parse_time(&query["until"]);
            assert_eq!(since.hour(), 0);
            assert_eq!(until.hour(), 0);
            match (until - since).whole_days() {
                1 => json!({"data": [{"requestPath": "/", "pageviews": views, "visitors": 0}]}),
                7 => json!({"data": [
                    {"requestPath": "/", "pageviews": views + 8},
                    {"requestPath": "/blog/older", "pageviews": 8, "visitors": 7}
                ]}),
                _ => panic!("unexpected UTC analytics window"),
            }
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(result).into_response()
}

fn verify_vercel(headers: &HeaderMap, query: &BTreeMap<String, String>) {
    assert_eq!(
        headers[header::AUTHORIZATION],
        format!("Bearer {VERCEL_TOKEN}")
    );
    assert_eq!(query["teamId"], "team_synthetic");
}

fn parse_time(value: &str) -> OffsetDateTime {
    OffsetDateTime::parse(value, &Rfc3339).unwrap()
}

async fn fixture() -> (BusinessStore, Store) {
    let db = BusinessStore::connect("sqlite::memory:").await.unwrap();
    let key = MasterKey::parse("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
        .unwrap();
    let store = db
        .credential_database()
        .open(Keys::new(key, None).unwrap())
        .await
        .unwrap();
    (db, store)
}

async fn seed_bluesky(store: &Store) -> String {
    store
        .create(
            &Actor::system(),
            &Payload::Bluesky {
                identifier: HANDLE.into(),
                password: PASSWORD.into(),
            },
            &Verification {
                identity: VerifiedIdentity::Bluesky {
                    handle: HANDLE.into(),
                },
                expires_at: None,
            },
        )
        .await
        .unwrap()
        .id
}

async fn seed_vercel(store: &Store) -> String {
    store
        .create(
            &Actor::system(),
            &Payload::Vercel {
                project_id: "prj_synthetic".into(),
                team_id: Some("team_synthetic".into()),
                token: VERCEL_TOKEN.into(),
            },
            &Verification {
                identity: VerifiedIdentity::Vercel {
                    project_name: "kirzner-staging".into(),
                    project_id: "prj_synthetic".into(),
                },
                expires_at: None,
            },
        )
        .await
        .unwrap()
        .id
}

async fn request_summary(db: &BusinessStore, token: Option<&str>) -> (StatusCode, Value) {
    let allowed = kirzner::parse_allowed_origins("https://kirzner.tailnet.test:4317").unwrap();
    let endpoint = kirzner::router_with_allowed_origins(
        AppState::new(db.clone(), PathBuf::new()),
        PathBuf::new(),
        allowed,
    );
    let mut request = Request::builder()
        .uri("/api/monitoring/summary")
        .header(header::HOST, "kirzner.tailnet.test:4317");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = endpoint
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value = if status == StatusCode::OK {
        serde_json::from_slice(&body).unwrap()
    } else {
        Value::Null
    };
    (status, value)
}

async fn summary(db: &BusinessStore) -> Value {
    let token = db
        .credential_database()
        .issue_token(Scope::Monitoring, "ostrom", &[])
        .await
        .unwrap();
    let (status, value) = request_summary(db, Some(token.as_str())).await;
    assert_eq!(status, StatusCode::OK);
    value
}

async fn assert_audit_pair(store: &Store, id: String, outcome: &str) {
    let page = store
        .audit(AuditFilter {
            credential_id: Some(id),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    let entries: Vec<_> = page
        .events
        .iter()
        .filter(|entry| entry.target_action.as_deref() == Some("monitoring.fetch"))
        .collect();
    assert_eq!(entries.len(), 2);
    let started = entries
        .iter()
        .find(|entry| entry.action == "use_started")
        .unwrap();
    let finished = entries.iter().find(|entry| entry.action == "use").unwrap();
    assert_eq!(finished.operation_id.as_deref(), Some(started.id.as_str()));
    assert_eq!(finished.outcome, outcome);
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().unwrap()
}

fn exact_keys(value: &Value, keys: &str) {
    let mut expected: Vec<_> = keys.split_ascii_whitespace().collect();
    expected.sort_unstable();
    let mut actual: Vec<_> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    actual.sort_unstable();
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn bluesky_collects_canonical_posts_and_redacts_text() {
    let (db, store) = fixture().await;
    let id = seed_bluesky(&store).await;
    let mock = Mock::start().await;
    let collected = mock
        .collector
        .collect(
            &db.monitoring_store(),
            &store,
            Platforms::Bluesky,
            parse_time("2026-11-27T10:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(
        (collected.accounts, collected.posts, collected.attention),
        (1, 2, 1)
    );
    let value = summary(&db).await;
    exact_keys(&value, "collected_at accounts posts page_views attention");
    assert_eq!(value["collected_at"], collected.collected_at);
    let account = &array(&value, "accounts")[0];
    exact_keys(
        account,
        "platform actor_id handle label followers posts_count snapshot_date collected_at wow",
    );
    assert_eq!(account["actor_id"], DID);
    assert_eq!(account["followers"], 5);
    assert!(account["posts_count"].is_null());
    assert!(account["wow"].is_null());
    let posts = array(&value, "posts");
    assert_eq!(posts.len(), 2);
    let post = &posts[0];
    exact_keys(
        post,
        "id platform uri actor_id handle product_slug label title text_excerpt url published_at snapshot_date collected_at views likes reposts replies quotes unreplied_comments_count wow",
    );
    assert_eq!(post["uri"], POST);
    assert_eq!(post["views"], Value::Null);
    assert_eq!(post["reposts"], 0);
    assert_eq!(post["quotes"], Value::Null);
    assert_eq!(post["published_at"], "2026-11-01T12:00:00Z");
    assert_eq!(post["unreplied_comments_count"], 1);
    assert_eq!(posts[1]["published_at"], Value::Null);
    assert_eq!(posts[1]["unreplied_comments_count"], Value::Null);
    let excerpt = post["text_excerpt"].as_str().unwrap();
    assert_eq!(excerpt.chars().count(), 140);
    assert!(excerpt.starts_with("[redacted]Launch[redacted]"));
    assert!(!excerpt.contains(['\n', '@', '<', '>']));
    assert!(!excerpt.contains(PASSWORD));
    let items = array(&value, "attention");
    assert_eq!(items.len(), 1);
    exact_keys(&items[0], "id platform post_url kind summary created_at");
    assert_eq!(items[0]["kind"], "unreplied_comment");
    assert_eq!(items[0]["post_url"], post["url"]);
    let text = items[0]["summary"].as_str().unwrap();
    assert!(text.chars().count() <= 140);
    assert!(!text.contains(['\n', '@']));
    assert!(!value.to_string().contains("PRIVATE COMMENT TEXT"));
    assert!(!value.to_string().contains("reader.bsky.social"));
    assert_audit_pair(&store, id, "ok").await;
}

#[tokio::test]
async fn vercel_uses_store_credentials_and_complete_utc_windows() {
    let (db, store) = fixture().await;
    let id = seed_vercel(&store).await;
    let mock = Mock::start().await;
    let collected = mock
        .collector
        .collect(
            &db.monitoring_store(),
            &store,
            Platforms::Vercel,
            parse_time("2026-12-01T00:30:00+08:00"),
        )
        .await
        .unwrap();
    assert_eq!(collected.page_views, 2);
    let data = summary(&db).await;
    let pages = array(&data, "page_views");
    let home = &pages[0];
    exact_keys(
        home,
        "platform project_slug project_name request_path snapshot_date collected_at window_day window_7d_start window_7d_end pageviews_day visitors_day pageviews_7d visitors_7d wow",
    );
    assert_eq!(home["platform"], "vercel");
    assert_eq!(home["project_slug"], "kirzner-staging");
    assert_eq!(home["project_name"], "kirzner-staging");
    assert_eq!(home["request_path"], "/");
    assert_eq!(home["snapshot_date"], "2026-11-30");
    assert_eq!(home["window_day"], "2026-11-29");
    assert_eq!(home["window_7d_start"], "2026-11-23");
    assert_eq!(home["window_7d_end"], "2026-11-29");
    assert_eq!(home["pageviews_day"], 4);
    assert_eq!(home["visitors_day"], 0);
    assert_eq!(home["pageviews_7d"], 12);
    assert!(home["visitors_7d"].is_null());
    assert!(home["wow"].is_null());
    assert_eq!(pages[1]["request_path"], "/blog/older");
    assert!(pages[1]["pageviews_day"].is_null());
    assert_eq!(pages[1]["pageviews_7d"], 8);
    assert!(!data.to_string().contains(VERCEL_TOKEN));
    assert!(
        !serde_json::to_string(&collected)
            .unwrap()
            .contains(VERCEL_TOKEN)
    );
    assert_audit_pair(&store, id, "ok").await;
}

#[tokio::test]
async fn wow_uses_latest_eligible_snapshot_and_resolves_attention() {
    let (db, store) = fixture().await;
    seed_bluesky(&store).await;
    seed_vercel(&store).await;
    let mock = Mock::start().await;
    let monitoring = db.monitoring_store();
    let run = async |date| {
        mock.collector
            .collect(&monitoring, &store, Platforms::All, parse_time(date))
            .await
            .unwrap();
    };
    run("2026-11-21T14:00:00Z").await;
    let first = summary(&db).await;
    assert!(first["accounts"][0]["wow"].is_null());
    let initial_attention = first["attention"][0]["id"].clone();

    mock.metrics.followers.store(10, Relaxed);
    mock.metrics.views.store(7, Relaxed);
    run("2026-11-23T14:00:00Z").await;
    mock.metrics.followers.store(99, Relaxed);
    mock.metrics.views.store(99, Relaxed);
    run("2026-11-25T14:00:00Z").await;
    assert_eq!(summary(&db).await["attention"][0]["id"], initial_attention);
    mock.metrics.followers.store(13, Relaxed);
    mock.metrics.views.store(10, Relaxed);
    mock.metrics.replies.store(-1, Relaxed);
    run("2026-12-01T14:00:00Z").await;
    let current = summary(&db).await;
    assert!(current["posts"][0]["unreplied_comments_count"].is_null());
    assert_eq!(current["attention"][0]["id"], initial_attention);

    mock.metrics.replies.store(0, Relaxed);
    run("2026-12-01T15:00:00Z").await;
    let current = summary(&db).await;
    assert_eq!(
        current["accounts"][0]["wow"],
        json!({"baseline_date": "2026-11-23", "followers": 3})
    );
    assert_eq!(
        current["posts"][0]["wow"],
        json!({
            "baseline_date": "2026-11-23", "likes": 3, "reposts": 0, "replies": 0, "quotes": null
        })
    );
    assert_eq!(
        current["page_views"][0]["wow"],
        json!({
            "baseline_date": "2026-11-23", "pageviews_day": 3, "visitors_day": 0,
            "pageviews_7d": 3, "visitors_7d": null
        })
    );
    assert_eq!(current["posts"][0]["unreplied_comments_count"], 0);
    assert!(array(&current, "attention").is_empty());
}

#[tokio::test]
async fn provider_failure_finishes_audit_without_snapshots() {
    let (db, store) = fixture().await;
    let id = seed_bluesky(&store).await;
    let mock = Mock::start().await;
    mock.metrics.followers.store(-1, Relaxed);
    let result = mock
        .collector
        .collect(
            &db.monitoring_store(),
            &store,
            Platforms::Bluesky,
            parse_time("2026-11-27T10:00:00Z"),
        )
        .await;
    assert!(matches!(result, Err(Error::ProviderUnavailable)));
    assert!(array(&summary(&db).await, "accounts").is_empty());
    assert_audit_pair(&store, id, "error").await;
}

#[tokio::test]
async fn summary_requires_monitoring_or_owner_bearer() {
    let (db, _) = fixture().await;
    let database = db.credential_database();
    assert_eq!(request_summary(&db, None).await.0, StatusCode::UNAUTHORIZED);
    let invalid = format!("kz_mon_{}", "A".repeat(43));
    assert_eq!(
        request_summary(&db, Some(&invalid)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let agent = database
        .issue_token(Scope::Agent, "collector", &[Capability::MonitoringFetch])
        .await
        .unwrap();
    assert_eq!(
        request_summary(&db, Some(agent.as_str())).await.0,
        StatusCode::FORBIDDEN
    );
    for scope in [Scope::Owner, Scope::Monitoring] {
        let token = database.issue_token(scope, "reader", &[]).await.unwrap();
        let (status, data) = request_summary(&db, Some(token.as_str())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            data,
            json!({"collected_at": null, "accounts": [], "posts": [], "page_views": [], "attention": []})
        );
    }
}

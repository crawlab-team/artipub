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
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering::Relaxed},
    },
};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;
use url::Url;

const HANDLE: &str = "kirzner.bsky.social";
const DID: &str = "did:plc:abcdefghijklmnopqrstuvwxyz";
const POST: &str = "at://did:plc:abcdefghijklmnopqrstuvwxyz/app.bsky.feed.post/one";
const PASSWORD: &str = "local synthetic app password";
const VERCEL_TOKEN: &str = "synthetic-vercel-token";
const SECOND_VERCEL_TOKEN: &str = "synthetic-second-vercel-token";

struct Metrics {
    followers: AtomicI64,
    replies: AtomicI64,
    views: AtomicI64,
    omit_older_path: AtomicBool,
    omit_older_post: AtomicBool,
    duplicate_reply: AtomicBool,
    windows: Mutex<Vec<(String, String)>>,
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
            omit_older_path: AtomicBool::new(false),
            omit_older_post: AtomicBool::new(false),
            duplicate_reply: AtomicBool::new(false),
            windows: Mutex::new(Vec::new()),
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
            let text = format!("CUSTOM-HANDLE.example UNPREFIXED_PRIVATE_VALUE {PASSWORD}");
            let own = author(DID, HANDLE);
            let mut feed = vec![
                json!({"post": {"uri": format!("at://{DID}/app.bsky.feed.post/two"),
                    "author": own, "record": {"text": "No createdAt"},
                    "indexedAt": "2026-11-26T00:00:00Z"}}),
                json!({"post": {"uri": format!("at://{DID}/app.bsky.feed.post/forged-author"),
                    "author": author("did:plc:someone", "someone.bsky.social"),
                    "record": {"text": "PRIVATE THIRD-PARTY FEED TEXT"}}}),
            ];
            if !metrics.omit_older_post.load(Relaxed) {
                feed.extend([
                    json!(
                {"post": {"uri": format!("at://{HANDLE}/app.bsky.feed.post/one"),
                    "author": own, "record": {"text": text, "createdAt": "2026-11-01T12:00:00Z"},
                    "indexedAt": "2026-11-26T00:00:00Z", "likeCount": followers, "repostCount": 0,
                    "replyCount": 3}}),
                    json!({"post": {"uri": POST, "author": own}}),
                ]);
            }
            json!({"feed": feed})
        }
        "/xrpc/app.bsky.feed.getPosts" => {
            let uris: Vec<_> = url::form_urlencoded::parse(uri.query().unwrap().as_bytes())
                .inspect(|(key, _)| assert_eq!(key, "uris"))
                .map(|(_, value)| value)
                .collect();
            assert!((1..=25).contains(&uris.len()));
            let mut posts: Vec<_> = uris
                .into_iter()
                .map(|uri| {
                    assert!(uri.starts_with(&format!("at://{DID}/app.bsky.feed.post/")));
                    json!({"uri": uri, "author": author(DID, HANDLE),
                    "record": {"createdAt": "2026-11-01T12:00:00Z", "text": "Refreshed"},
                    "likeCount": followers, "replyCount": 3})
                })
                .collect();
            if posts.iter().any(|post| post["uri"] == POST) {
                posts.push(
                    json!({"uri": POST, "author": author("did:plc:someone", "someone.bsky.social"),
                    "record": {"text": "PRIVATE THIRD-PARTY REFRESH TEXT"}}),
                );
            }
            json!({"posts": posts})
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
            let mut thread = json!({"thread": {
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
            }});
            if metrics.duplicate_reply.load(Relaxed) {
                let children = thread["thread"]["replies"].as_array_mut().unwrap();
                children[2] = children[1].clone();
            }
            thread
        }
        "/v9/projects/prj_synthetic" | "/v9/projects/prj_secondary" => {
            let id = uri.path().rsplit('/').next().unwrap();
            let (_, team) = verify_vercel(&headers, &query, id);
            json!({"id": id, "name": "kirzner-staging", "accountId": team})
        }
        "/v1/query/web-analytics/visits/aggregate" => {
            let (multiplier, _) = verify_vercel(&headers, &query, &query["projectId"]);
            let views = views * multiplier;
            assert_eq!(query["by"], "requestPath");
            assert_eq!(query["limit"], "100");
            metrics
                .windows
                .lock()
                .unwrap()
                .push((query["since"].clone(), query["until"].clone()));
            let since = parse_time(&query["since"]);
            let until = parse_time(&query["until"]);
            assert!(query["since"].ends_with("T00:00:00.000Z"));
            assert!(query["until"].ends_with("T23:59:59.999Z"));
            match until.date().to_julian_day() - since.date().to_julian_day() + 1 {
                1 => json!({"data": [{"requestPath": "/", "pageviews": views, "visitors": 0}]}),
                7 => {
                    let mut data = vec![json!({"requestPath": "/", "pageviews": views + 8})];
                    if !metrics.omit_older_path.load(Relaxed) {
                        data.push(
                            json!({"requestPath": "/blog/older", "pageviews": 8, "visitors": 7}),
                        );
                    }
                    json!({"data": data})
                }
                _ => panic!("unexpected UTC analytics window"),
            }
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(result).into_response()
}

fn verify_vercel(
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
    id: &str,
) -> (i64, &'static str) {
    let (multiplier, team, token) = match id {
        "prj_synthetic" => (1, "team_synthetic", VERCEL_TOKEN),
        "prj_secondary" => (10, "team_secondary", SECOND_VERCEL_TOKEN),
        _ => panic!("unexpected Vercel project"),
    };
    assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {token}"));
    assert_eq!(query["teamId"], team);
    (multiplier, team)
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
    seed_vercel_project(store, "prj_synthetic", "team_synthetic", VERCEL_TOKEN).await
}

async fn seed_vercel_project(store: &Store, project: &str, team: &str, token: &str) -> String {
    store
        .create(
            &Actor::system(),
            &Payload::Vercel {
                project_id: project.into(),
                team_id: Some(team.into()),
                token: token.into(),
            },
            &Verification {
                identity: VerifiedIdentity::Vercel {
                    project_name: "kirzner-staging".into(),
                    project_id: project.into(),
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
async fn bluesky_collects_canonical_posts_without_body_text() {
    let (db, store) = fixture().await;
    let id = seed_bluesky(&store).await;
    let mock = Mock::start().await;
    let collected = mock
        .collector
        .collect(
            &db,
            &store,
            Platforms::Bluesky,
            parse_time("2026-11-27T10:00:00Z"),
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (collected.accounts, collected.posts, collected.attention),
        (1, 2, 1)
    );
    let value = summary(&db).await;
    exact_keys(
        &value,
        "collected_at accounts posts page_views attention daily_series publications",
    );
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
    assert!(
        posts
            .iter()
            .all(|post| post["text_excerpt"].is_null() && post["title"].is_null())
    );
    let items = array(&value, "attention");
    assert_eq!(items.len(), 1);
    exact_keys(&items[0], "id platform post_url kind summary created_at");
    assert_eq!(items[0]["kind"], "unreplied_comment");
    assert_eq!(items[0]["post_url"], post["url"]);
    let text = items[0]["summary"].as_str().unwrap();
    assert!(text.chars().count() <= 140);
    assert!(!text.contains(['\n', '@']));
    assert!(posts.iter().all(|post| post["actor_id"] == DID));
    let exported = value.to_string();
    assert!(!exported.contains("PRIVATE THIRD-PARTY FEED TEXT"));
    assert!(!exported.contains("PRIVATE COMMENT TEXT"));
    assert!(!exported.contains("reader.bsky.social"));
    assert!(!exported.contains("CUSTOM-HANDLE.example"));
    assert!(!exported.contains("UNPREFIXED_PRIVATE_VALUE"));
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
            &db,
            &store,
            Platforms::Vercel,
            parse_time("2026-12-01T00:30:00+08:00"),
            &[],
        )
        .await
        .unwrap();
    assert_eq!(collected.page_views, 2);
    let mut windows = mock.metrics.windows.lock().unwrap().clone();
    windows.sort_unstable();
    assert_eq!(
        windows,
        [
            (
                "2026-11-23T00:00:00.000Z".to_owned(),
                "2026-11-29T23:59:59.999Z".to_owned()
            ),
            (
                "2026-11-29T00:00:00.000Z".to_owned(),
                "2026-11-29T23:59:59.999Z".to_owned()
            ),
        ]
    );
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
async fn vercel_emits_null_metrics_for_explicitly_tracked_paths_never_returned() {
    let (db, store) = fixture().await;
    seed_vercel(&store).await;
    let mock = Mock::start().await;
    let track = [
        "prj_synthetic=/never-seen".to_owned(),
        "prj_synthetic=/also-never-seen".to_owned(),
    ];
    for (date, paths) in [
        ("2026-11-29T10:00:00Z", track.as_slice()),
        ("2026-11-30T10:00:00Z", &[]),
    ] {
        let at = parse_time(date);
        let collected = mock
            .collector
            .collect(&db, &store, Platforms::Vercel, at, paths)
            .await
            .unwrap();
        assert_eq!(collected.page_views, 4);
        let summary = summary(&db).await;
        let expected_date = at.date().to_string();
        for path in ["/never-seen", "/also-never-seen"] {
            let tracked = array(&summary, "page_views")
                .iter()
                .find(|page| page["request_path"] == path)
                .unwrap();
            assert_eq!(tracked["snapshot_date"], expected_date);
            for field in [
                "pageviews_day",
                "visitors_day",
                "pageviews_7d",
                "visitors_7d",
            ] {
                assert!(tracked[field].is_null());
            }
        }
    }
}

struct VercelBackfillMock {
    weekly_rows: usize,
    reject_first_batch: bool,
    filters: Mutex<Vec<String>>,
}

async fn mock_vercel_backfill(
    State(mock): State<Arc<VercelBackfillMock>>,
    uri: Uri,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let project_id = "prj_synthetic";
    let (_, team) = verify_vercel(&headers, &query, project_id);
    if uri.path() == "/v9/projects/prj_synthetic" {
        return Json(json!({"id": project_id, "name": "synthetic-project", "accountId": team}))
            .into_response();
    }
    assert_eq!(uri.path(), "/v1/query/web-analytics/visits/aggregate");
    assert_eq!(query["projectId"], project_id);
    assert_eq!(query["by"], "requestPath");
    assert_eq!(query["limit"], "100");
    assert_eq!(query["until"], "2026-11-29T23:59:59.999Z");

    let data: Vec<_> = match (query["since"].as_str(), query.get("filter")) {
        ("2026-11-29T00:00:00.000Z", None) => (0..9)
            .map(|i| json!({"requestPath": format!("/daily-{i}"), "pageviews": 1}))
            .chain([json!({"requestPath": "/quoted'path", "pageviews": 1})])
            .collect(),
        ("2026-11-23T00:00:00.000Z", None) => (0..mock.weekly_rows - 1)
            .map(|i| json!({"requestPath": format!("/popular-{i}"), "pageviews": 8}))
            .chain([json!({"requestPath": "Others", "pageviews": 10})])
            .collect(),
        ("2026-11-23T00:00:00.000Z", Some(filter)) => {
            let mut filters = mock.filters.lock().unwrap();
            let reject = mock.reject_first_batch && filters.is_empty();
            filters.push(filter.clone());
            if reject {
                return StatusCode::BAD_REQUEST.into_response();
            }
            filter
                .split(" or ")
                .map(|clause| {
                    let path = clause
                        .strip_prefix("requestPath eq '")
                        .and_then(|literal| literal.strip_suffix('\''))
                        .unwrap();
                    json!({"requestPath": path, "pageviews": 4, "visitors": 3})
                })
                .chain([json!({"requestPath": "/popular-0", "pageviews": 1})])
                .collect()
        }
        _ => panic!("unexpected Vercel analytics query"),
    };
    Json(json!({"data": data})).into_response()
}

async fn collect_vercel_backfill_fixture(
    weekly_rows: usize,
    reject_first_batch: bool,
) -> (Value, Vec<String>) {
    let (db, store) = fixture().await;
    seed_vercel(&store).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let mock = Arc::new(VercelBackfillMock {
        weekly_rows,
        reject_first_batch,
        filters: Mutex::new(Vec::new()),
    });
    let app = Router::new()
        .fallback(mock_vercel_backfill)
        .with_state(mock.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let collector = Collector::loopback(base.clone(), base).unwrap();
    let collected = collector
        .collect(
            &db,
            &store,
            Platforms::Vercel,
            parse_time("2026-11-30T10:00:00Z"),
            &[
                "prj_synthetic=/tracked-only".to_owned(),
                "prj_synthetic=/daily-0".to_owned(),
                "prj_synthetic=/tracked&+%".to_owned(),
            ],
        )
        .await;
    server.abort();
    collected.unwrap();
    let filters = mock.filters.lock().unwrap().clone();
    (summary(&db).await, filters)
}

fn vercel_page<'a>(summary: &'a Value, path: &str) -> &'a Value {
    array(summary, "page_views")
        .iter()
        .find(|page| page["request_path"] == path)
        .unwrap()
}

#[tokio::test]
async fn vercel_backfills_missing_daily_and_tracked_paths_when_weekly_limit_is_hit() {
    let (data, filters) = collect_vercel_backfill_fixture(100, false).await;
    let first = (0..9)
        .map(|i| format!("requestPath eq '/daily-{i}'"))
        .chain(["requestPath eq '/tracked&+%'".to_owned()])
        .collect::<Vec<_>>()
        .join(" or ");
    assert_eq!(
        filters,
        [first, "requestPath eq '/tracked-only'".to_owned()]
    );

    let daily = vercel_page(&data, "/daily-0");
    assert_eq!(daily["pageviews_day"], 1);
    assert_eq!(daily["pageviews_7d"], 4);
    assert_eq!(daily["visitors_7d"], 3);
    for path in ["/tracked&+%", "/tracked-only"] {
        let tracked = vercel_page(&data, path);
        assert!(tracked["pageviews_day"].is_null());
        assert_eq!(tracked["pageviews_7d"], 4);
    }
    assert_eq!(vercel_page(&data, "/popular-0")["pageviews_7d"], 8);
    assert!(vercel_page(&data, "/quoted'path")["pageviews_7d"].is_null());
}

#[tokio::test]
async fn vercel_skips_backfill_when_weekly_response_is_below_limit() {
    let (data, filters) = collect_vercel_backfill_fixture(99, false).await;
    assert!(filters.is_empty());
    assert!(vercel_page(&data, "/daily-0")["pageviews_7d"].is_null());
    assert!(vercel_page(&data, "/tracked-only")["pageviews_7d"].is_null());
}

#[tokio::test]
async fn vercel_keeps_primary_analytics_and_continues_after_rejected_backfill_filter() {
    let (data, filters) = collect_vercel_backfill_fixture(100, true).await;
    assert_eq!(filters.len(), 2);
    let daily = vercel_page(&data, "/daily-0");
    assert_eq!(daily["pageviews_day"], 1);
    assert!(daily["pageviews_7d"].is_null());
    assert_eq!(vercel_page(&data, "/popular-0")["pageviews_7d"], 8);
    assert_eq!(vercel_page(&data, "/tracked-only")["pageviews_7d"], 4);
}

#[tokio::test]
async fn tracked_paths_are_project_scoped_and_validation_rejects_other_project_tokens() {
    let (db, store) = fixture().await;
    seed_vercel(&store).await;
    seed_vercel_project(
        &store,
        "prj_secondary",
        "team_secondary",
        SECOND_VERCEL_TOKEN,
    )
    .await;
    let mock = Mock::start().await;
    let run = async |specs: &[String]| {
        mock.collector
            .collect(
                &db,
                &store,
                Platforms::Vercel,
                parse_time("2026-11-30T10:00:00Z"),
                specs,
            )
            .await
    };
    for spec in [
        "/unscoped",
        "prj_missing=/unknown",
        "prj_synthetic=relative",
        "prj_synthetic=/white space",
        "prj_synthetic=/line\nbreak",
    ] {
        assert!(matches!(run(&[spec.to_owned()]).await, Err(Error::Invalid)));
    }
    let safe_path = "prj_secondary=/must-not-persist".to_owned();
    let secret_path = format!("prj_synthetic=/unsafe/{SECOND_VERCEL_TOKEN}");
    assert!(matches!(
        run(&[safe_path, secret_path]).await,
        Err(Error::Invalid)
    ));
    let collected = run(&["prj_synthetic=/only-primary".to_owned()])
        .await
        .unwrap();
    assert_eq!(collected.page_views, 5);
    let result = summary(&db).await;
    let pages = array(&result, "page_views");
    let project = pages
        .iter()
        .find(|page| page["pageviews_day"] == 4)
        .unwrap();
    let tracked: Vec<_> = pages
        .iter()
        .filter(|page| page["request_path"] == "/only-primary")
        .collect();
    assert_eq!(tracked.len(), 1);
    assert_eq!(tracked[0]["project_slug"], project["project_slug"]);
    let exported = result.to_string();
    assert!(!exported.contains(SECOND_VERCEL_TOKEN));
    assert!(!exported.contains("must-not-persist"));
}

#[tokio::test]
async fn vercel_keeps_project_baselines_separate_and_marks_omitted_paths_unknown() {
    let (db, store) = fixture().await;
    seed_vercel(&store).await;
    let mock = Mock::start().await;
    let run = async |date| {
        mock.collector
            .collect(&db, &store, Platforms::Vercel, parse_time(date), &[])
            .await
            .unwrap();
    };
    run("2026-11-23T10:00:00Z").await;
    let primary = summary(&db).await;
    let primary_slug = primary["page_views"][0]["project_slug"].as_str().unwrap();
    assert_eq!(primary_slug, "kirzner-staging");
    seed_vercel_project(
        &store,
        "prj_secondary",
        "team_secondary",
        SECOND_VERCEL_TOKEN,
    )
    .await;
    run("2026-11-23T11:00:00Z").await;
    let previous = summary(&db).await;
    let previous = array(&previous, "page_views");
    assert_eq!(previous.len(), 4);
    let secondary_slug = previous
        .iter()
        .map(|page| page["project_slug"].as_str().unwrap())
        .find(|slug| *slug != primary_slug)
        .unwrap();
    assert!(secondary_slug.starts_with("kirzner-staging-"));
    assert!(
        previous
            .iter()
            .any(|page| page["project_slug"] == primary_slug)
    );
    mock.metrics.omit_older_path.store(true, Relaxed);
    mock.metrics.views.store(7, Relaxed);
    run("2026-11-30T10:00:00Z").await;
    let latest = summary(&db).await;
    let pages = array(&latest, "page_views");
    assert_eq!(pages.len(), 4);
    for page in pages {
        assert_eq!(page["snapshot_date"], "2026-11-30");
        assert_eq!(page["wow"]["baseline_date"], "2026-11-23");
        assert!(page.get("project_id").is_none());
    }
    for (slug, current, delta) in [(primary_slug, 7, 3), (secondary_slug, 70, 30)] {
        let home = pages
            .iter()
            .find(|page| page["project_slug"] == slug && page["request_path"] == "/")
            .unwrap();
        assert_eq!(home["pageviews_day"], current);
        assert_eq!(home["wow"]["pageviews_day"], delta);
    }
    for older in pages
        .iter()
        .filter(|page| page["request_path"] == "/blog/older")
    {
        assert_eq!(older["request_path"], "/blog/older");
        for field in [
            "pageviews_day",
            "visitors_day",
            "pageviews_7d",
            "visitors_7d",
        ] {
            assert!(older[field].is_null());
            assert!(older["wow"][field].is_null());
        }
    }
}

#[tokio::test]
async fn bluesky_refreshes_stored_and_confirmed_posts_outside_the_feed() {
    let (db, store) = fixture().await;
    seed_bluesky(&store).await;
    let mock = Mock::start().await;
    let run = async |date| {
        mock.collector
            .collect(&db, &store, Platforms::Bluesky, parse_time(date), &[])
            .await
            .unwrap();
    };
    run("2026-11-23T10:00:00Z").await;
    let mut workspace = db.load_workspace("local").await.unwrap();
    workspace.revision = 1;
    workspace.attempts.push(serde_json::from_value(json!({
        "id": "confirmed-attempt", "kind": "publish_package", "experiment_id": "example",
        "proposal_version": 1, "snapshot": {}, "brief_markdown": "", "execution_refs": [],
        "returns": [], "reviews": [], "reconciliations": [], "created_at": 0,
        "publish_package": {"article_id": "article", "platform": "bluesky", "digest": "synthetic"}
    })).unwrap());
    workspace.experiments.push(serde_json::from_value(json!({
        "id": "example", "proposals": [], "decisions": [], "observations": [], "next_steps": [],
        "actions": [{"id": "confirmed-action", "version": 1,
            "reference": format!("https://bsky.app/profile/{HANDLE}/post/confirmed"),
            "note": "", "self_prepared": false, "publish_attempt_id": "confirmed-attempt", "recorded_at": 0}]
    })).unwrap());
    workspace.articles.push(
        serde_json::from_value(json!({
            "id": "article", "title": "Workspace title", "tags": [],
            "source_sha256": "synthetic", "normalized_body_sha256": "synthetic", "assets": []
        }))
        .unwrap(),
    );
    db.commit_workspace(0, &workspace).await.unwrap();

    mock.metrics.followers.store(10, Relaxed);
    mock.metrics.omit_older_post.store(true, Relaxed);
    run("2026-11-30T10:00:00Z").await;
    let latest = summary(&db).await;
    let posts = array(&latest, "posts");
    assert_eq!(posts.len(), 3);
    let older = posts.iter().find(|post| post["uri"] == POST).unwrap();
    assert_eq!(older["snapshot_date"], "2026-11-30");
    assert_eq!(older["likes"], 10);
    assert!(older["text_excerpt"].is_null());
    assert_eq!(older["unreplied_comments_count"], 1);
    assert_eq!(older["wow"]["likes"], 5);
    let confirmed = posts
        .iter()
        .find(|post| post["uri"] == format!("at://{DID}/app.bsky.feed.post/confirmed"))
        .unwrap();
    assert_eq!(confirmed["snapshot_date"], "2026-11-30");
    assert_eq!(confirmed["likes"], 10);
    assert_eq!(confirmed["title"], "Workspace title");
    assert!(confirmed["text_excerpt"].is_null());
    assert!(confirmed["wow"].is_null());
}

#[tokio::test]
async fn wow_uses_latest_eligible_snapshot_and_resolves_attention() {
    let (db, store) = fixture().await;
    seed_bluesky(&store).await;
    seed_vercel(&store).await;
    let mock = Mock::start().await;
    let run = async |date| {
        mock.collector
            .collect(&db, &store, Platforms::All, parse_time(date), &[])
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
    mock.metrics.duplicate_reply.store(true, Relaxed);
    run("2026-12-01T15:00:00Z").await;
    let current = summary(&db).await;
    assert!(current["posts"][0]["unreplied_comments_count"].is_null());
    assert_eq!(current["attention"][0]["id"], initial_attention);

    mock.metrics.duplicate_reply.store(false, Relaxed);
    run("2026-12-01T16:00:00Z").await;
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
            &db,
            &store,
            Platforms::Bluesky,
            parse_time("2026-11-27T10:00:00Z"),
            &[],
        )
        .await;
    assert!(matches!(result, Err(Error::ProviderUnavailable)));
    assert!(array(&summary(&db).await, "accounts").is_empty());
    assert_audit_pair(&store, id, "error").await;
}

#[tokio::test]
async fn daily_series_uses_utc_measurement_days_and_preserves_unknown_counts() {
    let (db, store) = fixture().await;
    seed_bluesky(&store).await;
    seed_vercel(&store).await;
    let mock = Mock::start().await;
    let today = OffsetDateTime::now_utc();
    let day = |ago| (today - Duration::days(ago)).date().to_string();
    let collect = async |ago, platform| {
        mock.collector
            .collect(&db, &store, platform, today - Duration::days(ago), &[])
            .await
            .unwrap();
    };
    collect(14, Platforms::All).await;
    collect(13, Platforms::Bluesky).await;
    collect(12, Platforms::Vercel).await;
    mock.metrics.views.store(-1, Relaxed);
    collect(2, Platforms::Vercel).await;
    mock.metrics.views.store(0, Relaxed);
    collect(1, Platforms::Vercel).await;
    collect(0, Platforms::Bluesky).await;
    collect(-1, Platforms::Bluesky).await;

    let data = summary(&db).await;
    assert_eq!(
        data["daily_series"],
        json!([
            {"date": day(13), "blog_views": 4, "bluesky_interactions": 8, "tracked_posts": 2},
            {"date": day(3), "blog_views": null, "bluesky_interactions": null, "tracked_posts": null},
            {"date": day(2), "blog_views": 0, "bluesky_interactions": null, "tracked_posts": null},
            {"date": day(0), "blog_views": null, "bluesky_interactions": 8, "tracked_posts": 2}
        ])
    );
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
            json!({"collected_at": null, "accounts": [], "posts": [], "page_views": [], "attention": [], "daily_series": [], "publications": []})
        );
    }
}

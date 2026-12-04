//! Synthetic X HTTP fixtures. No real token, post, or paid API call is used.
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use kirzner::{
    AppState, BusinessStore,
    campaigns_track::{CHANNELS, XCampaignPublishError, x_campaign_credential},
    credentials::{
        Actor, AuditFilter, Database, Error, Store,
        auth::Scope,
        crypto::{Keys, MasterKey, random},
        http,
        providers::LiveVerifier,
    },
    monitoring::{Collector, Platforms},
    x::{self, Image, Post, Publication, X},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    },
};
use time::OffsetDateTime;
use tower::ServiceExt;
use url::Url;

const REDIRECT_URI: &str = "https://kirzner.example/api/credentials/oauth/x/callback";
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct OAuthEnv {
    _lock: MutexGuard<'static, ()>,
    public_base: Option<OsString>,
    redirect: Option<OsString>,
}

impl OAuthEnv {
    fn configure() -> Self {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let public_base = std::env::var_os("KIRZNER_PUBLIC_BASE_URL");
        let redirect = std::env::var_os("KIRZNER_X_REDIRECT_URI");
        unsafe {
            std::env::set_var("KIRZNER_PUBLIC_BASE_URL", "https://kirzner.example");
            std::env::remove_var("KIRZNER_X_REDIRECT_URI");
        }
        Self {
            _lock: lock,
            public_base,
            redirect,
        }
    }
}

impl Drop for OAuthEnv {
    fn drop(&mut self) {
        unsafe {
            match self.public_base.take() {
                Some(value) => std::env::set_var("KIRZNER_PUBLIC_BASE_URL", value),
                None => std::env::remove_var("KIRZNER_PUBLIC_BASE_URL"),
            }
            match self.redirect.take() {
                Some(value) => std::env::set_var("KIRZNER_X_REDIRECT_URI", value),
                None => std::env::remove_var("KIRZNER_X_REDIRECT_URI"),
            }
        }
    }
}

fn configure_oauth_env() -> OAuthEnv {
    OAuthEnv::configure()
}

const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const APP_ID: &str = "synthetic-app";
const APP_SECRET: &str = "synthetic-app-secret";
const ACCESS: &str = "synthetic-access";
const REFRESH: &str = "synthetic-refresh";
const ACCESS_2: &str = "synthetic-rotated-access";
const REFRESH_2: &str = "synthetic-rotated-refresh";
const CODE: &str = "synthetic-code";
const BIND: &str = "kirzner_x_oauth_bind";
const OWNER_ID: &str = "123456789";
const START: &str = "/api/credentials/oauth/x/start";
const CALLBACK: &str = "/api/credentials/oauth/x/callback";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let suffix = URL_SAFE_NO_PAD.encode(random::<16>().unwrap());
        let dir = std::env::temp_dir().join(format!("kirzner-x-{suffix}"));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn url(&self) -> String {
        format!("sqlite://{}", self.0.join("kirzner.sqlite3").display())
    }

    fn image(&self, name: &str, bytes: &[u8], alt: &str) -> Image {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        Image {
            path,
            alt: alt.into(),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    _scratch: Scratch,
    business: BusinessStore,
    database: Database,
    store: Store,
    router: Router,
    x: X,
    mock: Arc<Mock>,
    owner: String,
    actor: Actor,
}

struct Mock {
    base: Url,
    browser: Url,
    challenge: Mutex<String>,
    calls: Mutex<Vec<String>>,
    posts: Mutex<Vec<Value>>,
    chunks: Mutex<Vec<Vec<u8>>>,
    alts: Mutex<Vec<String>>,
    profile_id: Mutex<String>,
    expires_in: AtomicI64,
    refreshes: AtomicUsize,
    invalid_tweet: AtomicBool,
    redirect_media: AtomicBool,
    browser_requests: AtomicUsize,
    foreign_post: AtomicBool,
    metric_spellings: Mutex<MetricSpellings>,
    lookup_failure: Mutex<Option<LookupFailure>>,
}

#[derive(Clone, Copy)]
enum MetricSpellings {
    Current,
    Legacy,
    Both,
    NegativePreferred,
}

#[derive(Clone, Copy)]
enum LookupFailure {
    ErrorsOnly,
    PartialWithErrors,
    PartialWithoutErrors,
    Duplicate,
}

impl Fixture {
    async fn new() -> Self {
        let scratch = Scratch::new();
        let business = BusinessStore::connect(&scratch.url()).await.unwrap();
        let database = business.credential_database();
        let keys = Keys::new(MasterKey::parse(KEY).unwrap(), None).unwrap();
        let store = database.open(keys).await.unwrap();
        let actor = Actor::owner("owner").unwrap();
        store.import_x_app(&actor, &app_json()).await.unwrap();
        let owner = database
            .issue_token(Scope::Owner, "owner", &[])
            .await
            .unwrap()
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let browser_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let browser = Url::parse(&format!(
            "http://{}/",
            browser_listener.local_addr().unwrap()
        ))
        .unwrap();
        let mock = Arc::new(Mock {
            base: base.clone(),
            browser: browser.clone(),
            challenge: Mutex::default(),
            calls: Mutex::default(),
            posts: Mutex::default(),
            chunks: Mutex::default(),
            alts: Mutex::default(),
            profile_id: Mutex::new(OWNER_ID.into()),
            expires_in: AtomicI64::new(7200),
            refreshes: AtomicUsize::default(),
            invalid_tweet: AtomicBool::default(),
            redirect_media: AtomicBool::default(),
            browser_requests: AtomicUsize::default(),
            foreign_post: AtomicBool::default(),
            metric_spellings: Mutex::new(MetricSpellings::Current),
            lookup_failure: Mutex::default(),
        });
        tokio::spawn(
            axum::serve(
                listener,
                Router::new().fallback(upstream).with_state(mock.clone()),
            )
            .into_future(),
        );
        let browser_router = Router::new()
            .fallback(async |State(mock): State<Arc<Mock>>| {
                mock.browser_requests.fetch_add(1, Ordering::SeqCst);
                StatusCode::BAD_REQUEST
            })
            .with_state(mock.clone());
        tokio::spawn(axum::serve(browser_listener, browser_router).into_future());
        let x = X::loopback(base, browser).unwrap();
        let router = http::router_with_x(
            database.clone(),
            store.clone(),
            Arc::new(LiveVerifier),
            x.clone(),
        );
        Self {
            _scratch: scratch,
            business,
            database,
            store,
            router,
            x,
            mock,
            owner,
            actor,
        }
    }

    async fn begin(&self) -> (String, String) {
        let response = request(&self.router, Method::POST, START, Some(&self.owner), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(cookie.starts_with(&format!("{BIND}=")));
        assert!(cookie.ends_with(
            "; HttpOnly; SameSite=Lax; Path=/api/credentials/oauth/x/callback; Max-Age=600; Secure"
        ));
        let cookie = cookie.split(';').next().unwrap().to_string();
        let binding = cookie.split_once('=').unwrap().1;
        assert_eq!(URL_SAFE_NO_PAD.decode(binding).unwrap().len(), 32);
        let url = json_response(response).await["authorize_url"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!url.contains(APP_SECRET));
        assert!(!url.contains(binding));
        let url = Url::parse(&url).unwrap();
        assert_eq!(url.origin(), self.mock.browser.origin());
        assert_eq!(url.path(), "/i/oauth2/authorize");
        let params: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["response_type"], "code");
        assert_eq!(params["client_id"], APP_ID);
        assert_eq!(params["redirect_uri"], REDIRECT_URI);
        assert_eq!(
            params["scope"],
            "tweet.read tweet.write users.read media.write offline.access"
        );
        assert_eq!(params["code_challenge_method"], "S256");
        assert!(!params.contains_key("code_verifier"));
        assert_eq!(URL_SAFE_NO_PAD.decode(&params["state"]).unwrap().len(), 32);
        assert_ne!(params["state"], binding);
        *self.mock.challenge.lock().unwrap() = params["code_challenge"].clone();
        (
            format!("{CALLBACK}?code={CODE}&state={}", params["state"]),
            cookie,
        )
    }

    async fn connect(&self) -> String {
        let (callback, cookie) = self.begin().await;
        let response = request(&self.router, Method::GET, &callback, None, Some(&cookie)).await;
        assert_connected(response).await;
        self.member_id().await
    }

    async fn member_id(&self) -> String {
        let row = self
            .store
            .list()
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.account_label == format!("x:{OWNER_ID}"))
            .unwrap();
        assert_eq!(row.provider, "x");
        assert_eq!(row.kind, "oauth_token");
        row.id
    }

    fn collector(&self) -> Collector {
        Collector::loopback(self.mock.base.clone(), self.mock.base.clone())
            .unwrap()
            .with_x(self.x.clone())
    }

    async fn summary(&self) -> Value {
        let monitoring = self
            .database
            .issue_token(Scope::Monitoring, "monitor", &[])
            .await
            .unwrap();
        let router = kirzner::router(
            AppState::new(self.business.clone(), self._scratch.0.clone()),
            self._scratch.0.clone(),
        );
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/api/monitoring/summary")
                    .header(header::HOST, "127.0.0.1")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", monitoring.as_str()),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        json_response(response).await
    }

    async fn assert_audit_pair(&self, member: &str, target: &str, outcome: &str) {
        let events = self
            .store
            .audit(AuditFilter {
                credential_id: Some(member.into()),
                ..AuditFilter::default()
            })
            .await
            .unwrap()
            .events;
        let terminal = events
            .iter()
            .find(|e| {
                e.action == "use"
                    && e.target_action.as_deref() == Some(target)
                    && e.outcome == outcome
            })
            .unwrap();
        assert!(events.iter().any(|e| e.action == "use_started"
            && e.target_action == terminal.target_action
            && Some(&e.id) == terminal.operation_id.as_ref()));
    }
}

fn app_json() -> Vec<u8> {
    serde_json::to_vec(&json!({"client_id": APP_ID, "client_secret": APP_SECRET})).unwrap()
}

async fn request(
    router: &Router,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
) -> Response {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(bearer) = bearer {
        req = req.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    response
}

async fn json_response(response: Response) -> Value {
    let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    let as_text = std::str::from_utf8(&body).unwrap();
    for private in [
        APP_SECRET,
        ACCESS,
        REFRESH,
        ACCESS_2,
        REFRESH_2,
        CODE,
        "synthetic-excerpt",
    ] {
        assert!(!as_text.contains(private), "unexpected secret in response");
    }
    serde_json::from_slice(&body).unwrap()
}

async fn assert_connected(response: Response) {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        response.headers()[header::SET_COOKIE],
        format!("{BIND}=; HttpOnly; SameSite=Lax; Path={CALLBACK}; Max-Age=0; Secure")
    );
    assert_eq!(
        json_response(response).await,
        json!({"status": "connected"})
    );
}

async fn upstream(State(state): State<Arc<Mock>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    state
        .calls
        .lock()
        .unwrap()
        .push(format!("{} {path}", parts.method));
    let auth = parts.headers[header::AUTHORIZATION].to_str().unwrap();
    let body = to_bytes(body, 6 * 1024 * 1024).await.unwrap();
    let query: BTreeMap<String, String> =
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    if path == "/2/oauth2/token" {
        assert_eq!(parts.method, Method::POST);
        assert_eq!(
            auth,
            format!(
                "Basic {}",
                STANDARD.encode(format!("{APP_ID}:{APP_SECRET}"))
            )
        );
        let params: BTreeMap<String, String> =
            url::form_urlencoded::parse(&body).into_owned().collect();
        return match params["grant_type"].as_str() {
            "authorization_code" => {
                assert_eq!(params["code"], CODE);
                assert_eq!(params["redirect_uri"], REDIRECT_URI);
                let verifier = &params["code_verifier"];
                assert_eq!(URL_SAFE_NO_PAD.decode(verifier).unwrap().len(), 32);
                assert_eq!(
                    *state.challenge.lock().unwrap(),
                    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
                );
                axum::Json(json!({"access_token":ACCESS,"refresh_token":REFRESH,
                    "expires_in":state.expires_in.load(Ordering::SeqCst)}))
                .into_response()
            }
            "refresh_token" => {
                assert_eq!(params["refresh_token"], REFRESH);
                state.refreshes.fetch_add(1, Ordering::SeqCst);
                axum::Json(
                    json!({"access_token":ACCESS_2,"refresh_token":REFRESH_2,"expires_in":7200}),
                )
                .into_response()
            }
            _ => panic!("unexpected grant"),
        };
    }
    assert_eq!(
        auth,
        if state.refreshes.load(Ordering::SeqCst) > 0 {
            format!("Bearer {ACCESS_2}")
        } else {
            format!("Bearer {ACCESS}")
        }
    );
    match (parts.method, path) {
        (Method::GET, "/2/users/me") => {
            if !query.is_empty() {
                assert_eq!(query["user.fields"], "public_metrics");
            }
            let metrics = match *state.metric_spellings.lock().unwrap() {
                MetricSpellings::Current => json!({"followers_count": 27, "post_count": 3}),
                MetricSpellings::Legacy => json!({"followers_count": 27, "tweet_count": 4}),
                MetricSpellings::Both => {
                    json!({"followers_count": 27, "post_count": 6, "tweet_count": -4})
                }
                MetricSpellings::NegativePreferred => {
                    json!({"followers_count": 27, "post_count": -6, "tweet_count": 4})
                }
            };
            axum::Json(
                json!({"data": {"id": *state.profile_id.lock().unwrap(), "name": APP_SECRET,
                "username": "verified_user", "public_metrics": metrics}}),
            )
            .into_response()
        }
        (Method::POST, "/2/media/upload/initialize") => {
            if state.redirect_media.load(Ordering::SeqCst) {
                return (
                    StatusCode::TEMPORARY_REDIRECT,
                    [(
                        header::LOCATION,
                        state.browser.join("upload-stolen").unwrap().to_string(),
                    )],
                )
                    .into_response();
            }
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["media_category"], "tweet_image");
            assert_eq!(body["media_type"], "image/png");
            assert!(body["total_bytes"].as_u64().unwrap() > 0);
            axum::Json(json!({"data":{"id":"555"}})).into_response()
        }
        (Method::POST, "/2/media/upload/555/append") => {
            let body: Value = serde_json::from_slice(&body).unwrap();
            let mut chunks = state.chunks.lock().unwrap();
            assert_eq!(body["segment_index"], chunks.len());
            chunks.push(STANDARD.decode(body["media"].as_str().unwrap()).unwrap());
            StatusCode::NO_CONTENT.into_response()
        }
        (Method::POST, "/2/media/upload/555/finalize") => {
            axum::Json(json!({"data":{"id":"555","processing_info":{"state":"succeeded"}}}))
                .into_response()
        }
        (Method::POST, "/2/media/metadata") => {
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["id"], "555");
            state.alts.lock().unwrap().push(
                body["metadata"]["alt_text"]["text"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
            axum::Json(json!({"data":{"id":"555"}})).into_response()
        }
        (Method::POST, "/2/tweets") => {
            let mut posts = state.posts.lock().unwrap();
            posts.push(serde_json::from_slice(&body).unwrap());
            let id = if state.invalid_tweet.load(Ordering::SeqCst) {
                APP_SECRET.into()
            } else {
                (100 + posts.len()).to_string()
            };
            (
                StatusCode::CREATED,
                axum::Json(json!({"data": {"id": id, "text": APP_SECRET}})),
            )
                .into_response()
        }
        (Method::GET, "/2/tweets") => {
            assert_eq!(query.len(), 2);
            assert_eq!(query["post.fields"], "author_id,public_metrics");
            let author = if state.foreign_post.load(Ordering::SeqCst) {
                "4321"
            } else {
                OWNER_ID
            };
            let mut metrics = json!({"impression_count": 100, "like_count": 17,
                "reply_count": 3, "quote_count": 2});
            match *state.metric_spellings.lock().unwrap() {
                MetricSpellings::Current => metrics["repost_count"] = json!(4),
                MetricSpellings::Legacy => metrics["retweet_count"] = json!(5),
                MetricSpellings::Both => {
                    metrics["repost_count"] = json!(7);
                    metrics["retweet_count"] = json!(-5);
                }
                MetricSpellings::NegativePreferred => {
                    metrics["repost_count"] = json!(-7);
                    metrics["retweet_count"] = json!(5);
                }
            }
            let mut data: Vec<_> = query["ids"]
                .split(',')
                .map(|id| {
                    json!({
                        "id": id, "author_id": author, "text": "synthetic-excerpt",
                        "public_metrics": metrics,
                    })
                })
                .collect();
            let errors = json!([{"title": "Invalid request", "detail": ACCESS}]);
            let response = match *state.lookup_failure.lock().unwrap() {
                Some(LookupFailure::ErrorsOnly) => json!({"errors": errors}),
                Some(LookupFailure::PartialWithErrors) => {
                    data.pop();
                    json!({"data": data, "errors": errors})
                }
                Some(LookupFailure::PartialWithoutErrors) => {
                    data.pop();
                    json!({"data": data})
                }
                Some(LookupFailure::Duplicate) => {
                    data[1] = data[0].clone();
                    json!({"data": data})
                }
                None => json!({"data": data, "errors": []}),
            };
            axum::Json(response).into_response()
        }
        _ => panic!("unexpected provider path {path}"),
    }
}

#[tokio::test]
async fn pkce_callback_requires_owner_and_initiating_browser_and_reverify_keeps_subject() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    assert_eq!(
        request(&f.router, Method::POST, START, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let agent = f
        .database
        .issue_token(Scope::Agent, "agent", &[])
        .await
        .unwrap();
    assert_eq!(
        request(&f.router, Method::POST, START, Some(agent.as_str()), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let (callback, cookie) = f.begin().await;
    for invalid in [None, Some("kirzner_x_oauth_bind=wrong")] {
        let response = request(&f.router, Method::GET, &callback, None, invalid).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!response.headers().contains_key(header::SET_COOKIE));
    }
    assert!(f.mock.calls.lock().unwrap().is_empty());
    assert_connected(request(&f.router, Method::GET, &callback, None, Some(&cookie)).await).await;
    let replay = request(&f.router, Method::GET, &callback, None, Some(&cookie)).await;
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);
    assert_eq!(f.mock.calls.lock().unwrap().len(), 2);
    let member = f.member_id().await;
    let verify = format!("/api/credentials/{member}/verify");
    let response = request(&f.router, Method::POST, &verify, Some(&f.owner), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let verified = json_response(response).await;
    assert_eq!(verified["account_label"], format!("x:{OWNER_ID}"));
    assert_eq!(verified["status"], "expiring");
    f.assert_audit_pair(&member, "x.verify", "ok").await;
    *f.mock.profile_id.lock().unwrap() = "9876".into();
    let response = request(&f.router, Method::POST, &verify, Some(&f.owner), None).await;
    let verified = json_response(response).await;
    assert_eq!(verified["status"], "failed");
    assert_eq!(verified["account_label"], format!("x:{OWNER_ID}"));
    f.assert_audit_pair(&member, "x.verify", "denied").await;
}

#[tokio::test]
async fn callback_rejects_reimported_app_and_invalid_subject_without_exposing_input() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let (callback, cookie) = f.begin().await;
    f.store.import_x_app(&f.actor, &app_json()).await.unwrap();
    let response = request(&f.router, Method::GET, &callback, None, Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(json_response(response).await["code"], "version_conflict");
    assert!(f.mock.calls.lock().unwrap().is_empty());
    let (callback, cookie) = f.begin().await;
    *f.mock.profile_id.lock().unwrap() = APP_SECRET.into();
    let response = request(&f.router, Method::GET, &callback, None, Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        json_response(response).await["code"],
        "provider_unavailable"
    );
    assert_eq!(f.store.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_calls_refresh_an_expired_token_once_and_save_an_encrypted_version() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    f.mock.expires_in.store(1, Ordering::SeqCst);
    let member = f.connect().await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let expires_at = f.store.get(&member).await.unwrap().expires_at.unwrap();
    assert!(
        OffsetDateTime::parse(&expires_at, &time::format_description::well_known::Rfc3339).unwrap()
            < OffsetDateTime::now_utc()
    );
    assert_eq!(x_campaign_credential(&f.store, None).await.unwrap(), member);
    let verify = format!("/api/credentials/{member}/verify");
    let collector = f.collector();
    let (response, collected) = tokio::join!(
        request(&f.router, Method::POST, &verify, Some(&f.owner), None),
        collector.collect(
            &f.business,
            &f.store,
            Platforms::X,
            OffsetDateTime::now_utc(),
            &[]
        )
    );
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_response(response).await["current_version"], 2);
    assert_eq!(collected.unwrap().accounts, 1);
    assert_eq!(f.mock.refreshes.load(Ordering::SeqCst), 1);
    let db = sqlx::SqlitePool::connect(&f._scratch.url()).await.unwrap();
    let versions: Vec<(i32, Option<Vec<u8>>, Vec<u8>)> = sqlx::query_as(
        "SELECT version, wrapped_dek, ciphertext FROM credential_versions WHERE credential_id = ? ORDER BY version"
    ).bind(&member).fetch_all(&db).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].0, 1);
    assert_eq!(versions[1].0, 2);
    assert!(versions[0].1.is_none());
    assert!(versions[1].1.is_some());
    for (_, _, ciphertext) in versions {
        for secret in [ACCESS, REFRESH, ACCESS_2, REFRESH_2] {
            assert!(
                !ciphertext
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes())
            );
        }
    }
    f.assert_audit_pair(&member, "x.verify", "ok").await;
    f.assert_audit_pair(&member, "monitoring.fetch", "ok").await;
    db.close().await;
}

fn publication(text: &str) -> Publication {
    Publication {
        posts: vec![Post {
            text: text.into(),
            images: vec![],
        }],
        reply_to_tweet_id: None,
    }
}

#[test]
fn validates_text_image_alt_and_parent_limits_before_hashing() {
    let scratch = Scratch::new();
    let member = "11556d01-c892-42c5-85fd-2fe6be9ddf41";
    for text in ["", "  ", &"a".repeat(281), &"界".repeat(141), "nul\0text"] {
        assert_eq!(
            x::approval_hash(member, &publication(text)),
            Err(Error::Invalid)
        );
    }
    assert!(x::approval_hash(member, &publication(&"a".repeat(280))).is_ok());
    assert!(x::approval_hash(member, &publication(&"界".repeat(140))).is_ok());
    let mut work = publication("Post");
    for image in [
        scratch.image("empty", b"", "Alt"),
        scratch.image("fake.png", b"GIF89a", "Alt"),
        scratch.image("big", &vec![0; 5 * 1024 * 1024 + 1], "Alt"),
        scratch.image("blank-alt", b"\xff\xd8\xffsample", " "),
        scratch.image("long-alt", b"\xff\xd8\xffsample", &"a".repeat(1001)),
    ] {
        work.posts[0].images = vec![image];
        assert_eq!(x::approval_hash(member, &work), Err(Error::Invalid));
    }
    work.posts[0].images = vec![
        scratch.image("jpeg", b"\xff\xd8\xffsample", &"a".repeat(1000)),
        scratch.image("webp", b"RIFF\x00\x00\x00\x00WEBPVP8 ", "WebP"),
    ];
    assert!(x::approval_hash(member, &work).is_ok());
    work.reply_to_tweet_id = Some("123/45".into());
    assert_eq!(x::approval_hash(member, &work), Err(Error::Invalid));
    work.reply_to_tweet_id = None;
    work.posts[0].images = (0..5)
        .map(|n| scratch.image(&n.to_string(), b"\xff\xd8\xffsample", "Alt"))
        .collect();
    assert_eq!(x::approval_hash(member, &work), Err(Error::Invalid));
}

#[tokio::test]
async fn approved_threads_upload_exact_bytes_and_collect_owned_metrics_without_text() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let collector = f.collector();
    let at = OffsetDateTime::now_utc();
    let skipped = collector
        .collect(&f.business, &f.store, Platforms::X, at, &[])
        .await
        .unwrap();
    assert_eq!(skipped.accounts, 0);
    assert!(f.mock.calls.lock().unwrap().is_empty());

    f.mock.expires_in.store(120, Ordering::SeqCst);
    let member = f.connect().await;
    f.mock.calls.lock().unwrap().clear();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(4 * 1024 * 1024 + 7, 42);
    let mut work = publication("First");
    work.posts[0].images.push(
        f._scratch
            .image("image.png", &png, "Screenshot of the menu"),
    );
    work.posts.push(Post {
        text: "Second".into(),
        images: vec![],
    });
    work.reply_to_tweet_id = Some("99".into());
    let hash = x::approval_hash(&member, &work).unwrap();
    work.posts[0].images[0].alt.push_str(" changed");
    let error =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap_err();
    assert_eq!(error.source, Error::XApprovalMismatch);
    work.posts[0].images[0].alt = "Screenshot of the menu".into();
    work.posts[1].text.push('!');
    let error =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap_err();
    assert_eq!(error.source, Error::XApprovalMismatch);
    work.posts[1].text.pop();
    work.reply_to_tweet_id = Some("98".into());
    assert_ne!(hash, x::approval_hash(&member, &work).unwrap());
    work.reply_to_tweet_id = Some("99".into());
    let path = &work.posts[0].images[0].path;
    std::fs::write(path, b"\x89PNG\r\n\x1a\nchanged bytes").unwrap();
    let error =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap_err();
    assert_eq!(error.source, Error::XApprovalMismatch);
    assert!(f.mock.calls.lock().unwrap().is_empty());
    std::fs::write(path, &png).unwrap();

    let receipt =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap();
    assert_eq!(receipt.tweet_ids, ["101", "102"]);
    assert_eq!(receipt.approval_hash, hash);
    assert_eq!(
        *f.mock.calls.lock().unwrap(),
        [
            "POST /2/oauth2/token",
            "POST /2/media/upload/initialize",
            "POST /2/media/upload/555/append",
            "POST /2/media/upload/555/append",
            "POST /2/media/upload/555/finalize",
            "POST /2/media/metadata",
            "POST /2/tweets",
            "POST /2/tweets",
        ]
    );
    assert_eq!(f.mock.chunks.lock().unwrap().concat(), png);
    assert_eq!(*f.mock.alts.lock().unwrap(), ["Screenshot of the menu"]);
    assert_eq!(
        f.mock.posts.lock().unwrap()[0],
        json!({
            "text":"First", "reply":{"in_reply_to_tweet_id":"99"}, "media":{"media_ids":["555"]}
        })
    );
    assert_eq!(
        f.mock.posts.lock().unwrap()[1],
        json!({"text":"Second","reply":{"in_reply_to_tweet_id":"101"}})
    );
    f.assert_audit_pair(&member, "publish.post", "ok").await;

    let single = publication("Standalone");
    let single_hash = x::approval_hash(&member, &single).unwrap();
    assert_eq!(
        f.x.publish(&f.store, &f.actor, &member, &single, &single_hash)
            .await
            .unwrap()
            .tweet_ids,
        ["103"]
    );
    assert_eq!(
        f.mock.posts.lock().unwrap()[2],
        json!({"text":"Standalone"})
    );
    let collected = collector
        .collect(&f.business, &f.store, Platforms::All, at, &[])
        .await
        .unwrap();
    assert_eq!(
        (collected.accounts, collected.posts, collected.attention),
        (1, 3, 0)
    );
    f.assert_audit_pair(&member, "monitoring.fetch", "ok").await;

    let summary = f.summary().await;
    assert_eq!(summary["accounts"][0]["posts_count"], 3);
    assert_eq!(summary["accounts"][0]["followers"], 27);
    let posts = summary["posts"].as_array().unwrap();
    assert_eq!(posts.len(), 3);
    for post in posts {
        assert_eq!(post["platform"], "x");
        assert_eq!(post["views"], 100);
        assert_eq!(post["likes"], 17);
        assert_eq!(post["reposts"], 4);
        assert_eq!(post["replies"], 3);
        assert_eq!(post["quotes"], 2);
        assert_eq!(post["text_excerpt"], Value::Null);
    }
    for (spellings, posts_count, reposts) in [
        (MetricSpellings::Legacy, json!(4), json!(5)),
        (MetricSpellings::Both, json!(6), json!(7)),
        (MetricSpellings::NegativePreferred, Value::Null, Value::Null),
    ] {
        *f.mock.metric_spellings.lock().unwrap() = spellings;
        let collected = collector
            .collect(&f.business, &f.store, Platforms::X, at, &[])
            .await
            .unwrap();
        assert_eq!((collected.accounts, collected.posts), (1, 3));
        let summary = f.summary().await;
        assert_eq!(summary["accounts"][0]["posts_count"], posts_count);
        for post in summary["posts"].as_array().unwrap() {
            assert_eq!(post["reposts"], reposts);
        }
    }

    f.mock.foreign_post.store(true, Ordering::SeqCst);
    assert_eq!(
        collector
            .collect(&f.business, &f.store, Platforms::X, at, &[])
            .await
            .err(),
        Some(Error::Target)
    );
    f.assert_audit_pair(&member, "monitoring.fetch", "denied")
        .await;
}

#[tokio::test]
async fn incomplete_owned_lookups_are_audited_without_saving_partial_snapshots() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let member = f.connect().await;
    let mut work = publication("First");
    work.posts.push(Post {
        text: "Second".into(),
        images: vec![],
    });
    let hash = x::approval_hash(&member, &work).unwrap();
    f.x.publish(&f.store, &f.actor, &member, &work, &hash)
        .await
        .unwrap();

    let collector = f.collector();
    for failure in [
        LookupFailure::ErrorsOnly,
        LookupFailure::PartialWithErrors,
        LookupFailure::PartialWithoutErrors,
        LookupFailure::Duplicate,
    ] {
        *f.mock.lookup_failure.lock().unwrap() = Some(failure);
        let error = collector
            .collect(
                &f.business,
                &f.store,
                Platforms::X,
                OffsetDateTime::now_utc(),
                &[],
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error, Error::XIncompleteLookup);
        assert!(!error.to_string().contains(ACCESS));
    }
    let summary = f.summary().await;
    assert_eq!(summary["accounts"], json!([]));
    assert_eq!(summary["posts"], json!([]));
    f.assert_audit_pair(&member, "monitoring.fetch", "error")
        .await;
    let events = f
        .store
        .audit(AuditFilter {
            credential_id: Some(member),
            ..AuditFilter::default()
        })
        .await
        .unwrap()
        .events;
    let errors: Vec<_> = events
        .iter()
        .filter(|event| {
            event.action == "use" && event.target_action.as_deref() == Some("monitoring.fetch")
        })
        .collect();
    assert_eq!(errors.len(), 4);
    assert!(
        errors
            .iter()
            .all(|event| event.detail_code.as_deref() == Some("x_incomplete_lookup"))
    );
}

#[tokio::test]
async fn invalid_receipts_and_untrusted_redirects_stop_publishing() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let member = f.connect().await;
    let mut work = publication("First");
    work.posts.push(Post {
        text: "Second".into(),
        images: vec![],
    });
    let hash = x::approval_hash(&member, &work).unwrap();
    f.mock.invalid_tweet.store(true, Ordering::SeqCst);
    let error =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap_err();
    assert_eq!(error.source, Error::XPublishUnknown);
    assert!(error.confirmed_tweet_ids.is_empty());
    assert!(!error.to_string().contains(APP_SECRET));
    assert_eq!(f.mock.posts.lock().unwrap().len(), 1);
    f.assert_audit_pair(&member, "publish.post", "error").await;

    f.mock.redirect_media.store(true, Ordering::SeqCst);
    work.posts[0].images.push(
        f._scratch
            .image("redirect.png", b"\x89PNG\r\n\x1a\nsample", "Alt"),
    );
    let hash = x::approval_hash(&member, &work).unwrap();
    let error =
        f.x.publish(&f.store, &f.actor, &member, &work, &hash)
            .await
            .unwrap_err();
    assert_eq!(error.source, Error::ProviderUnavailable);
    assert_eq!(f.mock.posts.lock().unwrap().len(), 1);
    assert_eq!(f.mock.browser_requests.load(Ordering::SeqCst), 0);
    assert!(
        X::loopback(
            "https://example.com/".parse().unwrap(),
            f.mock.browser.clone()
        )
        .is_err()
    );
}

#[tokio::test]
async fn campaign_publishing_selects_only_x_members() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let select = |id| x_campaign_credential(&f.store, id);
    let app = f.store.list().await.unwrap().pop().unwrap();
    assert!(matches!(
        select(None).await,
        Err(XCampaignPublishError::NoActiveMember)
    ));
    assert!(matches!(
        select(Some(&app.id)).await,
        Err(XCampaignPublishError::NotMember)
    ));
    assert!(matches!(
        select(Some("invalid-id")).await,
        Err(XCampaignPublishError::Credential(Error::Invalid))
    ));

    let first = f.connect().await;
    assert_eq!(select(None).await.unwrap(), first);
    *f.mock.profile_id.lock().unwrap() = "9876".into();
    f.connect().await;
    assert!(matches!(
        select(None).await,
        Err(XCampaignPublishError::MultipleActiveMembers)
    ));
    assert_eq!(select(Some(&first)).await.unwrap(), first);
    f.store.revoke(&f.actor, &first).await.unwrap();
    assert!(matches!(
        select(Some(&first)).await,
        Err(XCampaignPublishError::Credential(Error::Unavailable))
    ));
    assert_ne!(select(None).await.unwrap(), first);
}

async fn stage_x_campaign(f: &Fixture, status: &str) {
    let png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC").unwrap();
    std::fs::write(f._scratch.0.join("image.png"), png).unwrap();
    let manifest = f._scratch.0.join("campaign.json");
    let channels = CHANNELS.map(|channel| {
        let mut item = json!({
            "channel": channel,
            "mode": if channel == "v2ex" { "manual_only" } else { "pack" },
            "copy_text": format!("Synthetic {channel} copy"),
        });
        if channel == "x" {
            item["status"] = json!(status);
            item["assets"] = json!([{"path": "image.png", "alt_text": "One synthetic pixel"}]);
        }
        item
    });
    std::fs::write(
        &manifest,
        serde_json::to_vec(&json!({
            "id": "campaign-id", "slug": "warmup", "title": "Synthetic campaign",
            "start_date": "2026-12-02", "end_date": "2026-12-02",
            "posts": [{
                "id": "post-id", "slug": "first-post", "seq": 1,
                "title": "Synthetic post", "target_date": "2026-12-02",
                "approval_ref": "synthetic-review", "channels": channels,
            }],
        }))
        .unwrap(),
    )
    .unwrap();
    f.business
        .campaign_store()
        .import(&manifest, &f._scratch.0)
        .await
        .unwrap();
}

#[tokio::test]
async fn campaign_publish_checks_approval_and_records_the_confirmed_url() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let member = f.connect().await;
    f.mock.calls.lock().unwrap().clear();
    stage_x_campaign(&f, "draft").await;
    let campaigns = f.business.campaign_store();
    let resolve = || {
        campaigns.resolve_x_post(
            "warmup",
            "first-post",
            &f._scratch.0,
            true,
            false,
            Some("99".into()),
        )
    };
    let sql = sqlx::SqlitePool::connect(&f._scratch.url()).await.unwrap();
    let read = || {
        sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
            "SELECT status, posted_url, posted_at FROM campaign_channel_items
         WHERE campaign_id = 'campaign-id' AND post_id = 'post-id' AND channel = 'x'",
        )
        .fetch_one(&sql)
    };
    let post = resolve().await.unwrap();
    assert!(post.publication().posts[0].images[0].path.is_absolute());
    let hash = x::approval_hash(&member, post.publication()).unwrap();
    let error = campaigns
        .publish_x(&f.x, &f.store, &f.actor, &member, post, &"0".repeat(64))
        .await
        .unwrap_err();
    assert!(
        matches!(error, XCampaignPublishError::Publish(error) if error.source == Error::XApprovalMismatch)
    );
    assert!(f.mock.calls.lock().unwrap().is_empty());
    assert_eq!(read().await.unwrap(), ("draft".into(), None, None));

    let receipt = campaigns
        .publish_x(
            &f.x,
            &f.store,
            &f.actor,
            &member,
            resolve().await.unwrap(),
            &hash,
        )
        .await
        .unwrap();
    assert_eq!(receipt.x_receipt.tweet_ids, ["101"]);
    assert_eq!(receipt.x_receipt.approval_hash, hash);
    assert_eq!(receipt.published_url, "https://x.com/i/status/101");
    assert_eq!(
        f.mock.posts.lock().unwrap().as_slice(),
        [json!({
            "text": "Synthetic x copy", "reply": {"in_reply_to_tweet_id": "99"},
            "media": {"media_ids": ["555"]},
        })]
    );
    assert_eq!(
        f.mock.alts.lock().unwrap().as_slice(),
        ["One synthetic pixel"]
    );
    let (status, url, at) = read().await.unwrap();
    assert_eq!(status, "posted");
    assert_eq!(url.as_deref(), Some(receipt.published_url.as_str()));
    assert!(at.is_some());
    assert!(
        matches!(resolve().await, Err(kirzner::campaigns_track::Error::Invalid(message)) if message.contains("already-posted"))
    );
    assert_eq!(f.mock.posts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn campaign_publish_keeps_the_receipt_when_recording_fails() {
    let _oauth_env = configure_oauth_env();
    let f = Fixture::new().await;
    let member = f.connect().await;
    stage_x_campaign(&f, "approved").await;
    let sql = sqlx::SqlitePool::connect(&f._scratch.url()).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_x_record BEFORE UPDATE ON campaign_channel_items
                 WHEN NEW.channel = 'x' AND NEW.status = 'posted'
                 BEGIN SELECT RAISE(ABORT, 'synthetic recording failure'); END",
    )
    .execute(&sql)
    .await
    .unwrap();
    let campaigns = f.business.campaign_store();
    let post = campaigns
        .resolve_x_post("warmup", "first-post", &f._scratch.0, false, false, None)
        .await
        .unwrap();
    let hash = x::approval_hash(&member, post.publication()).unwrap();
    let error = campaigns
        .publish_x(&f.x, &f.store, &f.actor, &member, post, &hash)
        .await
        .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("X confirmed post IDs 101 at https://x.com/i/status/101"));
    assert!(message.contains("Record the URL manually"));
    let XCampaignPublishError::Reconcile { receipt, .. } = error else {
        panic!("unexpected error: {message}");
    };
    assert_eq!(receipt.x_receipt.tweet_ids, ["101"]);
    assert_eq!(receipt.x_receipt.approval_hash, hash);
    assert_eq!(f.mock.posts.lock().unwrap().len(), 1);
}

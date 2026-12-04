//! Synthetic LinkedIn HTTP and encrypted credential lifecycle tests.
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use kirzner::{
    BusinessStore,
    credentials::{
        Actor, AuditFilter, Database, Error, Store,
        auth::Scope,
        crypto::{Keys, MasterKey, random},
        http,
    },
    linkedin::{self, Image, LinkedIn, Post},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use tower::ServiceExt;
use url::Url;

const REDIRECT_URI: &str = "https://kirzner.example/api/credentials/oauth/linkedin/callback";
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
        let redirect = std::env::var_os("KIRZNER_LINKEDIN_REDIRECT_URI");
        unsafe {
            std::env::set_var("KIRZNER_PUBLIC_BASE_URL", "https://kirzner.example");
            std::env::remove_var("KIRZNER_LINKEDIN_REDIRECT_URI");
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
                Some(value) => std::env::set_var("KIRZNER_LINKEDIN_REDIRECT_URI", value),
                None => std::env::remove_var("KIRZNER_LINKEDIN_REDIRECT_URI"),
            }
        }
    }
}

fn configure_oauth_env() -> OAuthEnv {
    OAuthEnv::configure()
}

const OLD_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const NEW_KEY: &str = "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f";
const CLIENT_ID: &str = "synthetic-client";
const CLIENT_SECRET: &str = "synthetic-app-secret";
const ACCESS: &str = "synthetic-access-token";
const REFRESH: &str = "synthetic-refresh-token";
const CODE: &str = "synthetic-code";
const PERSON_URN: &str = "urn:li:person:person-42";
const BIND_COOKIE: &str = "kirzner_oauth_bind";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";
const GIF: &[u8] = b"GIF89asynthetic";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let name = u128::from_le_bytes(random::<16>().unwrap());
        let dir = std::env::temp_dir().join(format!("kirzner-linkedin-{name}"));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn db_url(&self) -> String {
        format!("sqlite://{}", self.0.join("kirzner.sqlite3").display())
    }

    fn image(&self, name: &str, data: &[u8], alt: &str) -> Image {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        Image {
            path,
            alt: alt.into(),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn keys(current: &str, previous: Option<&str>) -> Keys {
    Keys::new(
        MasterKey::parse(current).unwrap(),
        previous.map(|key| MasterKey::parse(key).unwrap()),
    )
    .unwrap()
}

fn app_document() -> Vec<u8> {
    app_document_with_redirect(REDIRECT_URI)
}

fn app_document_with_redirect(redirect_uri: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "client_id": CLIENT_ID,
        "client_secret": CLIENT_SECRET,
        "redirect_uri": redirect_uri
    }))
    .unwrap()
}

#[tokio::test]
async fn oauth_start_fails_closed_when_stored_redirect_uri_differs_from_configuration() {
    let _oauth_env = configure_oauth_env();
    let scratch = Scratch::new();
    let (db, store) = fixture(&scratch.db_url()).await;
    let actor = Actor::owner("owner").unwrap();
    store
        .import_linkedin_app(
            &actor,
            &app_document_with_redirect(
                "https://old.example/api/credentials/oauth/linkedin/callback",
            ),
        )
        .await
        .unwrap();
    let owner = db.issue_token(Scope::Owner, "owner", &[]).await.unwrap();
    let (linkedin, _) = mock_server().await;
    let router = http::router_with_linkedin(db, store, Arc::new(linkedin.clone()), linkedin);

    let (status, body) = request(
        &router,
        Method::POST,
        "/api/credentials/oauth/linkedin/start",
        Some(&owner),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let message = String::from_utf8_lossy(&body);
    assert!(message.contains("linkedin_redirect_mismatch"));
    assert!(message.contains("KIRZNER_LINKEDIN_REDIRECT_URI"));
    assert!(message.contains("KIRZNER_PUBLIC_BASE_URL"));
}

async fn fixture(url: &str) -> (Database, Store) {
    let db = BusinessStore::connect(url)
        .await
        .unwrap()
        .credential_database();
    let store = db.open(keys(OLD_KEY, None)).await.unwrap();
    (db, store)
}

struct Mock {
    base: Url,
    calls: Mutex<Vec<String>>,
    posts: Mutex<Vec<Value>>,
    profile_name: Mutex<String>,
    profile_sub: Mutex<String>,
    fail_post: AtomicBool,
    unsafe_upload_url: AtomicBool,
}

async fn mock_server() -> (LinkedIn, Arc<Mock>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let mock = Arc::new(Mock {
        base: base.clone(),
        calls: Mutex::default(),
        posts: Mutex::default(),
        profile_name: Mutex::new("Alice Example".into()),
        profile_sub: Mutex::new("person-42".into()),
        fail_post: AtomicBool::default(),
        unsafe_upload_url: AtomicBool::default(),
    });
    let router = Router::new()
        .fallback(mock_endpoint)
        .with_state(mock.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (
        LinkedIn::loopback(base.clone(), base)
            .unwrap()
            .with_version("202511")
            .unwrap(),
        mock,
    )
}

async fn mock_endpoint(State(mock): State<Arc<Mock>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    let bytes = to_bytes(body, 6 * 1024 * 1024).await.unwrap();
    mock.calls
        .lock()
        .unwrap()
        .push(format!("{} {path}", parts.method));

    if path != "/oauth/v2/accessToken" {
        assert_eq!(
            parts.headers[header::AUTHORIZATION].to_str().unwrap(),
            format!("Bearer {ACCESS}")
        );
    }
    if path.starts_with("/rest/") {
        assert_eq!(parts.headers["Linkedin-Version"], "202511");
        assert_eq!(parts.headers["X-Restli-Protocol-Version"], "2.0.0");
    }

    match (parts.method, path) {
        (Method::POST, "/oauth/v2/accessToken") => {
            let form: std::collections::BTreeMap<_, _> =
                url::form_urlencoded::parse(&bytes).collect();
            assert_eq!(form.get("grant_type").unwrap(), "authorization_code");
            assert_eq!(form.get("code").unwrap(), CODE);
            assert_eq!(form.get("client_id").unwrap(), CLIENT_ID);
            assert_eq!(form.get("client_secret").unwrap(), CLIENT_SECRET);
            assert_eq!(form.get("redirect_uri").unwrap(), REDIRECT_URI);
            axum::Json(json!({
                "access_token": ACCESS, "refresh_token": REFRESH, "expires_in": 5_184_000
            }))
            .into_response()
        }
        (Method::GET, "/v2/userinfo") => axum::Json(json!({
            "sub": *mock.profile_sub.lock().unwrap(),
            "name": *mock.profile_name.lock().unwrap(),
            "email": "ignored@example.test"
        }))
        .into_response(),
        (Method::POST, "/rest/images") => {
            assert_eq!(parts.uri.query(), Some("action=initializeUpload"));
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                body["initializeUploadRequest"]["owner"],
                "urn:li:person:person-42"
            );
            let image_number = mock
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| *call == "POST /rest/images")
                .count();
            let upload = if mock.unsafe_upload_url.load(Ordering::Relaxed) {
                "https://example.test/secret-sink".into()
            } else {
                mock.base
                    .join(&format!("upload/{image_number}"))
                    .unwrap()
                    .to_string()
            };
            axum::Json(json!({
                "value": { "uploadUrl": upload, "image": format!("urn:li:image:image-{image_number}") }
            })).into_response()
        }
        (Method::PUT, "/upload/1" | "/upload/2" | "/upload/4") => {
            let (image, mime) = if path == "/upload/2" {
                (GIF, "image/gif")
            } else {
                (PNG, "image/png")
            };
            assert_eq!(bytes.as_ref(), image);
            assert_eq!(parts.headers[header::CONTENT_TYPE], mime);
            StatusCode::CREATED.into_response()
        }
        (Method::POST, "/rest/posts") => {
            mock.posts
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&bytes).unwrap());
            if mock.fail_post.load(Ordering::Relaxed) {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Bearer {ACCESS} and {CLIENT_SECRET}"),
                )
                    .into_response()
            } else if mock.posts.lock().unwrap().len() == 1 {
                (StatusCode::CREATED, [("x-restli-id", "urn:li:share:12345")]).into_response()
            } else {
                (
                    StatusCode::CREATED,
                    axum::Json(json!({"id": "urn:li:ugcPost:12346"})),
                )
                    .into_response()
            }
        }
        _ => panic!("unexpected mock request path {path}"),
    }
}

async fn request(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
) -> (StatusCode, Bytes) {
    let (status, body, _) = request_with_cookie(router, method, path, token, None).await;
    (status, body)
}

async fn request_with_cookie(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    cookie: Option<&str>,
) -> (StatusCode, Bytes, HeaderMap) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    if path.starts_with("/api/credentials/oauth/linkedin/callback") {
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    }
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    for secret in [ACCESS, REFRESH, CLIENT_SECRET, CODE] {
        assert!(!text.contains(secret));
    }
    (status, body, headers)
}

async fn start(router: &Router, owner: &str) -> (String, String) {
    let (status, bytes, headers) = request_with_cookie(
        router,
        Method::POST,
        "/api/credentials/oauth/linkedin/start",
        Some(owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        time::OffsetDateTime::parse(
            body["expires_at"].as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
            > time::OffsetDateTime::now_utc()
    );
    let url = Url::parse(body["authorize_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.path(), "/oauth/v2/authorization");
    let params: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
    assert_eq!(params.get("response_type").unwrap(), "code");
    assert_eq!(params.get("client_id").unwrap(), CLIENT_ID);
    assert_eq!(
        params.get("scope").unwrap(),
        "openid profile email w_member_social"
    );
    assert_eq!(params.get("redirect_uri").unwrap(), REDIRECT_URI);
    assert_eq!(params.len(), 5);
    let set_cookie = headers[header::SET_COOKIE].to_str().unwrap();
    let (cookie, attrs) = set_cookie.split_once("; ").unwrap();
    assert!(cookie.starts_with(&format!("{BIND_COOKIE}=")));
    assert_eq!(
        attrs,
        "HttpOnly; SameSite=Lax; Path=/api/credentials/oauth/linkedin/callback; Max-Age=600; Secure"
    );
    assert!(!String::from_utf8_lossy(&bytes).contains(cookie.split_once('=').unwrap().1));
    (params.get("state").unwrap().to_string(), cookie.to_string())
}

fn callback(state: &str) -> String {
    format!("/api/credentials/oauth/linkedin/callback?state={state}&code={CODE}")
}

async fn complete(router: &Router, state: &str, cookie: &str) -> (StatusCode, Bytes, HeaderMap) {
    request_with_cookie(router, Method::GET, &callback(state), None, Some(cookie)).await
}

fn assert_pair(audit: &kirzner::credentials::AuditPage, target: &str, result: &str) {
    let events = &audit.events;
    assert!(events.iter().any(|start| {
        start.action == "use_started"
            && start.target_action.as_deref() == Some(target)
            && events.iter().any(|event| {
                event.action == "use"
                    && event.operation_id.as_deref() == Some(start.id.as_str())
                    && event.outcome == result
            })
    }));
}

#[tokio::test]
async fn oauth_consumes_state_once_and_keeps_member_identity_and_secrets_in_the_store() {
    let _oauth_env = configure_oauth_env();
    let scratch = Scratch::new();
    let (db, store) = fixture(&scratch.db_url()).await;
    let actor = Actor::owner("owner").unwrap();
    let app = store
        .import_linkedin_app(&actor, &app_document())
        .await
        .unwrap();
    let owner = db.issue_token(Scope::Owner, "owner", &[]).await.unwrap();
    let agent = db.issue_token(Scope::Agent, "agent", &[]).await.unwrap();
    let (linkedin, mock) = mock_server().await;
    let router = http::router_with_linkedin(
        db.clone(),
        store.clone(),
        Arc::new(linkedin.clone()),
        linkedin,
    );

    assert_eq!(
        request(
            &router,
            Method::POST,
            "/api/credentials/oauth/linkedin/start",
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &router,
            Method::POST,
            "/api/credentials/oauth/linkedin/start",
            Some(&agent)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for path in [
        "/api/credentials/oauth/linkedin/callback",
        &callback("unknown"),
    ] {
        assert_eq!(
            request(&router, Method::GET, path, None).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (pending, cookie) = start(&router, &owner).await;
    // Rotating the app invalidates pending grants before the provider is called.
    let rotated = store
        .import_linkedin_app(&actor, &app_document())
        .await
        .unwrap();
    assert_eq!(app.id, rotated.id);
    assert_eq!(rotated.current_version, Some(2));
    assert_eq!(
        complete(&router, &pending, &cookie).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(mock.calls.lock().unwrap().is_empty());

    *mock.profile_name.lock().unwrap() = CLIENT_SECRET.into();
    let (token, cookie) = start(&router, &owner).await;
    let path = callback(&token);
    let (status, _, headers) = request_with_cookie(&router, Method::GET, &path, None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert_eq!(
        complete(&router, &token, "kirzner_oauth_bind=unrelated")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert!(mock.calls.lock().unwrap().is_empty());
    let (first, second) = tokio::join!(
        complete(&router, &token, &cookie),
        complete(&router, &token, &cookie),
    );
    assert!([first.0, second.0].contains(&StatusCode::OK));
    assert!([first.0, second.0].contains(&StatusCode::BAD_REQUEST));
    let successful = if first.0 == StatusCode::OK {
        first
    } else {
        second
    };
    assert_eq!(
        successful.2[header::SET_COOKIE],
        "kirzner_oauth_bind=; HttpOnly; SameSite=Lax; Path=/api/credentials/oauth/linkedin/callback; Max-Age=0; Secure"
    );
    assert_eq!(
        mock.calls.lock().unwrap().as_slice(),
        ["POST /oauth/v2/accessToken", "GET /v2/userinfo"]
    );

    let rows = store.list().await.unwrap();
    let member = rows.iter().find(|row| row.id != app.id).unwrap();
    assert_eq!(member.account_label, PERSON_URN);
    assert_eq!(member.provider, "linkedin");
    assert_eq!(member.kind, "oauth_token");
    assert_eq!(member.current_version, Some(1));
    assert_eq!(member.status, "valid");
    assert!(member.expires_at.is_some());

    *mock.profile_name.lock().unwrap() = format!("{ACCESS} {CLIENT_SECRET}");
    let (status, bytes) = request(
        &router,
        Method::POST,
        &format!("/api/credentials/{}/verify", member.id),
        Some(&owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["account_label"],
        PERSON_URN
    );

    *mock.profile_sub.lock().unwrap() = "different-person".into();
    let (status, bytes) = request(
        &router,
        Method::POST,
        &format!("/api/credentials/{}/verify", member.id),
        Some(&owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let failed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["account_label"], PERSON_URN);
    *mock.profile_sub.lock().unwrap() = "person-42".into();

    *mock.profile_name.lock().unwrap() = "Updated Name".into();
    let (token, cookie) = start(&router, &owner).await;
    assert_eq!(complete(&router, &token, &cookie).await.0, StatusCode::OK);
    let checked = store.get(&member.id).await.unwrap();
    assert_eq!(checked.account_label, PERSON_URN);
    assert_eq!(checked.current_version, Some(2));
    assert_eq!(store.list().await.unwrap().len(), 2);

    let rotating = db.open(keys(NEW_KEY, Some(OLD_KEY))).await.unwrap();
    rotating.rotate_kek(&actor).await.unwrap();
    let opened = db.open(keys(NEW_KEY, None)).await.unwrap();
    let (verified_linkedin, _) = mock_server().await;
    let verified = opened
        .verify(&actor, &member.id, &verified_linkedin)
        .await
        .unwrap();
    assert_eq!(verified.status, "valid");

    let pool = sqlx::SqlitePool::connect(&scratch.db_url()).await.unwrap();
    let ciphertexts: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT ciphertext FROM credential_versions")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(ciphertexts.len(), 4);
    for ciphertext in ciphertexts {
        for secret in [
            CLIENT_ID,
            CLIENT_SECRET,
            ACCESS,
            REFRESH,
            "urn:li:person:person-42",
        ] {
            assert!(
                !ciphertext
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes())
            );
        }
    }
    let audit = opened
        .audit(AuditFilter {
            credential_id: Some(member.id.clone()),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert_pair(&audit, "linkedin.verify", "ok");
    assert_pair(&audit, "linkedin.verify", "error");
    let audit = opened
        .audit(AuditFilter {
            credential_id: Some(app.id),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert_pair(&audit, "linkedin.oauth", "ok");
}

#[tokio::test]
async fn upgrade_preserves_credential_references_and_accepts_a_128_character_subject() {
    let _oauth_env = configure_oauth_env();
    const LEGACY_ID: &str = "a0000000-b000-4c00-8d00-e00000000000";
    let scratch = Scratch::new();
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(scratch.0.join("kirzner.sqlite3"))
        .create_if_missing(true);
    let legacy = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate!("./migrations/sqlite")
        .run_to(2, &legacy)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO credentials
        (id, provider, account_label, kind, status, created_at, updated_at, revoked_at)
        VALUES (?, 'github', 'existing', 'api_token', 'revoked',
        '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
    )
    .bind(LEGACY_ID)
    .execute(&legacy)
    .await
    .unwrap();
    sqlx::query("INSERT INTO credential_account_bindings VALUES ('github', 'existing', ?)")
        .bind(LEGACY_ID)
        .execute(&legacy)
        .await
        .unwrap();
    legacy.close().await;

    let (db, store) = fixture(&scratch.db_url()).await;
    assert_eq!(
        store.get(LEGACY_ID).await.unwrap().account_label,
        "existing"
    );
    let actor = Actor::owner("owner").unwrap();
    store
        .import_linkedin_app(&actor, &app_document())
        .await
        .unwrap();
    let owner = db.issue_token(Scope::Owner, "owner", &[]).await.unwrap();
    let (linkedin, mock) = mock_server().await;
    let router =
        http::router_with_linkedin(db, store.clone(), Arc::new(linkedin.clone()), linkedin);
    let sub = "A_8-".repeat(32);
    *mock.profile_sub.lock().unwrap() = sub.clone();
    let (token, cookie) = start(&router, &owner).await;
    assert_eq!(complete(&router, &token, &cookie).await.0, StatusCode::OK);
    assert!(
        store
            .list()
            .await
            .unwrap()
            .iter()
            .any(|row| row.account_label == format!("urn:li:person:{sub}"))
    );
}

#[tokio::test]
async fn publishing_uses_approved_bytes_and_returns_only_validated_receipts() {
    let _oauth_env = configure_oauth_env();
    let scratch = Scratch::new();
    let (db, store) = fixture("sqlite::memory:").await;
    let actor = Actor::owner("owner").unwrap();
    let app = store
        .import_linkedin_app(&actor, &app_document())
        .await
        .unwrap();
    let owner = db.issue_token(Scope::Owner, "owner", &[]).await.unwrap();
    let (linkedin, mock) = mock_server().await;
    let router = http::router_with_linkedin(
        db,
        store.clone(),
        Arc::new(linkedin.clone()),
        linkedin.clone(),
    );
    let (token, cookie) = start(&router, &owner).await;
    assert_eq!(complete(&router, &token, &cookie).await.0, StatusCode::OK);
    let member = store
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id != app.id)
        .unwrap();

    let mut post = Post {
        text: "Synthetic LinkedIn post".into(),
        images: vec![
            scratch.image("first.bin", PNG, "First description"),
            scratch.image("second.bin", GIF, "Second description"),
        ],
    };
    let approval = linkedin::approval_hash(&member.id, &post).unwrap();
    assert_eq!(
        approval,
        linkedin::approval_hash(&member.id, &post).unwrap()
    );
    post.images.swap(0, 1);
    assert_ne!(
        approval,
        linkedin::approval_hash(&member.id, &post).unwrap()
    );
    post.images.swap(0, 1);
    assert_ne!(approval, linkedin::approval_hash(&app.id, &post).unwrap());
    let alt = std::mem::replace(&mut post.images[0].alt, "é".repeat(4087));
    assert_eq!(
        linkedin
            .publish(&store, &actor, &member.id, &post, &approval)
            .await
            .unwrap_err(),
        Error::Invalid
    );
    assert_eq!(mock.calls.lock().unwrap().len(), 2);
    post.images[0].alt = alt;
    fs::write(&post.images[0].path, b"\x89PNG\r\n\x1a\nchanged").unwrap();
    assert_eq!(
        linkedin
            .publish(&store, &actor, &member.id, &post, &approval)
            .await
            .unwrap_err(),
        Error::ApprovalMismatch
    );
    assert_eq!(mock.calls.lock().unwrap().len(), 2);
    fs::write(&post.images[0].path, PNG).unwrap();

    let receipt = linkedin
        .publish(&store, &actor, &member.id, &post, &approval)
        .await
        .unwrap();
    assert_eq!(receipt.post_urn, "urn:li:share:12345");
    assert_eq!(receipt.approval_hash, approval);
    assert_eq!(
        mock.calls.lock().unwrap().as_slice(),
        [
            "POST /oauth/v2/accessToken",
            "GET /v2/userinfo",
            "POST /rest/images",
            "PUT /upload/1",
            "POST /rest/images",
            "PUT /upload/2",
            "POST /rest/posts"
        ]
    );
    let body = mock.posts.lock().unwrap()[0].clone();
    assert_eq!(body["author"], "urn:li:person:person-42");
    assert_eq!(body["commentary"], post.text);
    assert_eq!(body["visibility"], "PUBLIC");
    assert_eq!(body["lifecycleState"], "PUBLISHED");
    assert_eq!(
        body["content"]["multiImage"]["images"],
        json!([
            { "id": "urn:li:image:image-1", "altText": "First description" },
            { "id": "urn:li:image:image-2", "altText": "Second description" }
        ])
    );
    mock.unsafe_upload_url.store(true, Ordering::Relaxed);
    assert_eq!(
        linkedin
            .publish(&store, &actor, &member.id, &post, &approval)
            .await
            .unwrap_err(),
        Error::ProviderUnavailable
    );
    assert_eq!(mock.posts.lock().unwrap().len(), 1);

    mock.unsafe_upload_url.store(false, Ordering::Relaxed);
    post.images.pop();
    let single = linkedin::approval_hash(&member.id, &post).unwrap();
    linkedin
        .publish(&store, &actor, &member.id, &post, &single)
        .await
        .unwrap();
    assert_eq!(
        mock.posts.lock().unwrap()[1]["content"]["media"],
        json!({ "id": "urn:li:image:image-4", "altText": "First description" })
    );

    post.images.clear();
    let approval = linkedin::approval_hash(&member.id, &post).unwrap();
    let receipt = linkedin
        .publish(&store, &actor, &member.id, &post, &approval)
        .await
        .unwrap();
    assert_eq!(receipt.post_urn, "urn:li:ugcPost:12346");
    assert!(mock.posts.lock().unwrap()[2].get("content").is_none());
    mock.fail_post.store(true, Ordering::Relaxed);
    let error = linkedin
        .publish(&store, &actor, &member.id, &post, &approval)
        .await
        .unwrap_err();
    assert_eq!(error, Error::PublishUnknown);
    assert!(!error.to_string().contains(ACCESS));
    assert!(!error.to_string().contains(CLIENT_SECRET));
    assert_eq!(mock.posts.lock().unwrap().len(), 4);

    let audit = store
        .audit(AuditFilter {
            credential_id: Some(member.id),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert!(
        audit
            .events
            .iter()
            .any(|event| event.detail_code.as_deref() == Some("publish_unknown"))
    );
    let started = audit
        .events
        .iter()
        .filter(|event| event.action == "use_started")
        .count();
    let finished = audit
        .events
        .iter()
        .filter(|event| event.action == "use" && event.operation_id.is_some())
        .count();
    assert_eq!(started, 5);
    assert_eq!(started, finished);
}

#[test]
fn validates_images_text_and_approved_alt_text() {
    const ID: &str = "a0000000-b000-4c00-8d00-e00000000000";
    let scratch = Scratch::new();
    let mut post = Post {
        text: "é".repeat(3000),
        images: vec![scratch.image("photo.jpg", b"\xff\xd8\xffsynthetic", "first")],
    };
    let approval = linkedin::approval_hash(ID, &post).unwrap();
    post.images[0].alt = "second".into();
    assert_ne!(linkedin::approval_hash(ID, &post).unwrap(), approval);
    post.text.push('x');
    assert_eq!(linkedin::approval_hash(ID, &post), Err(Error::Invalid));
    post.text = "valid".into();
    fs::write(&post.images[0].path, b"not jpeg").unwrap();
    assert_eq!(linkedin::approval_hash(ID, &post), Err(Error::Invalid));
    fs::write(&post.images[0].path, PNG).unwrap();
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&post.images[0].path)
        .unwrap();
    file.set_len(5 * 1024 * 1024).unwrap();
    assert!(linkedin::approval_hash(ID, &post).is_ok());
    file.set_len(5 * 1024 * 1024 + 1).unwrap();
    assert_eq!(linkedin::approval_hash(ID, &post), Err(Error::Invalid));
    file.set_len(PNG.len() as u64).unwrap();
    post.images[0].alt = "é".repeat(4086);
    assert!(linkedin::approval_hash(ID, &post).is_ok());
    post.images[0].alt.push('x');
    assert_eq!(linkedin::approval_hash(ID, &post), Err(Error::Invalid));
    post.images[0].alt = " ".into();
    assert_eq!(linkedin::approval_hash(ID, &post), Err(Error::Invalid));
}

#[test]
fn cli_imports_from_stdin_without_echoing_app_credentials() {
    let scratch = Scratch::new();
    let mut process = Command::new(env!("CARGO_BIN_EXE_kirzner"))
        .args(["credentials", "import-linkedin-app"])
        .env("KIRZNER_DATA_DIR", &scratch.0)
        .env("KIRZNER_MASTER_KEY", OLD_KEY)
        .env_remove("KIRZNER_MASTER_KEY_PREVIOUS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(&app_document())
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["account_label"], "LinkedIn OAuth app");
    for output in [&output.stdout, &output.stderr] {
        let output = String::from_utf8_lossy(output);
        assert!(!output.contains(CLIENT_ID));
        assert!(!output.contains(CLIENT_SECRET));
    }
}

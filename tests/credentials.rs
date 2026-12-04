use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http_body_util::BodyExt;
use kirzner::{
    AppState, BusinessStore,
    credentials::{
        Action, Actor, AuditFilter, Error, Payload, Provider, Store, TargetAction,
        auth::{Capability, Scope},
        crypto::{self, Keys, MasterKey},
        http::{self, OwnerSession},
        providers::{Verification, VerifiedIdentity, Verifier},
    },
};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{future::Future, path::PathBuf, pin::Pin, process::Command, sync::Arc};
use tower::ServiceExt;

const OLD: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const NEW: &str = "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f";
const LOGIN_SECRET: &str = "synthetic-bluesky-secret-with-whitespace ";
const TOKEN: &str = "synthetic-github-secret";

fn keys(current: &str, previous: Option<&str>) -> Keys {
    Keys::new(
        MasterKey::parse(current).unwrap(),
        previous.map(|key| MasterKey::parse(key).unwrap()),
    )
    .unwrap()
}

fn bluesky() -> Payload {
    Payload::Bluesky {
        identifier: "example.bsky.social".into(),
        password: LOGIN_SECRET.into(),
    }
}

struct SyntheticVerifier;

impl Verifier for SyntheticVerifier {
    fn verify<'a>(
        &'a self,
        payload: &'a Payload,
    ) -> Pin<Box<dyn Future<Output = Result<Verification, Error>> + Send + 'a>> {
        Box::pin(async move {
            let identity = match payload {
                Payload::Bluesky { password, .. } if password == "revoked-env-password" => {
                    return Err(Error::ProviderAuthentication);
                }
                Payload::Bluesky { identifier, .. } => VerifiedIdentity::Bluesky {
                    handle: identifier.clone(),
                },
                Payload::GitHub { token } if token == "verification-fails" => {
                    return Err(Error::ProviderAuthentication);
                }
                Payload::GitHub { token } => VerifiedIdentity::GitHub {
                    login: if token == "renamed-account-token" {
                        "renamed-octocat"
                    } else {
                        "octocat"
                    }
                    .into(),
                },
                Payload::Vercel { project_id, .. } => VerifiedIdentity::Vercel {
                    project_name: "kirzner-staging".into(),
                    project_id: project_id.clone(),
                },
                Payload::WechatApp { app_secret, .. }
                    if app_secret == "synthetic-invalid-secret" =>
                {
                    return Err(Error::WechatInvalidAppSecret);
                }
                Payload::WechatApp { .. } => VerifiedIdentity::WechatApp,
                Payload::LinkedInApp { .. }
                | Payload::LinkedInMember { .. }
                | Payload::XApp { .. }
                | Payload::XMember { .. }
                | Payload::BrowserSession { .. } => {
                    return Err(Error::Target);
                }
            };
            Ok(Verification {
                identity,
                expires_at: None,
            })
        })
    }
}

async fn fixture() -> (BusinessStore, Store) {
    let db = BusinessStore::connect("sqlite::memory:").await.unwrap();
    let store = db
        .credential_database()
        .open(keys(OLD, None))
        .await
        .unwrap();
    (db, store)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let suffix = URL_SAFE_NO_PAD.encode(crypto::random::<16>().unwrap());
        let dir = std::env::temp_dir().join(format!("kirzner-credential-{suffix}"));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn url(&self) -> String {
        format!("sqlite://{}", self.0.join("kirzner.sqlite3").display())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn credential_lifecycle_audits_admission_and_revoke() {
    let (_db, store) = fixture().await;
    let actor = Actor::owner("owner-1").unwrap();
    let payload = bluesky();
    let checked = SyntheticVerifier.verify(&payload).await.unwrap();
    let row = store.create(&actor, &payload, &checked).await.unwrap();
    assert_eq!(row.current_version, Some(1));
    assert_eq!(
        store
            .use_bluesky(&actor, &row.id, "wrong.bsky.social", async |_| Ok(()))
            .await,
        Err(Error::Target)
    );
    store
        .use_bluesky(&actor, &row.id, "example.bsky.social", async |_| Ok(()))
        .await
        .unwrap();
    assert!(store.get(&row.id).await.unwrap().last_used_at.is_some());
    let audit = store
        .audit(AuditFilter {
            credential_id: Some(row.id.clone()),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    let started = audit
        .events
        .iter()
        .find(|event| event.action == "use_started")
        .unwrap();
    assert!(audit.events.iter().any(|event| event.action == "use"
        && event.outcome == "ok"
        && event.operation_id.as_deref() == Some(started.id.as_str())));
    assert!(audit.events.iter().any(|event| event.action == "use"
        && event.outcome == "denied"
        && event.detail_code.as_deref() == Some("target_mismatch")));
    let first = store
        .audit(AuditFilter {
            limit: Some(2),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    let second = store
        .audit(AuditFilter {
            cursor: first.next_cursor,
            limit: Some(2),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(first.events.len() + second.events.len(), 4);
    assert!(
        first
            .events
            .iter()
            .all(|a| second.events.iter().all(|b| a.id != b.id))
    );
    assert_eq!(
        store
            .replace(&actor, &row.id, 1, &payload, &checked)
            .await
            .unwrap()
            .current_version,
        Some(2)
    );
    assert_eq!(
        store
            .replace(&actor, &row.id, 1, &payload, &checked)
            .await
            .unwrap_err(),
        Error::Conflict
    );
    let revoked = store.revoke(&actor, &row.id).await.unwrap();
    assert_eq!(revoked.current_version, None);
    assert_eq!(revoked.status, "revoked");
    assert_eq!(
        store.revoke(&actor, &row.id).await.unwrap().revoked_at,
        revoked.revoked_at
    );
    assert_eq!(
        store
            .use_bluesky(&actor, &row.id, "example.bsky.social", async |_| Ok(()))
            .await,
        Err(Error::Unavailable)
    );
    assert_eq!(
        store
            .replace(&actor, &row.id, 2, &payload, &checked)
            .await
            .unwrap_err(),
        Error::Conflict
    );
    let revokes = store
        .audit(AuditFilter {
            action: Some(Action::Revoke),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(revokes.events.len(), 1);
}

#[tokio::test]
async fn kek_rotation_preserves_payload_and_failed_attempts_charge_budget() {
    let scratch = Scratch::new();
    let db = BusinessStore::connect(&scratch.url()).await.unwrap();
    let raw = SqlitePool::connect(&scratch.url()).await.unwrap();
    let database = db.credential_database();
    let stale = database.open(keys(OLD, None)).await.unwrap();
    let actor = Actor::system();
    let payload = bluesky();
    let checked = SyntheticVerifier.verify(&payload).await.unwrap();
    let credential = stale.create(&actor, &payload, &checked).await.unwrap();
    let envelope: (String, Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT payload_kek_id, payload_nonce, ciphertext, wrapped_dek FROM credential_versions WHERE credential_id = ?")
        .bind(&credential.id).fetch_one(&raw).await.unwrap();
    let rotating = database.open(keys(NEW, Some(OLD))).await.unwrap();
    // The injected database failure happens after sealing, before the commit.
    sqlx::query(
        "CREATE TRIGGER stop_rotation BEFORE UPDATE OF kek_id ON credential_versions
        BEGIN SELECT RAISE(ABORT, 'synthetic rotation failure'); END",
    )
    .execute(&raw)
    .await
    .unwrap();
    assert_eq!(rotating.rotate_kek(&actor).await, Err(Error::Database));
    let used: i64 =
        sqlx::query_scalar("SELECT reserved_wraps FROM credential_kek_usage WHERE kek_id = ?")
            .bind(MasterKey::parse(NEW).unwrap().id())
            .fetch_one(&raw)
            .await
            .unwrap();
    assert_eq!(used, 1);
    stale
        .verify(&actor, &credential.id, &SyntheticVerifier)
        .await
        .unwrap();
    sqlx::query("DROP TRIGGER stop_rotation")
        .execute(&raw)
        .await
        .unwrap();
    rotating.rotate_kek(&actor).await.unwrap();
    let new_envelope: (String, Vec<u8>, Vec<u8>, Vec<u8>, String) = sqlx::query_as(
        "SELECT payload_kek_id, payload_nonce, ciphertext, wrapped_dek, kek_id FROM credential_versions WHERE credential_id = ?")
        .bind(&credential.id).fetch_one(&raw).await.unwrap();
    assert_eq!(
        (&envelope.0, &envelope.1, &envelope.2),
        (&new_envelope.0, &new_envelope.1, &new_envelope.2)
    );
    assert_ne!(envelope.3, new_envelope.3);
    assert_eq!(new_envelope.4, MasterKey::parse(NEW).unwrap().id());
    assert_eq!(
        stale.create(&actor, &payload, &checked).await.unwrap_err(),
        Error::Key
    );
    let fresh = database.open(keys(NEW, None)).await.unwrap();
    assert_eq!(
        stale
            .use_bluesky(
                &actor,
                &credential.id,
                "example.bsky.social",
                async |_| -> Result<(), Error> {
                    panic!("a stale writer must not start using the credential");
                }
            )
            .await,
        Err(Error::Key)
    );
    let audit = fresh
        .audit(AuditFilter {
            action: Some(Action::Use),
            ..AuditFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(audit.events.len(), 1);
    let event = &audit.events[0];
    assert_eq!(event.credential_id.as_deref(), Some(credential.id.as_str()));
    assert!(event.operation_id.is_none());
    assert_eq!(event.outcome, "error");
    assert_eq!(event.detail_code.as_deref(), Some("kek_unavailable"));
    fresh
        .verify(&actor, &credential.id, &SyntheticVerifier)
        .await
        .unwrap();
    let old_wraps: i64 =
        sqlx::query_scalar("SELECT count(*) FROM credential_versions WHERE kek_id = ?")
            .bind(&envelope.0)
            .fetch_one(&raw)
            .await
            .unwrap();
    assert_eq!(old_wraps, 0);
}

#[tokio::test]
async fn imported_bindings_are_idempotent_and_audit_is_append_only() {
    let scratch = Scratch::new();
    let db = BusinessStore::connect(&scratch.url()).await.unwrap();
    let store = db
        .credential_database()
        .open(keys(OLD, None))
        .await
        .unwrap();
    let raw = SqlitePool::connect(&scratch.url()).await.unwrap();
    let invalid = store
        .import_environment(
            Some("example.bsky.social"),
            None,
            Some(TOKEN),
            &SyntheticVerifier,
        )
        .await;
    assert!(matches!(invalid, Err(Error::PartialBluesky)));
    let failed = store
        .import_environment(
            Some("example.bsky.social"),
            Some(LOGIN_SECRET),
            Some("verification-fails"),
            &SyntheticVerifier,
        )
        .await;
    assert!(matches!(&failed, Err(Error::ProviderAuthentication)));
    assert!(
        failed
            .as_ref()
            .is_err_and(|error| !error.to_string().contains(TOKEN))
    );
    assert!(store.list().await.unwrap().is_empty());
    let import = |token| {
        store.import_environment(
            Some("@EXAMPLE.BSKY.SOCIAL"),
            Some(LOGIN_SECRET),
            Some(token),
            &SyntheticVerifier,
        )
    };
    let first = import(TOKEN).await.unwrap();
    let second = import("new-synthetic-token").await.unwrap();
    assert_eq!(first.len(), 2);
    for (original, repeated) in first.iter().zip(&second) {
        assert!(original.imported);
        assert!(!repeated.imported);
        assert_eq!(original.id, repeated.id);
    }
    let skipped = store
        .import_environment(
            Some("@EXAMPLE.BSKY.SOCIAL"),
            Some("revoked-env-password"),
            None,
            &SyntheticVerifier,
        )
        .await
        .unwrap();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].id, first[0].id);
    assert!(!skipped[0].imported);

    // Both imported values are persisted as ciphertext, and only the live
    // credential store can recover their payloads with the master key.
    let versions: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT credential_id, ciphertext FROM credential_versions ORDER BY credential_id",
    )
    .fetch_all(&raw)
    .await
    .unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().all(|(_, ciphertext)| {
        !ciphertext
            .windows(LOGIN_SECRET.len())
            .any(|window| window == LOGIN_SECRET.as_bytes())
            && !ciphertext
                .windows(TOKEN.len())
                .any(|window| window == TOKEN.as_bytes())
    }));
    store
        .use_bluesky(
            &Actor::system(),
            &first[0].id,
            "example.bsky.social",
            async |_| Ok(()),
        )
        .await
        .unwrap();

    let audit = store.audit(AuditFilter::default()).await.unwrap();
    assert_eq!(audit.events.len(), 4);
    assert!(
        audit
            .events
            .iter()
            .all(|event| { event.outcome == "ok" && event.actor_id == "kirzner-cli" })
    );
    assert_eq!(
        audit
            .events
            .iter()
            .filter(|event| event.action == "create")
            .count(),
        2
    );
    let audit_json = serde_json::to_string(&audit.events).unwrap();
    assert!(!audit_json.contains(LOGIN_SECRET) && !audit_json.contains(TOKEN));
    let output = serde_json::to_string(&first).unwrap();
    assert!(output.contains("BLUESKY_APP_PASSWORD") && output.contains("GITHUB_TOKEN"));
    assert!(!output.contains(LOGIN_SECRET) && !output.contains(TOKEN));
    for sql in [
        "UPDATE credential_audit_log SET outcome = 'error'",
        "DELETE FROM credential_audit_log",
    ] {
        let error = sqlx::query(sql).execute(&raw).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("credential_audit_log is append-only")
        );
    }
    let output = Command::new(env!("CARGO_BIN_EXE_kirzner"))
        .args(["credentials", "import-env"])
        .env("KIRZNER_DATA_DIR", &scratch.0)
        .env("KIRZNER_MASTER_KEY", OLD)
        .env_remove("KIRZNER_MASTER_KEY_PREVIOUS")
        .env_remove("BLUESKY_HANDLE")
        .env("BLUESKY_APP_PASSWORD", LOGIN_SECRET)
        .env("GITHUB_TOKEN", TOKEN)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostic.contains("PartialBluesky"));
    assert!(
        output.stdout.is_empty()
            && !diagnostic.contains(LOGIN_SECRET)
            && !diagnostic.contains(TOKEN)
    );
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1:4317");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let reply = app
        .clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    let status = reply.status();
    let text = String::from_utf8(
        reply
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    for hidden in [
        TOKEN,
        LOGIN_SECRET,
        OLD,
        NEW,
        "wrapped_dek",
        "payload_nonce",
        "ciphertext",
        "token_sha256",
        "synthetic-invalid-secret",
        "renamed-account-token",
    ] {
        assert!(!text.contains(hidden));
    }
    (status, text)
}

#[tokio::test]
async fn credential_routes_enforce_scope_and_sanitize_all_responses() {
    let (db, store) = fixture().await;
    let database = db.credential_database();
    let owner = database
        .issue_token(Scope::Owner, "owner", &[])
        .await
        .unwrap();
    let agent = database
        .issue_token(Scope::Agent, "agent", &[Capability::PublishDraft])
        .await
        .unwrap();
    let monitor = database
        .issue_token(Scope::Monitoring, "monitor", &[])
        .await
        .unwrap();
    let app = http::router(database.clone(), store, Arc::new(SyntheticVerifier));
    let base = "/api/credentials";
    let routes = [
        ("GET", base),
        ("POST", base),
        ("GET", "/api/credentials/audit"),
        ("POST", "/api/credentials/example/rotate"),
        ("POST", "/api/credentials/example/revoke"),
        ("POST", "/api/credentials/example/verify"),
        ("POST", "/api/credentials/capture/start"),
        ("GET", "/api/credentials/capture/callback"),
        ("POST", "/api/credentials/capture/complete"),
    ];
    for (method, uri) in routes {
        assert_eq!(
            call(&app, method, uri, None, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        for token in [&agent, &monitor] {
            assert_eq!(
                call(&app, method, uri, Some(token.as_str()), None).await.0,
                StatusCode::FORBIDDEN
            );
        }
    }
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {}", agent.as_str()).parse().unwrap(),
    );
    let principal = database.authenticate(&headers).await.unwrap().unwrap();
    assert!(principal.agent_actor(TargetAction::PublishDraft).is_some());
    assert!(
        principal
            .agent_actor(TargetAction::MonitoringFetch)
            .is_none()
    );
    assert!(!principal.permits_monitoring_summary());
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {}", monitor.as_str()).parse().unwrap(),
    );
    assert!(
        database
            .authenticate(&headers)
            .await
            .unwrap()
            .unwrap()
            .permits_monitoring_summary()
    );
    let owner = Some(owner.as_str());
    assert_eq!(call(&app, "GET", base, owner, None).await.0, StatusCode::OK);
    let (status, response) = call(
        &app,
        "POST",
        base,
        owner,
        Some(json!({
            "provider": "github", "kind": "api_token", "payload": { "token": TOKEN }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let row: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(row["account_label"], "octocat");
    let id = row["id"].as_str().unwrap();
    let rotate = format!("{base}/{id}/rotate");
    assert_eq!(
        call(
            &app, "POST", &rotate, owner, Some(json!({
                "expected_version": 1, "account_label": "Caller label", "payload": { "token": TOKEN }
            })),
        ).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, _) = call(
        &app,
        "POST",
        &rotate,
        owner,
        Some(json!({ "expected_version": 1, "payload": { "token": "verification-fails" }})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let replacement =
        json!({ "expected_version": 1, "payload": { "token": "renamed-account-token" } });
    let (status, response) = call(&app, "POST", &rotate, owner, Some(replacement.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&response).unwrap()["account_label"],
        "renamed-octocat"
    );
    assert_eq!(
        call(&app, "POST", &rotate, owner, Some(replacement))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&app, "POST", &format!("{base}/{id}/verify"), owner, None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "POST", &format!("{base}/{id}/revoke"), owner, None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "POST",
            base,
            owner,
            Some(json!({
                "provider": "github", "kind": "api_token",
                "payload": {"token":TOKEN,"unexpected":"synthetic-invalid-secret"}
            }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(&app, "POST", "/api/credentials/capture/start", owner, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    // Production wiring still authorizes the credential boundary before loading any key.
    let production = kirzner::router(AppState::new(db, PathBuf::new()), PathBuf::new());
    assert_eq!(
        call(&production, "GET", base, None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn wechat_api_credentials_create_rotate_and_verify_separately_from_browser_sessions() {
    let (db, store) = fixture().await;
    let database = db.credential_database();
    let token = database
        .issue_token(Scope::Owner, "owner", &[])
        .await
        .unwrap();
    let auth = Some(token.as_str());
    let app = http::router(database, store.clone(), Arc::new(SyntheticVerifier));
    let base = "/api/credentials";
    let actor = Actor::owner("owner").unwrap();
    let browser = store
        .import_browser_session(
            &actor,
            Provider::WechatOa,
            "wx_first",
            br#"{"cookies":[{"name":"synthetic","value":"synthetic-cookie","domain":".mp.weixin.qq.com","path":"/","expires":-1,"httpOnly":true,"secure":true,"sameSite":"Lax"}],"origins":[]}"#,
        )
        .await
        .unwrap();

    let first_secret = "synthetic-first-wechat-secret";
    let (status, response) = call(
        &app,
        "POST",
        base,
        auth,
        Some(json!({
            "provider": "wechat_oa",
            "kind": "api_token",
            "payload": {"app_id": "  wx_first  ", "app_secret": first_secret},
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(!response.contains(first_secret));
    let row: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(row["kind"], "api_token");
    assert_eq!(row["account_label"], "WeChat OA (wx_first)");
    let id = row["id"].as_str().unwrap();
    assert_ne!(id, browser.id);
    let rotate = format!("{base}/{id}/rotate");
    let verify = format!("{base}/{id}/verify");
    let replacement = "synthetic-replacement-wechat-secret";
    let replace = |secret| {
        json!({
            "expected_version": 1, "payload": {"app_id": "wx_second", "app_secret": secret}
        })
    };
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{base}/{}/rotate", browser.id),
            auth,
            Some(replace(replacement))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, response) = call(
        &app,
        "POST",
        &rotate,
        auth,
        Some(replace("synthetic-invalid-secret")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        serde_json::from_str::<Value>(&response).unwrap()["code"],
        "wechat_invalid_app_secret"
    );
    assert_eq!(store.get(id).await.unwrap().current_version, Some(1));
    let (status, response) = call(&app, "POST", &rotate, auth, Some(replace(replacement))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!response.contains(replacement));
    let (status, response) = call(&app, "POST", &verify, auth, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!response.contains(replacement));
    let checked: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(checked["account_label"], "WeChat OA (wx_second)");
    assert_eq!(checked["current_version"], 2);
    assert_eq!(checked["status"], "valid");
    assert_eq!(
        store.get(&browser.id).await.unwrap().current_version,
        Some(1)
    );
}

#[tokio::test]
async fn manual_only_providers_cannot_start_capture_and_post_requires_csrf() {
    let (db, store) = fixture().await;
    let app = http::router(db.credential_database(), store, Arc::new(SyntheticVerifier)).layer(
        axum::Extension(
            OwnerSession::new("owner", "session-one".into(), "csrf-one".into()).unwrap(),
        ),
    );
    for (csrf, origin, expected) in [
        ("bad", "http://127.0.0.1:4317", StatusCode::FORBIDDEN),
        ("csrf-one", "https://example.com", StatusCode::FORBIDDEN),
        (
            "csrf-one",
            "http://127.0.0.1:4317",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let request = Request::post("/api/credentials/capture/start")
            .header(header::HOST, "127.0.0.1:4317")
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", csrf)
            .body(Body::from(r#"{"provider":"github","intent":"create"}"#))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
        if expected == StatusCode::UNPROCESSABLE_ENTITY {
            let body = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap()["code"],
                "unsupported_provider"
            );
        }
    }
}

#[tokio::test]
async fn credential_create_accepts_only_server_derived_display_labels() {
    let (db, store) = fixture().await;
    let database = db.credential_database();
    let token = database
        .issue_token(Scope::Owner, "owner", &[])
        .await
        .unwrap();
    let app = http::router(database, store.clone(), Arc::new(SyntheticVerifier));
    for label in [
        "Ordinary caller label",
        token.as_str(),
        "BeArEr synthetic",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "GHP_synthetic",
        "operator@example.test",
        TOKEN,
    ] {
        let (status, body) = call(
            &app,
            "POST",
            "/api/credentials",
            Some(token.as_str()),
            Some(json!({
                "provider": "github", "kind": "api_token", "account_label": label,
                "payload": { "token": TOKEN }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["code"],
            "invalid_input"
        );
        assert!(!body.contains(label));
    }
    assert!(store.list().await.unwrap().is_empty());
    for (provider, kind, payload, label) in [
        (
            "bluesky",
            "app_password",
            json!({"identifier": "example.bsky.social", "password": LOGIN_SECRET}),
            "example.bsky.social",
        ),
        ("github", "api_token", json!({"token": TOKEN}), "octocat"),
        (
            "vercel",
            "api_token",
            json!({"project_id": "prj_synthetic", "team_id": "team_synthetic", "token": TOKEN}),
            "kirzner-staging (prj_synthetic)",
        ),
    ] {
        let (status, response) = call(
            &app,
            "POST",
            "/api/credentials",
            Some(token.as_str()),
            Some(json!({
                "provider": provider, "kind": kind, "payload": payload
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let row: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(row["account_label"], label);
    }
    assert_eq!(store.list().await.unwrap().len(), 3);
}

#[tokio::test]
async fn normative_envelope_opens_after_rewrap_without_old_key() {
    let vector: Value =
        serde_json::from_str(include_str!("fixtures/credential-envelope-v1.json")).unwrap();
    let str_at = |name: &str| vector[name].as_str().unwrap();
    let wrapped = &vector["rewrap"];
    let scratch = Scratch::new();
    let db = BusinessStore::connect(&scratch.url()).await.unwrap();
    let store = db
        .credential_database()
        .open(keys(wrapped["kek"].as_str().unwrap(), None))
        .await
        .unwrap();
    let raw = SqlitePool::connect(&scratch.url()).await.unwrap();
    let id = str_at("credential_id");
    let mut tx = raw.begin().await.unwrap();
    sqlx::query("INSERT INTO credentials (id, provider, kind, account_label, status, current_version, created_at, updated_at)
        VALUES (?, 'github', 'api_token', 'Fixture', 'valid', 7, '2025-01-01T00:00:00.000Z', '2025-01-01T00:00:00.000Z')")
        .bind(id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO credential_versions VALUES (?, 7, ?, ?, 'aes-256-gcm', ?, ?, ?, ?, '2025-01-01T00:00:00.000Z', NULL)")
        .bind(id).bind(wrapped["kek_id"].as_str().unwrap()).bind(str_at("kek_id"))
        .bind(URL_SAFE_NO_PAD.decode(wrapped["dek_nonce"].as_str().unwrap()).unwrap())
        .bind(URL_SAFE_NO_PAD.decode(wrapped["wrapped_dek"].as_str().unwrap()).unwrap())
        .bind(URL_SAFE_NO_PAD.decode(str_at("payload_nonce")).unwrap())
        .bind(URL_SAFE_NO_PAD.decode(str_at("ciphertext")).unwrap())
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .verify(&Actor::system(), id, &SyntheticVerifier)
            .await
            .unwrap()
            .status,
        "valid"
    );
    sqlx::query("UPDATE credential_versions SET payload_kek_id = kek_id")
        .execute(&raw)
        .await
        .unwrap();
    assert_eq!(
        store
            .verify(&Actor::system(), id, &SyntheticVerifier)
            .await
            .unwrap_err(),
        Error::Envelope
    );
    assert!(matches!(
        Payload::parse(
            kirzner::credentials::Provider::GitHub,
            str_at("payload_json").as_bytes()
        ),
        Ok(Payload::GitHub { .. })
    ));
}

#[tokio::test]
async fn migration_0005_upgrades_0004_and_x_app_survives_key_rotation() {
    use kirzner::credentials::Provider;
    use sqlx::migrate::Migrator;

    const APP_SECRET: &str = "synthetic-x-app-secret";
    const REPLACEMENT: &str = "synthetic-x-app-replacement";
    let scratch = Scratch::new();
    let options: sqlx::sqlite::SqliteConnectOptions = scratch.url().parse().unwrap();
    let pool = SqlitePool::connect_with(options.create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let current = sqlx::migrate!("./migrations/sqlite");
    let previous = Migrator::with_migrations(
        current
            .iter()
            .filter(|migration| migration.version <= 4)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    let version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version, 4);
    sqlx::query("INSERT INTO campaigns VALUES ('old','old','Old campaign','','2026-12-01','2026-12-02','2026-12-01')")
        .execute(&pool).await.unwrap();
    pool.close().await;

    let db = BusinessStore::connect(&scratch.url())
        .await
        .unwrap()
        .credential_database();
    let store = db.open(keys(OLD, None)).await.unwrap();
    let actor = Actor::owner("owner").unwrap();
    let input = |secret| {
        serde_json::to_vec(&json!({"client_id": "synthetic-client","client_secret": secret}))
            .unwrap()
    };
    let invalid =
        json!({"client_id":"synthetic-client","client_secret":APP_SECRET,"name":"caller label"});
    assert!(matches!(
        Payload::parse(Provider::X, invalid.to_string().as_bytes()),
        Err(Error::Invalid)
    ));
    let initial = store
        .import_x_app(&actor, &input(APP_SECRET))
        .await
        .unwrap();
    assert_eq!(initial.provider, "x");
    assert_eq!(initial.current_version, Some(1));
    let rotated = store
        .import_x_app(&actor, &input(REPLACEMENT))
        .await
        .unwrap();
    assert_eq!(rotated.id, initial.id);
    assert_eq!(rotated.current_version, Some(2));
    let rotating = db.open(keys(NEW, Some(OLD))).await.unwrap();
    rotating.rotate_kek(&actor).await.unwrap();
    let store = db.open(keys(NEW, None)).await.unwrap();
    let mut row = store
        .verify(&actor, &initial.id, &SyntheticVerifier)
        .await
        .unwrap();
    assert_eq!(row.account_label, "X OAuth app");
    assert_eq!(row.current_version, Some(2));
    assert_eq!(row.status, "valid");

    let pool = SqlitePool::connect(&scratch.url()).await.unwrap();
    let version: i64 =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE version = 5 AND success")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version, 5);
    let campaign: String = sqlx::query_scalar("SELECT title FROM campaigns WHERE id = 'old'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(campaign, "Old campaign");
    let ids: i64 = sqlx::query_scalar("SELECT count(*) FROM x_post_receipts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ids, 0);
    let ciphertexts: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT ciphertext FROM credential_versions WHERE credential_id = ?")
            .bind(&initial.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(ciphertexts.len(), 2);
    for ciphertext in ciphertexts {
        for secret in [APP_SECRET, REPLACEMENT] {
            assert!(
                !ciphertext
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes())
            );
        }
    }
    // The provider is part of the authenticated envelope, even though the DB accepts X.
    sqlx::query("UPDATE credentials SET provider = 'linkedin' WHERE id = ?")
        .bind(&initial.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.verify(&actor, &initial.id, &SyntheticVerifier).await,
        Err(Error::Envelope)
    ));
    sqlx::query("UPDATE credentials SET provider = 'x' WHERE id = ?")
        .bind(&initial.id)
        .execute(&pool)
        .await
        .unwrap();
    row = store
        .verify(&actor, &initial.id, &SyntheticVerifier)
        .await
        .unwrap();
    assert_eq!(row.current_version, Some(2));
    pool.close().await;
}

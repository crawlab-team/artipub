use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use kirzner::{AppState, BusinessStore, credentials::auth::Scope, router};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;

async fn setup() -> (axum::Router, PathBuf, BusinessStore) {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("kirzner-articles-{}-{suffix}", std::process::id()));
    std::fs::create_dir_all(directory.join("frontend")).unwrap();
    std::fs::write(directory.join("frontend/index.html"), "<html>app</html>").unwrap();
    let store = BusinessStore::connect(&format!(
        "sqlite://{}",
        directory.join("db.sqlite3").display()
    ))
    .await
    .unwrap();
    let app = router(
        AppState::new(store.clone(), directory.clone()),
        directory.join("frontend"),
    );
    (app, directory, store)
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    value: Option<Value>,
    origin: Option<&str>,
) -> (StatusCode, Value) {
    send_with_authorization(app, method, uri, value, origin, None).await
}

async fn send_with_bearer(
    app: &axum::Router,
    method: &str,
    uri: &str,
    value: Option<Value>,
    origin: Option<&str>,
    bearer: Option<&str>,
) -> (StatusCode, Value) {
    let authorization = bearer.map(|bearer| format!("Bearer {bearer}"));
    send_with_authorization(app, method, uri, value, origin, authorization.as_deref()).await
}

async fn send_with_authorization(
    app: &axum::Router,
    method: &str,
    uri: &str,
    value: Option<Value>,
    origin: Option<&str>,
    authorization: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("Host", "127.0.0.1:4317");
    if let Some(origin) = origin {
        builder = builder.header("Origin", origin);
    }
    if let Some(authorization) = authorization {
        builder = builder.header(header::AUTHORIZATION, authorization);
    }
    if value.is_some() {
        builder = builder.header("Content-Type", "application/json");
    }
    let response = app
        .clone()
        .oneshot(
            builder
                .body(value.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn approval(experiment: &Value, version: u32) -> Value {
    json!({
        "expected_revision": experiment["workspace_revision"],
        "command": {"type":"decide_proposal", "experiment_id":experiment["experiment_id"],
            "version":version, "approved":true, "reason":"Approve synthetic package"},
    })
}

async fn approve_package(app: &axum::Router, packaged: &Value, version: u32) -> i64 {
    let (status, response) = send(
        app,
        "POST",
        "/api/workspace",
        Some(approval(packaged, version)),
        Some("http://127.0.0.1:4317"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    response["workspace"]["revision"].as_i64().unwrap()
}

#[tokio::test]
async fn article_crud_platform_catalog_and_spa_routes() {
    let (app, directory, store) = setup().await;
    let input = json!({"title":"  Article title ","summary":"Summary","body_markdown":"## Body","tags":[" rust "," writing "],"category":"tech"});
    let (status, created) = send(&app, "POST", "/api/articles", Some(input.clone()), None).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["title"], "Article title");
    let created_at = created["created_at"].clone();
    assert_eq!(
        send(&app, "GET", "/api/articles", None, None).await.1["articles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        send(&app, "GET", &format!("/api/articles/{id}"), None, None)
            .await
            .1["id"],
        id
    );
    let (status, updated) = send(
        &app,
        "PUT",
        &format!("/api/articles/{id}"),
        Some(json!({"title":"Changed","body_markdown":"new"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["created_at"], created_at);
    assert_eq!(
        send(
            &app,
            "POST",
            "/api/articles",
            Some(json!({"title":"  ","body_markdown":"x"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &app,
            "POST",
            "/api/articles",
            Some(json!({"title":"Oversized","body_markdown":"x".repeat(524_289)})),
            None,
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let special = "Quoted: \"value\"\n---\nSecond line";
    let body = "Body\n---\nEnd";
    let (status, _) = send(
        &app,
        "PUT",
        &format!("/api/articles/{id}"),
        Some(json!({
            "title": special,
            "summary": special,
            "tags": [special, "comma, bracket]"],
            "category": special,
            "cover": special,
            "body_markdown": body,
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["generic"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, package) = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/generic"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for field in ["title", "summary", "category", "cover"] {
        assert_eq!(package["manifest"][field], special, "{field}");
    }
    assert_eq!(
        package["manifest"]["tags"],
        json!([special, "comma, bracket]"])
    );
    assert_eq!(package["article_md"], body);
    let (status, catalog) = send(&app, "GET", "/api/platforms", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let list = catalog["platforms"].as_array().unwrap();
    assert_eq!(list.len(), 10);
    assert!(
        list.iter()
            .all(|platform| platform["content_kind"] == "article")
    );
    assert_eq!(
        list.iter()
            .filter(|platform| {
                platform["content_kind"] == "article" && platform["supervised_draft"] == true
            })
            .count(),
        8
    );
    for id in ["v2ex", "generic"] {
        let platform = list.iter().find(|platform| platform["id"] == id).unwrap();
        assert_eq!(platform["content_kind"], "article");
        assert_eq!(platform["supervised_draft"], false);
        assert_eq!(platform["mode"], "manual_only");
    }
    let (status, articles) = send(
        &app,
        "GET",
        "/api/platforms?content_kind=article",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(articles, catalog);
    let (status, video) = send(&app, "GET", "/api/platforms?content_kind=video", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let video_platforms = video["platforms"].as_array().unwrap();
    assert_eq!(video_platforms.len(), 1);
    let channels = &video_platforms[0];
    assert_eq!(channels["id"], "wechat_channels");
    assert_eq!(channels["content_kind"], "video");
    assert_eq!(channels["supervised_draft"], true);
    assert_eq!(channels["mode"], "supervised_draft");
    assert_eq!(
        channels["editor_url"],
        "https://channels.weixin.qq.com/platform/post/create"
    );
    let (status, all) = send(&app, "GET", "/api/platforms?content_kind=all", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let all_platforms = all["platforms"].as_array().unwrap();
    assert_eq!(all_platforms.len(), 11);
    assert!(list.iter().all(|platform| all_platforms.contains(platform)));
    assert!(all_platforms.contains(channels));
    let (status, invalid) =
        send(&app, "GET", "/api/platforms?content_kind=image", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid["error"],
        "content_kind must be article, video, or all"
    );
    let mut routes = vec![
        "/brief",
        "/articles",
        "/articles/new",
        "/publishing",
        "/platforms",
        "/credentials",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    routes.push(format!("/articles/{id}"));
    for route in routes {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(route.as_str())
                    .header("Host", "127.0.0.1:4317")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{route}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8",
            "{route}",
        );
        let html = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(html.as_ref(), b"<html>app</html>");
    }
    assert_eq!(
        send(&app, "DELETE", &format!("/api/articles/{id}"), None, None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", &format!("/api/articles/{id}"), None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn packages_are_linked_to_workspace_and_publish_status() {
    let (app, directory, store) = setup().await;
    let (status, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Bundle","body_markdown":"# Body"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = article["id"].as_str().unwrap();
    let (status, rejected) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["generic","wechat_channels"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        rejected["error"],
        "Platform \"wechat_channels\" is video-only; use `kirzner publish video-package`"
    );
    let status = send(&app, "GET", "/api/publish/status", None, None).await;
    assert_eq!(status.0, StatusCode::OK);
    assert_eq!(status.1["items"], json!([]));
    let (status, packaged) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["zhihu","wechat_oa","juejin","v2ex","generic","zhihu"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{packaged}");
    let packages = packaged["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 5);
    for package in packages {
        let platform = package["platform"].as_str().unwrap();
        let (status, fetched) = send(
            &app,
            "GET",
            &format!("/api/articles/{id}/packages/{platform}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fetched["article_id"], id);
        assert_eq!(fetched["platform"], platform);
        assert_eq!(fetched["proposal_version"], 1);
        assert_eq!(fetched["attempt_id"], package["attempt_id"]);
        assert_eq!(fetched["package_digest"], package["package_digest"]);
        assert_eq!(fetched["package_digest"].as_str().unwrap().len(), 64);
        assert_eq!(fetched["manifest"]["platform"], platform);
        assert_eq!(fetched["article_md"], "# Body");
        assert!(fetched["checklist_md"].is_string());
        if platform == "wechat_oa" {
            assert!(fetched["article_html"].is_string());
        } else {
            assert!(fetched["article_html"].is_null());
        }
        if matches!(platform, "generic" | "v2ex") {
            assert!(fetched["supervised_draft"].is_null());
        } else {
            assert!(fetched["supervised_draft"].is_object());
        }
    }
    assert!(!directory.join("packages").exists());
    assert!(!directory.join("files").exists());
    let status = send(&app, "GET", "/api/publish/status", None, None).await.1;
    assert_eq!(status["items"].as_array().unwrap().len(), 5);
    assert!(
        status["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["state"] == "packaged")
    );
    let zhihu_package = packages
        .iter()
        .find(|package| package["platform"] == "zhihu")
        .unwrap();
    let attempt_id = zhihu_package["attempt_id"].as_str().unwrap();
    let digest = zhihu_package["package_digest"].as_str().unwrap();
    let revision = packaged["workspace_revision"].as_i64().unwrap();
    let (status, repeated) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["zhihu"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&repeated["packages"][0], zhihu_package);
    assert_eq!(repeated["workspace_revision"], revision);
    let revision = approve_package(&app, &packaged, 1).await;
    let (prepared_status, _) = send(&app, "POST", "/api/workspace", Some(json!({
        "expected_revision": revision,
        "command": {"type":"prepare_draft", "attempt_id":attempt_id, "version":1, "package_digest":digest,
            "evidence_kind":"synthetic", "overwrite_check":"empty", "evidence":"Synthetic editor preparation evidence"}
    })), None).await;
    assert_eq!(prepared_status, StatusCode::OK);
    let prepared_status = send(
        &app,
        "GET",
        &format!("/api/publish/status?attempt={attempt_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(prepared_status.0, StatusCode::OK);
    assert_eq!(prepared_status.1["items"][0]["state"], "prepared_in_editor");
    let (verify_status, verified) = send(&app, "POST", "/api/workspace", Some(json!({
        "expected_revision": revision + 1,
        "command": {"type":"verify_draft", "attempt_id":attempt_id, "version":1, "package_digest":digest,
            "draft_id":"synthetic-draft", "draft_url":null, "readback_digest":digest, "evidence_kind":"synthetic",
            "note":"Synthetic verification note"}
    })), None).await;
    assert_eq!(verify_status, StatusCode::OK);
    let attempt = verified["workspace"]["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|attempt| attempt["id"] == attempt_id)
        .unwrap();
    assert_eq!(
        attempt["supervised_draft_history"][1]["note"],
        "Synthetic verification note"
    );
    let verified_status = send(
        &app,
        "GET",
        &format!("/api/publish/status?attempt={attempt_id}"),
        None,
        None,
    )
    .await
    .1;
    assert_eq!(verified_status["items"][0]["state"], "verified_draft");
    assert!(
        send(&app, "GET", "/api/articles/../packages/v2ex", None, None)
            .await
            .0
            .is_client_error()
    );
    assert_eq!(
        send(
            &app,
            "GET",
            &format!("/api/articles/{id}/packages/nope"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn agent_packages_need_explicit_owner_approval_before_draft_or_publication() {
    let (app, directory, store) = setup().await;
    let database = store.credential_database();
    let agent = database
        .issue_token(Scope::Agent, "test-agent", &[])
        .await
        .unwrap();
    let owner = database
        .issue_token(Scope::Owner, "test-owner", &[])
        .await
        .unwrap();
    let monitor = database
        .issue_token(Scope::Monitoring, "test-monitor", &[])
        .await
        .unwrap();
    let origin = Some("http://127.0.0.1:4317");
    let (status, article) = send_with_bearer(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Synthetic publication","body_markdown":"Body"})),
        origin,
        Some(agent.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = article["id"].as_str().unwrap();
    let article_path = format!("/api/articles/{id}");
    let package_path = format!("{article_path}/package");
    let article_edit = json!({"title":"Synthetic publication","body_markdown":"Edited body"});
    let selection = json!({"platforms":["v2ex","zhihu"]});
    let (status, packaged) = send_with_bearer(
        &app,
        "POST",
        &package_path,
        Some(selection.clone()),
        origin,
        Some(agent.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{packaged}");
    let (_, pending) = send(&app, "GET", "/api/workspace", None, None).await;
    let experiment = &pending["experiments"][0];
    assert_eq!(experiment["id"], packaged["experiment_id"]);
    assert_eq!(experiment["proposals"][0]["version"], 1);
    assert_eq!(experiment["decisions"], json!([]));
    let package = &packaged["packages"][0];
    let draft = &packaged["packages"][1];
    assert_eq!(package["platform"], "v2ex");
    assert_eq!(draft["platform"], "zhihu");
    let prepare = json!({"type":"prepare_draft", "attempt_id": draft["attempt_id"],
        "version":1, "package_digest":draft["package_digest"], "evidence_kind":"synthetic",
        "overwrite_check":"empty", "evidence":"Synthetic editor preparation evidence"});
    let verify = json!({"type":"verify_draft", "attempt_id": draft["attempt_id"],
        "version":1, "package_digest":draft["package_digest"], "evidence_kind":"synthetic",
        "draft_id":"synthetic-draft", "readback_digest":draft["package_digest"]});
    let input = json!({
        "experiment_id": packaged["experiment_id"],
        "version": 1,
        "package_digest": package["package_digest"],
        "url": "https://example.com/synthetic-publication",
    });
    let mut insecure = input.clone();
    insecure["url"] = json!("http://example.com/synthetic-publication");
    let record = "/api/publish/record";
    for command in [&prepare, &verify] {
        let (status, rejected) = send_with_bearer(
            &app,
            "POST",
            "/api/workspace",
            Some(json!({"expected_revision":pending["revision"], "command":command})),
            origin,
            Some(agent.as_str()),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("no current founder approval")
        );
    }
    let (status, rejected) = send_with_bearer(
        &app,
        "POST",
        record,
        Some(input.clone()),
        origin,
        Some(owner.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("no current founder approval")
    );

    let approval_request = approval(&packaged, 1);
    for (method, path, value) in [
        ("POST", "/api/workspace", Some(approval_request.clone())),
        ("POST", record, Some(input.clone())),
        ("DELETE", article_path.as_str(), None),
        ("POST", "/api/credentials", None),
        ("GET", "/api/credentials/audit", None),
    ] {
        let (status, _) =
            send_with_bearer(&app, method, path, value, origin, Some(agent.as_str())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    for command in [
        json!({"type":"decide_opportunity", "opportunity_id":"opportunity-1", "disposition":"choose", "reason":"Synthetic decision"}),
        json!({"type":"adopt_learning", "experiment_id":experiment["id"], "observation_id":"observation-1"}),
        json!({"type":"review_return", "attempt_id":draft["attempt_id"], "return_id":"return-1",
            "accepted":true, "note":"Synthetic review"}),
    ] {
        let (status, response) = send_with_bearer(
            &app,
            "POST",
            "/api/workspace",
            Some(json!({"expected_revision":pending["revision"], "command":command})),
            origin,
            Some(agent.as_str()),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{}: {response}",
            command["type"]
        );
    }
    for (method, path) in [
        ("POST", "/api/articles"),
        ("PUT", article_path.as_str()),
        ("DELETE", article_path.as_str()),
        ("POST", package_path.as_str()),
        ("POST", "/api/workspace"),
        ("POST", record),
        ("POST", "/api/credentials"),
        ("POST", "/api/files"),
    ] {
        let (status, _) =
            send_with_bearer(&app, method, path, None, origin, Some(monitor.as_str())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    for authorization in [
        "Bearer kz_owner_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "Basic abc",
        "Bearer",
    ] {
        let (status, _) = send_with_authorization(
            &app,
            "POST",
            "/api/workspace",
            Some(approval_request.clone()),
            origin,
            Some(authorization),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{authorization}");
    }
    assert_eq!(
        send(&app, "GET", "/api/workspace", None, None).await.1,
        pending
    );
    assert_eq!(
        send(
            &app,
            "POST",
            record,
            Some(input.clone()),
            Some("https://evil.example")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "POST", record, Some(insecure), None).await.0,
        StatusCode::BAD_REQUEST
    );

    let (status, approved) = send_with_bearer(
        &app,
        "POST",
        "/api/workspace",
        Some(approval_request),
        origin,
        Some(owner.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(
        approved["workspace"]["experiments"][0]["decisions"][0]["approved"],
        true
    );
    let mut revision = approved["workspace"]["revision"].as_i64().unwrap();
    for command in [&prepare, &verify] {
        let (status, updated) = send_with_bearer(
            &app,
            "POST",
            "/api/workspace",
            Some(json!({"expected_revision":revision, "command":command})),
            origin,
            Some(agent.as_str()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        revision = updated["workspace"]["revision"].as_i64().unwrap();
    }
    let (status, _) = send_with_bearer(
        &app,
        "POST",
        record,
        Some(input.clone()),
        origin,
        Some(agent.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, recorded) = send_with_bearer(
        &app,
        "POST",
        record,
        Some(input.clone()),
        origin,
        Some(owner.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        recorded["action"]["publish_attempt_id"],
        package["attempt_id"]
    );
    assert_eq!(recorded["workspace_revision"], revision + 1);
    let (status, published) =
        send(&app, "GET", "/api/publish/status?platform=v2ex", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        published["workspace_revision"],
        recorded["workspace_revision"]
    );
    assert_eq!(published["items"][0]["attempt_id"], package["attempt_id"]);
    assert_eq!(published["items"][0]["state"], "confirmed_public");
    assert_eq!(published["items"][0]["public_url"], input["url"]);

    let (status, _) = send_with_bearer(
        &app,
        "PUT",
        &article_path,
        Some(article_edit),
        origin,
        Some(agent.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, revised) = send_with_bearer(
        &app,
        "POST",
        &package_path,
        Some(selection),
        origin,
        Some(agent.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    let workspace = send(&app, "GET", "/api/workspace", None, None).await.1;
    assert_eq!(workspace["experiments"][0]["proposals"][1]["version"], 2);
    assert_eq!(
        workspace["experiments"][0]["decisions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(workspace["attempts"][2]["proposal_version"], 2);
    let (status, rejected) = send_with_bearer(
        &app,
        "POST",
        record,
        Some(json!({
            "experiment_id": revised["experiment_id"],
            "version":2,
            "package_digest":revised["packages"][0]["package_digest"],
            "url":"https://example.com/synthetic-revised-publication",
        })),
        origin,
        Some(owner.as_str()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("no current founder approval")
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn approving_a_repackaged_article_does_not_unlock_the_superseded_package() {
    let (app, directory, store) = setup().await;
    let database = store.credential_database();
    let agent = database
        .issue_token(Scope::Agent, "test-agent", &[])
        .await
        .unwrap();
    let owner = database
        .issue_token(Scope::Owner, "test-owner", &[])
        .await
        .unwrap();
    let agent = Some(agent.as_str());
    let owner = Some(owner.as_str());
    let origin = Some("http://127.0.0.1:4317");
    let (status, article) = send_with_bearer(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Synthetic article","body_markdown":"First body"})),
        origin,
        agent,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let article_path = format!("/api/articles/{}", article["id"].as_str().unwrap());
    let package_path = format!("{article_path}/package");
    let selection = json!({"platforms":["zhihu"]});
    let (status, first) = send_with_bearer(
        &app,
        "POST",
        &package_path,
        Some(selection.clone()),
        origin,
        agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, updated) = send_with_bearer(
        &app,
        "PUT",
        &article_path,
        Some(json!({"title":"Synthetic article","body_markdown":"Updated body"})),
        origin,
        agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let (status, second) =
        send_with_bearer(&app, "POST", &package_path, Some(selection), origin, agent).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(first["experiment_id"], second["experiment_id"]);
    let old_package = &first["packages"][0];
    let current_package = &second["packages"][0];
    assert_ne!(
        old_package["package_digest"],
        current_package["package_digest"]
    );
    let (_, pending) = send(&app, "GET", "/api/workspace", None, None).await;
    assert_eq!(pending["experiments"][0]["proposals"][1]["version"], 2);
    assert_eq!(pending["experiments"][0]["decisions"], json!([]));
    assert_eq!(pending["attempts"][0]["proposal_version"], 1);
    assert_eq!(pending["attempts"][1]["proposal_version"], 2);

    let (status, approved) = send_with_bearer(
        &app,
        "POST",
        "/api/workspace",
        Some(approval(&second, 2)),
        origin,
        owner,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let mut revision = approved["workspace"]["revision"].as_i64().unwrap();
    for (version, package, expected) in [
        (1, old_package, StatusCode::CONFLICT),
        (2, current_package, StatusCode::OK),
    ] {
        let attempt = &package["attempt_id"];
        let digest = &package["package_digest"];
        for command in [
            json!({"type":"prepare_draft", "attempt_id":attempt, "version":version, "package_digest":digest,
                "evidence_kind":"synthetic", "overwrite_check":"empty", "evidence":"Synthetic editor preparation"}),
            json!({"type":"verify_draft", "attempt_id":attempt, "version":version, "package_digest":digest,
                "evidence_kind":"synthetic", "draft_id":"synthetic-draft", "readback_digest":digest}),
        ] {
            let (status, response) = send_with_bearer(
                &app,
                "POST",
                "/api/workspace",
                Some(json!({"expected_revision":revision, "command":command})),
                origin,
                agent,
            )
            .await;
            assert_eq!(
                status, expected,
                "proposal v{version}, {}: {response}",
                command["type"]
            );
            if status == StatusCode::OK {
                revision = response["workspace"]["revision"].as_i64().unwrap();
            } else {
                assert!(
                    response["error"]
                        .as_str()
                        .unwrap()
                        .contains("proposal changed")
                );
            }
        }
        let (status, response) = send_with_bearer(
            &app, "POST", "/api/publish/record",
            Some(json!({"experiment_id":second["experiment_id"], "version":version, "package_digest":digest,
                "url":"https://example.com/synthetic-publication"})),
            origin, owner,
        ).await;
        assert_eq!(status, expected, "proposal v{version}: {response}");
        if status == StatusCode::OK {
            assert_eq!(&response["action"]["publish_attempt_id"], attempt);
        } else {
            assert!(
                response["error"]
                    .as_str()
                    .unwrap()
                    .contains("proposal changed")
            );
        }
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn recording_a_public_url_requires_resolving_the_matched_draft() {
    let (app, directory, store) = setup().await;
    let (status, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Synthetic draft conflict","body_markdown":"Body"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = article["id"].as_str().unwrap();
    let (status, packaged) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["zhihu"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let package = &packaged["packages"][0];
    let revision = approve_package(&app, &packaged, 1).await;
    let (status, _) = send(
        &app,
        "POST",
        "/api/workspace",
        Some(json!({
            "expected_revision": revision,
            "command": {
                "type": "unknown_draft",
                "attempt_id": package["attempt_id"],
                "version": 1,
                "package_digest": package["package_digest"],
                "evidence_kind": "synthetic",
                "reason": "Synthetic unknown draft outcome",
            },
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let record = "/api/publish/record";
    let input = json!({
        "experiment_id": packaged["experiment_id"],
        "version": 1,
        "package_digest": package["package_digest"],
        "url": "https://example.com/synthetic-publication",
    });
    let (status, rejected) = send(&app, "POST", record, Some(input.clone()), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("Reconcile the unknown draft outcome")
    );

    let (status, _) = send(
        &app,
        "POST",
        "/api/workspace",
        Some(json!({
            "expected_revision": revision + 1,
            "command": {
                "type": "reconcile_draft",
                "attempt_id": package["attempt_id"],
                "note": "Synthetic reconciliation",
                "readback_evidence": "Synthetic editor read-back",
                "evidence_kind": "synthetic",
            },
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, recorded) = send(&app, "POST", record, Some(input.clone()), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        recorded["action"]["publish_attempt_id"],
        package["attempt_id"]
    );
    assert_eq!(recorded["workspace_revision"], revision + 3);
    assert_eq!(
        send(&app, "POST", record, Some(input), None).await,
        (StatusCode::OK, recorded)
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn package_reads_follow_committed_digest_and_failed_requests_stay_hidden() {
    let (app, directory, store) = setup().await;
    let fresh = send(&app, "GET", "/api/publish/status", None, None).await;
    assert_eq!(fresh.0, StatusCode::OK);
    assert_eq!(fresh.1["workspace_revision"], 0);
    assert_eq!(fresh.1["items"], json!([]));
    assert!(store.read_workspace("local").await.unwrap().is_none());
    let (_, created) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Digest","body_markdown":"old"})),
        None,
    )
    .await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(
        send(
            &app,
            "POST",
            &format!("/api/articles/{id}/package"),
            Some(json!({"platforms":["zhihu","nonexistent_platform"]})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &app,
            "GET",
            &format!("/api/articles/{id}/packages/zhihu"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let first = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["generic"]})),
        None,
    )
    .await;
    assert_eq!(first.0, StatusCode::OK);
    let experiment_id = first.1["experiment_id"].as_str().unwrap().to_owned();
    let first_package = &first.1["packages"][0];
    let (_, updated) = send(
        &app,
        "PUT",
        &format!("/api/articles/{id}"),
        Some(json!({"title":"Digest","body_markdown":"updated"})),
        None,
    )
    .await;
    assert_eq!(updated["body_markdown"], "updated");
    let second = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["generic"]})),
        None,
    )
    .await;
    assert_eq!(second.0, StatusCode::OK);
    let second_package = &second.1["packages"][0];
    assert_ne!(
        first_package["package_digest"],
        second_package["package_digest"]
    );
    assert_ne!(first_package["attempt_id"], second_package["attempt_id"]);
    let fetched = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/generic"),
        None,
        None,
    )
    .await;
    assert_eq!(fetched.0, StatusCode::OK);
    assert_eq!(fetched.1["article_md"], "updated");
    assert_eq!(fetched.1["attempt_id"], second_package["attempt_id"]);
    assert_eq!(fetched.1["proposal_version"], 2);
    assert!(fetched.1["supervised_draft"].is_null());

    let article_uri = format!("/api/articles/{id}");
    let (status, _) = send(
        &app,
        "PUT",
        &article_uri,
        Some(json!({"title":"Digest","body_markdown":"old"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, repackaged) = send(
        &app,
        "POST",
        &format!("{article_uri}/package"),
        Some(json!({"platforms":["generic"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, fetched) = send(
        &app,
        "GET",
        &format!("{article_uri}/packages/generic"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["article_md"], "old");
    assert_eq!(
        fetched["attempt_id"],
        repackaged["packages"][0]["attempt_id"]
    );
    assert_eq!(fetched["package_digest"], first_package["package_digest"]);
    assert_ne!(fetched["attempt_id"], first_package["attempt_id"]);
    assert_eq!(fetched["proposal_version"], 3);
    approve_package(&app, &repackaged, 3).await;
    let action = kirzner::publish::record(
        &store,
        &experiment_id,
        3,
        first_package["package_digest"].as_str().unwrap(),
        "https://example.com/article",
    )
    .await
    .unwrap();
    assert_eq!(
        action.publish_attempt_id.as_deref(),
        fetched["attempt_id"].as_str()
    );
    let publication_status = send(
        &app,
        "GET",
        &format!(
            "/api/publish/status?attempt={}",
            fetched["attempt_id"].as_str().unwrap()
        ),
        None,
        None,
    )
    .await;
    assert_eq!(
        publication_status.1["items"][0]["state"],
        "confirmed_public"
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn manual_only_platforms_reject_supervised_draft_history() {
    let (app, directory, store) = setup().await;
    let (_, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Manual","body_markdown":"Body"})),
        None,
    )
    .await;
    let id = article["id"].as_str().unwrap();
    let (status, packaged) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["v2ex","generic"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let revision = approve_package(&app, &packaged, 1).await;
    for package in packaged["packages"].as_array().unwrap() {
        let attempt_id = package["attempt_id"].as_str().unwrap();
        let digest = package["package_digest"].as_str().unwrap();
        for command_type in ["prepare_draft", "unknown_draft"] {
            let command_value = match command_type {
                "prepare_draft" => json!({
                    "type": command_type,
                    "attempt_id": attempt_id,
                    "version": 1,
                    "package_digest": digest,
                    "evidence_kind": "synthetic",
                    "overwrite_check": "empty",
                    "evidence": "Synthetic evidence"
                }),
                "unknown_draft" => json!({
                    "type": command_type,
                    "attempt_id": attempt_id,
                    "version": 1,
                    "package_digest": digest,
                    "evidence_kind": "synthetic",
                    "reason": "Synthetic unknown outcome"
                }),
                _ => unreachable!(),
            };
            let (status, response) = send(
                &app,
                "POST",
                "/api/workspace",
                Some(json!({
                    "expected_revision": revision,
                    "command": command_value
                })),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                response["error"]
                    .as_str()
                    .is_some_and(|error| error.contains("does not support supervised drafts")),
                "{response}"
            );
        }
        let status = send(
            &app,
            "GET",
            &format!("/api/publish/status?attempt={attempt_id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status.0, StatusCode::OK);
        assert_eq!(status.1["items"][0]["event_count"], 0);
        assert_eq!(status.1["items"][0]["state"], "packaged");
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn packaging_can_prepare_a_pending_revision_after_draft_reconciliation() {
    let (app, directory, store) = setup().await;
    let (status, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Versioned","body_markdown":"Same content"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = article["id"].as_str().unwrap();
    let uri = format!("/api/articles/{id}/package");
    let input = json!({"platforms":["zhihu"]});
    let (status, first) = send(&app, "POST", &uri, Some(input.clone()), None).await;
    assert_eq!(status, StatusCode::OK);

    let experiment_id = first["experiment_id"].as_str().unwrap();
    let attempt_id = first["packages"][0]["attempt_id"].as_str().unwrap();
    let digest = first["packages"][0]["package_digest"].as_str().unwrap();
    let revision = approve_package(&app, &first, 1).await;
    let (status, _) = send(
        &app,
        "POST",
        "/api/workspace",
        Some(json!({
            "expected_revision": revision,
            "command": {"type":"unknown_draft", "attempt_id":attempt_id, "version":1,
                "package_digest":digest, "evidence_kind":"synthetic", "reason":"Synthetic unknown outcome"},
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        send(&app, "POST", &uri, Some(input.clone()), None).await.0,
        StatusCode::CONFLICT
    );
    let (status, _) = send(
        &app,
        "POST",
        "/api/workspace",
        Some(json!({
            "expected_revision": revision + 1,
            "command": {"type":"reconcile_draft", "attempt_id":attempt_id, "note":"Synthetic reconciliation",
                "readback_evidence":"Synthetic editor readback", "evidence_kind":"synthetic"},
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let workspace = store.read_workspace("local").await.unwrap().unwrap();
    let mut proposal = workspace.experiments[0].proposals[0].content.clone();
    proposal.observation_window = "After the revised review period".into();
    let (status, _) = send(
        &app,
        "POST",
        "/api/workspace",
        Some(json!({
            "expected_revision": revision + 2,
            "command": {"type":"revise_proposal", "experiment_id":experiment_id, "proposal":proposal},
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = send(&app, "POST", &uri, Some(input), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(second["packages"][0]["attempt_id"], attempt_id);
    assert_eq!(second["packages"][0]["package_digest"], digest);
    let (status, fetched) = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/zhihu"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["attempt_id"], second["packages"][0]["attempt_id"]);
    assert_eq!(fetched["proposal_version"], 2);
    assert_eq!(fetched["supervised_draft"]["proposal_version"], 2);
    let old = store
        .get_article_package_by_attempt(attempt_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.proposal_version, 1);
    let workspace = store.read_workspace("local").await.unwrap().unwrap();
    assert_eq!(workspace.experiments[0].decisions.len(), 1);
    assert_eq!(workspace.experiments[0].decisions[0].version, 1);
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn package_insert_failure_rolls_back_workspace_and_all_packages() {
    let (app, directory, store) = setup().await;
    let url = format!("sqlite://{}", directory.join("db.sqlite3").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_zhihu_package BEFORE INSERT ON article_packages
         WHEN NEW.platform = 'zhihu'
         BEGIN SELECT RAISE(ABORT, 'Synthetic persistence failure'); END",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Atomic","body_markdown":"Body"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = article["id"].as_str().unwrap();
    let uri = format!("/api/articles/{id}/package");
    let input = json!({"platforms":["generic","zhihu"]});
    let (status, _) = send(&app, "POST", &uri, Some(input.clone()), None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(store.read_workspace("local").await.unwrap().is_none());
    assert!(
        store
            .get_article_package_by_attempt("attempt-1")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_article_package_by_attempt("attempt-2")
            .await
            .unwrap()
            .is_none()
    );

    sqlx::query("DROP TRIGGER reject_zhihu_package")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let (status, response) = send(&app, "POST", &uri, Some(input), None).await;
    assert_eq!(status, StatusCode::OK);
    let attempt_id = response["packages"][0]["attempt_id"].as_str().unwrap();
    let readonly = BusinessStore::connect_readonly(&url).await.unwrap();
    let package = readonly
        .get_article_package_by_attempt(attempt_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(package.platform, "generic");
    assert!(package.supervised_draft_json.is_none());
    readonly.close().await;

    let workspace = store.read_workspace("local").await.unwrap().unwrap();
    let mut stale_package = package;
    stale_package.attempt_id = "stale-attempt".into();
    let error = store
        .commit_workspace_with_article_packages(0, &workspace, &[stale_package])
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        kirzner::storage::StorageError::StaleRevision
    ));
    assert!(
        store
            .get_article_package_by_attempt("stale-attempt")
            .await
            .unwrap()
            .is_none()
    );
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn article_mutations_reject_untrusted_origins() {
    let (app, directory, store) = setup().await;
    for (method, uri, body) in [
        (
            "POST",
            "/api/articles",
            json!({"title":"T","body_markdown":"x"}),
        ),
        (
            "PUT",
            "/api/articles/art-nope",
            json!({"title":"T","body_markdown":"x"}),
        ),
        ("DELETE", "/api/articles/art-nope", Value::Null),
        (
            "POST",
            "/api/articles/art-nope/package",
            json!({"platforms":["zhihu"]}),
        ),
    ] {
        assert_eq!(
            send(
                &app,
                method,
                uri,
                (!body.is_null()).then_some(body),
                Some("https://evil.example")
            )
            .await
            .0,
            StatusCode::FORBIDDEN,
            "{method} {uri}"
        );
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

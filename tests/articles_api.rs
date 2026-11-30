use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use kirzner::{AppState, BusinessStore, router};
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
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("Host", "127.0.0.1:4317");
    if let Some(origin) = origin {
        builder = builder.header("Origin", origin);
    }
    if value.is_some() {
        builder = builder.header("Content-Type", "application/json");
    }
    let response = app
        .clone()
        .oneshot(
            builder
                .body(value.map_or_else(|| Body::empty(), |value| Body::from(value.to_string())))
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
    let (status, catalog) = send(&app, "GET", "/api/platforms", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let list = catalog["platforms"].as_array().unwrap();
    assert_eq!(list.len(), 10);
    assert_eq!(
        list.iter()
            .filter(|platform| platform["supervised_draft"] == true)
            .count(),
        8
    );
    for id in ["v2ex", "generic"] {
        let platform = list.iter().find(|platform| platform["id"] == id).unwrap();
        assert_eq!(platform["supervised_draft"], false);
        assert_eq!(platform["mode"], "manual_only");
    }
    let mut routes = vec![
        "/brief",
        "/articles",
        "/articles/new",
        "/publishing",
        "/platforms",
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
    let (status, packaged) = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["zhihu","wechat_oa","juejin","v2ex"]})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{packaged}");
    let packages = packaged["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 4);
    for package in packages {
        assert!(
            package["attempt_id"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        );
        assert!(
            package["package_digest"]
                .as_str()
                .is_some_and(|value| value.len() == 64)
        );
    }
    let zhihu = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/zhihu"),
        None,
        None,
    )
    .await
    .1;
    assert!(zhihu["supervised_draft"].is_object());
    assert!(zhihu["article_html"].is_null());
    let wechat = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/wechat_oa"),
        None,
        None,
    )
    .await
    .1;
    assert!(wechat["supervised_draft"].is_object());
    assert!(wechat["article_html"].is_string());
    let v2ex = send(
        &app,
        "GET",
        &format!("/api/articles/{id}/packages/v2ex"),
        None,
        None,
    )
    .await
    .1;
    assert!(v2ex["supervised_draft"].is_null());
    let status = send(&app, "GET", "/api/publish/status", None, None).await.1;
    assert_eq!(status["items"].as_array().unwrap().len(), 4);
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
    let (verify_status, _) = send(&app, "POST", "/api/workspace", Some(json!({
        "expected_revision": revision + 1,
        "command": {"type":"verify_draft", "attempt_id":attempt_id, "version":1, "package_digest":digest,
            "draft_id":"synthetic-draft", "draft_url":null, "readback_digest":digest, "evidence_kind":"synthetic"}
    })), None).await;
    assert_eq!(verify_status, StatusCode::OK);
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
    let first_digest = first.1["packages"][0]["package_digest"].clone();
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
    assert_ne!(first_digest, second.1["packages"][0]["package_digest"]);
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
    assert!(fetched.1["supervised_draft"].is_null());
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn package_reads_reject_symlinked_directories_and_files() {
    use std::os::unix::fs::symlink;
    let (app, directory, store) = setup().await;
    let (_, article) = send(
        &app,
        "POST",
        "/api/articles",
        Some(json!({"title":"Links","body_markdown":"safe"})),
        None,
    )
    .await;
    let id = article["id"].as_str().unwrap();
    let packaged = send(
        &app,
        "POST",
        &format!("/api/articles/{id}/package"),
        Some(json!({"platforms":["generic"]})),
        None,
    )
    .await;
    assert_eq!(packaged.0, StatusCode::OK);
    let digest = packaged.1["packages"][0]["package_digest"]
        .as_str()
        .unwrap();
    let bundle = directory
        .join("packages")
        .join(id)
        .join("generic")
        .join(digest);
    let external = directory.join("outside.md");
    std::fs::write(&external, "secret").unwrap();
    let moved = bundle.with_extension("saved");
    std::fs::rename(&bundle, &moved).unwrap();
    symlink(&moved, &bundle).unwrap();
    assert_eq!(
        send(
            &app,
            "GET",
            &format!("/api/articles/{id}/packages/generic"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    std::fs::remove_file(&bundle).unwrap();
    std::fs::rename(&moved, &bundle).unwrap();
    let article_md = bundle.join("article.md");
    std::fs::remove_file(&article_md).unwrap();
    symlink(&external, &article_md).unwrap();
    assert_eq!(
        send(
            &app,
            "GET",
            &format!("/api/articles/{id}/packages/generic"),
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

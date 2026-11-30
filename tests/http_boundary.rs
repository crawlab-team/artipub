use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use kirzner::{
    AppState, BusinessStore, parse_allowed_origins, router, router_with_allowed_origins,
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}
#[tokio::test]
async fn local_access_files_conflicts_and_recovery() {
    let directory = std::env::temp_dir().join(format!("kirzner-http-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let store = BusinessStore::connect(&format!(
        "sqlite://{}",
        directory.join("business.sqlite3").display()
    ))
    .await
    .unwrap();
    let app = router(
        AppState::new(store.clone(), directory.clone()),
        directory.join("frontend"),
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/workspace")
                .header("Host", "127.0.0.1:4317")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await["revision"], 0);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/workspace")
                .header("Host", "evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::FORBIDDEN,
        "Host rejects DNS rebinding"
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/workspace")
                .header("Host", "127.0.0.1:4317")
                .header("Origin", "https://evil.example")
                .header("Content-Type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let upload = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/files?name=draft.md")
                .header("Host", "127.0.0.1:4317")
                .header("Content-Type", "text/markdown")
                .body(Body::from("Synthetic draft fixture"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upload.status(), StatusCode::OK);
    let file = body(upload).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/{}", file["reference"].as_str().unwrap()))
                .header("Host", "127.0.0.1:4317")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["Content-Disposition"], "attachment");
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "Synthetic draft fixture"
    );
    std::fs::write(
        directory.join(file["reference"].as_str().unwrap()),
        "corrupted",
    )
    .unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/{}", file["reference"].as_str().unwrap()))
                .header("Host", "127.0.0.1:4317")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "Corrupted referenced content must not be served as the original file"
    );
    for path in [
        "/files/business.sqlite3",
        "/api/forensic",
        "/data/business.sqlite3",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("Host", "127.0.0.1:4317")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let brief = json!({"product":"Synthetic HTTP test", "customer":"Solo founders", "capabilities":"Draft", "objective":"Test", "time_budget":"1h", "money_budget":"0", "channels":"Owned", "constraints":"No publishing", "materials":[]});
    let mutation = json!({"expected_revision":0,"command":{"type":"save_brief","brief":brief}});
    let request = || {
        Request::builder()
            .method("POST")
            .uri("/api/workspace")
            .header("Host", "127.0.0.1:4317")
            .header("Content-Type", "application/json")
            .body(Body::from(mutation.to_string()))
            .unwrap()
    };
    assert_eq!(
        app.clone().oneshot(request()).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone().oneshot(request()).await.unwrap().status(),
        StatusCode::CONFLICT,
        "Stale UI revisions cannot overwrite state"
    );
    assert_eq!(store.load_workspace("local").await.unwrap().revision, 1);
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn configured_tailnet_origin_allows_proxy_hosts_and_rejects_mismatches() {
    let directory = std::env::temp_dir().join(format!("kirzner-origin-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let store = BusinessStore::connect(&format!(
        "sqlite://{}",
        directory.join("business.sqlite3").display()
    ))
    .await
    .unwrap();
    let app = router_with_allowed_origins(
        AppState::new(store.clone(), directory.clone()),
        directory.join("frontend"),
        parse_allowed_origins(
            "https://hp-code-2.tail6262a7.ts.net:4317,https://other.tail6262a7.ts.net:4317",
        )
        .unwrap(),
    );

    for host in [
        "127.0.0.1:4317",
        "hp-code-2.tail6262a7.ts.net:4317",
        "HP-CODE-2.TAIL6262A7.TS.NET:4317",
    ] {
        for method in ["GET", "POST"] {
            let mut request = Request::builder()
                .method(method)
                .uri("/api/workspace")
                .header("Host", host)
                .header("Origin", "https://hp-code-2.tail6262a7.ts.net:4317");
            if method == "POST" {
                request = request.header("Content-Type", "application/json");
            }
            let response = app
                .clone()
                .oneshot(
                    request
                        .body(if method == "POST" {
                            Body::from("{}")
                        } else {
                            Body::empty()
                        })
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_ne!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{method} with {host}"
            );
            assert_eq!(
                response.status(),
                if method == "GET" {
                    StatusCode::OK
                } else {
                    StatusCode::UNPROCESSABLE_ENTITY
                },
                "{method} with {host}"
            );
        }
    }

    for (host, origin) in [
        ("127.0.0.1:4317", "https://evil.example"),
        ("127.0.0.1:4317", "http://hp-code-2.tail6262a7.ts.net:4317"),
        (
            "hp-code-2.tail6262a7.ts.net:4317",
            "http://hp-code-2.tail6262a7.ts.net:4317",
        ),
        ("evil.example", "https://hp-code-2.tail6262a7.ts.net:4317"),
        (
            "hp-code-2.tail6262a7.ts.net:4318",
            "https://hp-code-2.tail6262a7.ts.net:4317",
        ),
        (
            "hp-code-2.tail6262a7.ts.net:80",
            "https://hp-code-2.tail6262a7.ts.net:4317",
        ),
        (
            "other.tail6262a7.ts.net:4317",
            "https://hp-code-2.tail6262a7.ts.net:4317",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/workspace")
                    .header("Host", host)
                    .header("Origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(body(response).await["error"].is_string());
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn allowed_origins_parser_rejects_non_origins() {
    for origin in [
        "https://hp-code-2.tail6262a7.ts.net:4317/",
        "https://hp-code-2.tail6262a7.ts.net:4317/path",
        "https://hp-code-2.tail6262a7.ts.net:4317?a=1",
        "https://hp-code-2.tail6262a7.ts.net:4317#x",
        "https://user@hp-code-2.tail6262a7.ts.net:4317",
        "https://hp-code-2.\ttail6262a7.ts.net:4317",
        "https://hp-code-2.\ntail6262a7.ts.net:4317",
        "https://hp-code-2. tail6262a7.ts.net:4317",
        "https://hp-code-2.tail6262a7.ts.net\\:4317",
        "https://host:",
        "https://host:invalid",
        "javascript:alert(1)",
        "https://",
    ] {
        assert!(parse_allowed_origins(origin).is_err(), "accepted {origin}");
    }
    assert!(parse_allowed_origins("https://a.ts.net,").is_err());
    assert_eq!(
        parse_allowed_origins("https://HP-Code-2.tail6262a7.ts.net:443").unwrap()[0].serialized,
        "https://hp-code-2.tail6262a7.ts.net"
    );
    assert!(parse_allowed_origins("").unwrap().is_empty());
}

#[tokio::test]
async fn default_ports_are_normalized_for_hosts_and_origins() {
    let directory =
        std::env::temp_dir().join(format!("kirzner-default-ports-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let store = BusinessStore::connect(&format!(
        "sqlite://{}",
        directory.join("business.sqlite3").display()
    ))
    .await
    .unwrap();
    let app = router_with_allowed_origins(
        AppState::new(store.clone(), directory.clone()),
        directory.join("frontend"),
        parse_allowed_origins(
            "https://explicit-default.tail6262a7.ts.net:443,https://implicit-default.tail6262a7.ts.net",
        )
        .unwrap(),
    );

    for (host, origin) in [
        (
            "explicit-default.tail6262a7.ts.net",
            "https://explicit-default.tail6262a7.ts.net",
        ),
        (
            "implicit-default.tail6262a7.ts.net:443",
            "https://implicit-default.tail6262a7.ts.net:443",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header("Host", host)
                    .header("Origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{host} / {origin}");
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn default_boundary_stays_loopback_only_for_hosts_and_origins() {
    let directory =
        std::env::temp_dir().join(format!("kirzner-default-origin-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let store = BusinessStore::connect(&format!(
        "sqlite://{}",
        directory.join("business.sqlite3").display()
    ))
    .await
    .unwrap();
    let app = router_with_allowed_origins(
        AppState::new(store.clone(), directory.clone()),
        directory.join("frontend"),
        Vec::new(),
    );
    for (host, origin) in [
        ("evil.example", "http://evil.example"),
        ("127.0.0.1:4317", "https://hp-code-2.tail6262a7.ts.net:4317"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/workspace")
                    .header("Host", host)
                    .header("Origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    store.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}

use crate::{
    handoffs, marketing,
    model::{BusinessError, Mutation, Workspace},
    storage::{BusinessStore, StorageError, StoredArticle},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;

#[derive(Clone)]
pub struct AppState {
    pub store: BusinessStore,
    pub workspace_id: String,
    pub data_dir: PathBuf,
    pub frontend_dir: PathBuf,
}
impl AppState {
    pub fn new(store: BusinessStore, data_dir: PathBuf) -> Self {
        Self {
            store,
            workspace_id: crate::storage::LOCAL_WORKSPACE_ID.into(),
            data_dir,
            frontend_dir: "frontend/dist".into(),
        }
    }
}

#[derive(Debug)]
struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
impl From<BusinessError> for ApiError {
    fn from(error: BusinessError) -> Self {
        let status = match error {
            BusinessError::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            BusinessError::Conflict(_) => StatusCode::CONFLICT,
            BusinessError::NotFound(_) => StatusCode::NOT_FOUND,
        };
        Self(status, error.to_string())
    }
}
impl From<StorageError> for ApiError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::StaleRevision => Self(StatusCode::CONFLICT, error.to_string()),
            // Database errors may contain a connection string or query data.
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Database operation failed; business data has not been overwritten".into(),
            ),
        }
    }
}

pub fn router(state: AppState, frontend: PathBuf) -> Router {
    router_with_allowed_origins(state, frontend, Vec::new())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedOrigin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub serialized: String,
}

pub fn parse_allowed_origins(value: &str) -> Result<Vec<AllowedOrigin>, String> {
    if value.is_empty() {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|origin| {
            parse_origin(origin)
                .ok_or_else(|| format!("Invalid KIRZNER_ALLOWED_ORIGINS entry: {origin}"))
        })
        .collect()
}

fn parse_origin(origin: &str) -> Option<AllowedOrigin> {
    if origin.is_empty()
        || origin
            .chars()
            .any(|character| character.is_ascii_whitespace() || character.is_control())
    {
        return None;
    }
    let (_, authority) = origin.split_once("://")?;
    if authority.is_empty()
        || authority.chars().any(|character| {
            matches!(character, '\\' | '/' | '?' | '#' | '@') || character.is_control()
        })
        || authority.ends_with(':')
    {
        return None;
    }
    let parsed = Url::parse(origin).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    Some(AllowedOrigin {
        scheme: parsed.scheme().to_owned(),
        host: parsed.host_str()?.to_ascii_lowercase(),
        port: parsed.port_or_known_default()?,
        serialized: parsed.origin().ascii_serialization(),
    })
}

#[derive(Debug)]
struct RequestHost {
    host: String,
    port: Option<u16>,
}

fn parse_request_host(value: &str) -> Option<RequestHost> {
    if value.is_empty()
        || value
            .chars()
            .any(|character| character.is_ascii_whitespace())
        || value.chars().any(|character| {
            matches!(character, '/' | '?' | '#' | '@' | '\\') || character.is_control()
        })
    {
        return None;
    }
    let parsed = Url::parse(&format!("http://{value}/")).ok()?;
    if parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some() {
        return None;
    }
    let (raw_host, port) = if let Some(bracketed) = value.strip_prefix('[') {
        let end = bracketed.find(']')?;
        let suffix = &bracketed[end + 1..];
        let port = if suffix.is_empty() {
            None
        } else {
            Some(suffix.strip_prefix(':')?.parse().ok()?)
        };
        (format!("[{}]", &bracketed[..end]), port)
    } else if let Some((host, raw_port)) = value.rsplit_once(':') {
        if host.contains(':') || raw_port.is_empty() {
            return None;
        }
        (host.to_owned(), Some(raw_port.parse().ok()?))
    } else {
        (value.to_owned(), None)
    };
    if parsed.host_str()?.eq_ignore_ascii_case(&raw_host) {
        Some(RequestHost {
            host: parsed.host_str()?.to_ascii_lowercase(),
            port,
        })
    } else {
        None
    }
}

pub fn router_with_allowed_origins(
    mut state: AppState,
    frontend: PathBuf,
    allowed_origins: Vec<AllowedOrigin>,
) -> Router {
    state.frontend_dir = frontend;
    Router::new()
        .route("/api/workspace", get(workspace).post(mutate))
        .route("/api/health", get(health))
        .route("/api/handoffs/{id}", get(handoff))
        .route("/api/handoffs/{id}/continuation", get(continuation))
        .route("/api/files", post(upload))
        .route("/api/platforms", get(platforms))
        .route("/api/articles", get(list_articles).post(create_article))
        .route(
            "/api/articles/{id}",
            get(get_article).put(update_article).delete(delete_article),
        )
        .route("/api/articles/{id}/package", post(package_article))
        .route(
            "/api/articles/{id}/packages/{platform}",
            get(article_package),
        )
        .route("/api/publish/status", get(publish_status))
        .route("/files/{id}", get(download))
        .route("/assets/{file}", get(asset))
        .route("/", get(index))
        .route("/opportunities", get(index))
        .route("/experiments", get(index))
        .route("/handoffs", get(index))
        .route("/results", get(index))
        .route("/brief", get(index))
        .route("/articles", get(index))
        .route("/articles/new", get(index))
        .route("/articles/{id}", get(index))
        .route("/publishing", get(index))
        .route("/platforms", get(index))
        .layer(DefaultBodyLimit::max(5 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(
            allowed_origins,
            local_boundary,
        ))
        .with_state(Arc::new(state))
}

async fn index(State(state): State<Arc<AppState>>) -> Result<Response, ApiError> {
    let bytes = std::fs::read(state.frontend_dir.join("index.html")).map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Build the frontend with npm --prefix frontend run build".into(),
        )
    })?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], bytes).into_response())
}
async fn asset(
    State(state): State<Arc<AppState>>,
    Path(file): Path<String>,
) -> Result<Response, ApiError> {
    if file.starts_with('.')
        || !file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Asset not found".into()));
    }
    let media_type = if file.ends_with(".js") {
        "application/javascript"
    } else if file.ends_with(".css") {
        "text/css"
    } else {
        "application/octet-stream"
    };
    let bytes = std::fs::read(state.frontend_dir.join("assets").join(file))
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Asset not found".into()))?;
    Ok(([(header::CONTENT_TYPE, media_type)], bytes).into_response())
}

async fn local_boundary(
    State(allowed_origins): State<Vec<AllowedOrigin>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(parse_request_host);
    let Some(host) = host else {
        return forbidden("Use the loopback address shown by the local application");
    };
    let local = is_loopback_host(&host.host);
    let configured_host = allowed_origins
        .iter()
        .any(|origin| host_matches(&host, origin));
    if !local && !configured_host {
        return forbidden("Use the loopback address shown by the local application");
    }
    if let Some(origin) = request.headers().get(header::ORIGIN) {
        let parsed_origin = origin.to_str().ok().and_then(parse_origin);
        let allowed = parsed_origin.is_some_and(|origin| {
            if local {
                (origin.scheme == "http"
                    && origin.host == host.host
                    && origin.port == host.port.unwrap_or(80))
                    || allowed_origins
                        .iter()
                        .any(|allowed| same_origin(&origin, allowed))
            } else {
                allowed_origins
                    .iter()
                    .any(|allowed| same_origin(&origin, allowed) && host_matches(&host, allowed))
            }
        });
        if !allowed {
            return forbidden("Cross-origin requests are not permitted");
        }
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY, "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    response
}

fn forbidden(message: &str) -> Response {
    ApiError(StatusCode::FORBIDDEN, message.into()).into_response()
}

fn is_loopback_host(host: &str) -> bool {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
        || host.eq_ignore_ascii_case("localhost")
}

fn host_matches(host: &RequestHost, origin: &AllowedOrigin) -> bool {
    host.host.eq_ignore_ascii_case(&origin.host)
        && host
            .port
            .unwrap_or(if origin.scheme == "https" { 443 } else { 80 })
            == origin.port
}

fn same_origin(left: &AllowedOrigin, right: &AllowedOrigin) -> bool {
    left.scheme == right.scheme && left.host == right.host && left.port == right.port
}

async fn health(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({"application": "kirzner", "backend": state.store.backend()}))
}

async fn platforms() -> Json<Value> {
    Json(json!({"platforms": crate::publish::platform_catalog()}))
}

async fn list_articles(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"articles": state.store.list_articles().await?}),
    ))
}

#[derive(Deserialize)]
struct ArticleInput {
    title: String,
    #[serde(default)]
    summary: Option<String>,
    body_markdown: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    cover: Option<String>,
}

fn validate_article(input: &mut ArticleInput) -> Result<(), ApiError> {
    input.title = input.title.trim().to_owned();
    if input.title.is_empty() || input.title.chars().count() > 200 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Title must contain 1–200 characters".into(),
        ));
    }
    if input.body_markdown.len() > 524_288 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Article body exceeds 524288 bytes".into(),
        ));
    }
    input.tags = input.tags.iter().map(|tag| tag.trim().to_owned()).collect();
    if input.tags.len() > 20 || input.tags.iter().any(String::is_empty) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Tags must be nonempty and contain at most 20 entries".into(),
        ));
    }
    Ok(())
}

fn timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}

static ARTICLE_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

async fn create_article(
    State(state): State<Arc<AppState>>,
    input: Result<Json<ArticleInput>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(mut input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    validate_article(&mut input)?;
    let time = timestamp();
    let article = StoredArticle {
        id: format!(
            "art-{time}-{:x}",
            ARTICLE_ID_COUNTER.fetch_add(1, Ordering::Relaxed)
        ),
        title: input.title,
        summary: input.summary,
        body_markdown: input.body_markdown,
        tags: input.tags,
        category: input.category,
        cover: input.cover,
        created_at: time.clone(),
        updated_at: time,
    };
    state.store.create_article(&article).await?;
    Ok((StatusCode::CREATED, Json(article)).into_response())
}

async fn get_article(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<StoredArticle>, ApiError> {
    state
        .store
        .get_article(&id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Article not found".into()))
}

async fn update_article(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    input: Result<Json<ArticleInput>, JsonRejection>,
) -> Result<Json<StoredArticle>, ApiError> {
    let Json(mut input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    validate_article(&mut input)?;
    let Some(mut article) = state.store.get_article(&id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "Article not found".into()));
    };
    article.title = input.title;
    article.summary = input.summary;
    article.body_markdown = input.body_markdown;
    article.tags = input.tags;
    article.category = input.category;
    article.cover = input.cover;
    let next_timestamp = timestamp();
    article.updated_at = if next_timestamp <= article.updated_at {
        article
            .updated_at
            .parse::<u128>()
            .unwrap_or_default()
            .saturating_add(1)
            .to_string()
    } else {
        next_timestamp
    };
    if !state.store.update_article(&article).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Article not found".into()));
    }
    Ok(Json(article))
}

async fn delete_article(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if state.store.delete_article(&id).await? {
        Ok(Json(json!({"deleted": true, "id": id})))
    } else {
        Err(ApiError(StatusCode::NOT_FOUND, "Article not found".into()))
    }
}

#[derive(Deserialize)]
struct PackageInput {
    platforms: Vec<String>,
}

async fn package_article(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    input: Result<Json<PackageInput>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    if !safe_article_id(&id) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Invalid article ID".into(),
        ));
    }
    let Json(input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    let mut platforms = input.platforms;
    if platforms.len() > 32 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Choose at most 32 platforms".into(),
        ));
    }
    platforms.sort();
    platforms.dedup();
    if platforms.is_empty()
        || platforms
            .iter()
            .any(|platform| !crate::publish::is_valid_platform(platform))
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Choose one or more valid platforms".into(),
        ));
    }
    let article = state
        .store
        .get_article(&id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Article not found".into()))?;
    let (experiment_id, workspace_revision, packages) =
        crate::publish::package_stored_article(&state.store, &state.data_dir, &article, &platforms)
            .await
            .map_err(publish_error)?;
    Ok(Json(
        json!({"article_id": id, "experiment_id": experiment_id, "workspace_revision": workspace_revision, "packages": packages}),
    ))
}

fn safe_article_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains('/')
        && !id.contains("..")
        && !id.contains('\\')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn publish_error(error: crate::publish::PublishError) -> ApiError {
    match error {
        crate::publish::PublishError::Business(crate::model::BusinessError::Conflict(message)) => {
            ApiError(StatusCode::CONFLICT, message)
        }
        crate::publish::PublishError::Business(crate::model::BusinessError::Invalid(message)) => {
            ApiError(StatusCode::BAD_REQUEST, message)
        }
        crate::publish::PublishError::Business(crate::model::BusinessError::NotFound(message)) => {
            ApiError(StatusCode::NOT_FOUND, message)
        }
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not create publication package".into(),
        ),
    }
}

async fn article_package(
    State(state): State<Arc<AppState>>,
    Path((id, platform)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    if !safe_article_id(&id) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Invalid article ID".into(),
        ));
    }
    if !crate::publish::is_valid_platform(&platform) {
        return Err(ApiError(StatusCode::NOT_FOUND, "Package not found".into()));
    }
    let workspace = state
        .store
        .read_workspace(&state.workspace_id)
        .await?
        .unwrap_or_else(|| Workspace::empty(&state.workspace_id));
    let experiment_id = format!("exp-article-{id}");
    let digest = workspace
        .attempts
        .iter()
        .rev()
        .find(|attempt| {
            attempt.experiment_id.as_deref() == Some(&experiment_id)
                && attempt
                    .publish_package
                    .as_ref()
                    .is_some_and(|package| package.article_id == id && package.platform == platform)
        })
        .and_then(|attempt| attempt.publish_package.as_ref())
        .map(|package| package.digest.clone())
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Package not found".into()))?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Package not found".into()));
    }
    let directory = state
        .data_dir
        .join("packages")
        .join(&id)
        .join(&platform)
        .join(digest);
    let read = |name: &str| read_package_file(&state.data_dir, &directory, name);
    let manifest: Value = serde_json::from_str(
        &read("manifest.json")
            .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Package not found".into()))?,
    )
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Package manifest is invalid".into(),
        )
    })?;
    let article_md = read("article.md")
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Package not found".into()))?;
    let checklist_md = read("checklist.md")
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Package not found".into()))?;
    let article_html = read("article.html").ok();
    let supervised_draft: Option<Value> = read("supervised-draft.json")
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    Ok(Json(
        json!({"article_id": id, "platform": platform, "manifest": manifest, "article_md": article_md, "article_html": article_html, "checklist_md": checklist_md, "supervised_draft": supervised_draft}),
    ))
}

fn read_package_file(
    data_dir: &std::path::Path,
    directory: &std::path::Path,
    name: &str,
) -> std::io::Result<String> {
    const ALLOWED: [&str; 5] = [
        "manifest.json",
        "article.md",
        "article.html",
        "checklist.md",
        "supervised-draft.json",
    ];
    if !ALLOWED.contains(&name) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let path = directory.join(name);
    let root = data_dir.join("packages");
    let root_metadata = std::fs::symlink_metadata(&root)?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
    }
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let mut current = root;
    for component in relative.components() {
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current)?;
        if metadata.file_type().is_symlink() {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
        if current == path && !metadata.is_file() {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
    }
    std::fs::read_to_string(path)
}

#[derive(Deserialize)]
struct PublishStatusQuery {
    experiment: Option<String>,
    attempt: Option<String>,
    platform: Option<String>,
}

async fn publish_status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PublishStatusQuery>,
) -> Result<Json<Value>, ApiError> {
    let workspace = state
        .store
        .read_workspace(&state.workspace_id)
        .await?
        .unwrap_or_else(|| Workspace::empty(&state.workspace_id));
    let items = crate::publish::status_filtered(
        &workspace,
        query.experiment.as_deref(),
        query.attempt.as_deref(),
        query.platform.as_deref(),
    );
    Ok(Json(
        json!({"workspace_revision": workspace.revision, "items": items}),
    ))
}
async fn workspace(State(state): State<Arc<AppState>>) -> Result<Json<Workspace>, ApiError> {
    Ok(Json(state.store.load_workspace(&state.workspace_id).await?))
}
async fn mutate(
    State(state): State<Arc<AppState>>,
    input: Result<Json<Mutation>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    let mut workspace = state.store.load_workspace(&state.workspace_id).await?;
    if workspace.revision != input.expected_revision {
        return Err(StorageError::StaleRevision.into());
    }
    let result = marketing::apply(&mut workspace, input.command)?;
    if result.changed {
        workspace.revision += 1;
        state
            .store
            .commit_workspace(input.expected_revision, &workspace)
            .await?;
    }
    let status = if result.conflict {
        StatusCode::CONFLICT
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(
            json!({"workspace": workspace, "message": result.message, "conflict": result.conflict}),
        ),
    )
        .into_response())
}

async fn handoff(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let workspace = state.store.load_workspace(&state.workspace_id).await?;
    let attempt = workspace
        .attempts
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Handoff not found".into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=kirzner-handoff.md",
            ),
        ],
        attempt.brief_markdown.clone(),
    )
        .into_response())
}
async fn continuation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let workspace = state.store.load_workspace(&state.workspace_id).await?;
    let attempt = workspace
        .attempts
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Handoff not found".into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=kirzner-continuation.md",
            ),
        ],
        handoffs::continuation(attempt),
    )
        .into_response())
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
}
async fn upload(
    State(state): State<Arc<AppState>>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    if query.name.trim().is_empty() || bytes.is_empty() {
        return Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose a named, nonempty file (up to 5 MB)".into(),
        ));
    }
    let digest = crate::storage::put_content(&state.data_dir, &bytes).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not persist file".into(),
        )
    })?;
    let media_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("application/octet-stream");
    Ok(Json(
        json!({"title": query.name, "reference": format!("files/{digest}"), "media_type": media_type, "note": format!("SHA-256 {digest}; {} bytes", bytes.len())}),
    ))
}
async fn download(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    if id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ApiError(StatusCode::NOT_FOUND, "File not found".into()));
    }
    let bytes = std::fs::read(state.data_dir.join("files").join(&id)).map_err(|_| {
        ApiError(
            StatusCode::NOT_FOUND,
            "File not found; restore referenced files from your backup".into(),
        )
    })?;
    if crate::storage::sha256(&bytes) != id {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "File content does not match its reference; restore it from backup".into(),
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
        ],
        bytes,
    )
        .into_response())
}

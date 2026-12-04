use crate::{
    campaigns_track::{self, MarkPosted, Transition},
    credentials::{self, auth::Scope},
    handoffs, marketing,
    model::{BusinessError, Command, Mutation, Workspace},
    monitoring,
    publish::{self, PublishError},
    storage::{BusinessStore, LOCAL_WORKSPACE_ID, StorageError, StoredArticle},
};
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, MatchedPath, Path, Query, Request, State, rejection::JsonRejection,
    },
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path as FsPath, PathBuf},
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
            workspace_id: LOCAL_WORKSPACE_ID.into(),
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

impl From<campaigns_track::Error> for ApiError {
    fn from(error: campaigns_track::Error) -> Self {
        use campaigns_track::Error;
        match error {
            Error::Invalid(message) => Self(StatusCode::UNPROCESSABLE_ENTITY, message),
            Error::NotFound => Self(StatusCode::NOT_FOUND, error.to_string()),
            Error::Conflict(message) => Self(StatusCode::CONFLICT, message.into()),
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Campaign operation failed".into(),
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
    let database = state.store.credential_database();
    let credential_routes =
        credentials::http::environment_router(database.clone(), credentials::http::live_verifier());
    let public_assets = [
        (
            "manifest.webmanifest",
            "application/manifest+json",
            "public, max-age=3600",
        ),
        ("favicon.svg", "image/svg+xml", "public, max-age=86400"),
        ("apple-touch-icon.png", "image/png", "public, max-age=86400"),
        ("icon-192.png", "image/png", "public, max-age=86400"),
        ("icon-512.png", "image/png", "public, max-age=86400"),
        (
            "icon-512-maskable.png",
            "image/png",
            "public, max-age=86400",
        ),
    ];
    let mut app = Router::new();
    for (file, media_type, cache_control) in public_assets {
        app = app.route(
            &format!("/{file}"),
            get(move |State(state): State<Arc<AppState>>| async move {
                frontend_asset(&state.frontend_dir.join(file), media_type).map(|mut response| {
                    response.headers_mut().insert(
                        header::CACHE_CONTROL,
                        header::HeaderValue::from_static(cache_control),
                    );
                    response
                })
            }),
        );
    }
    app.route("/api/workspace", get(workspace).post(mutate))
        .route("/api/health", get(health))
        .route("/api/monitoring/summary", get(monitoring::summary))
        .route("/api/campaigns", get(list_campaigns))
        .route("/api/campaigns/{id}", get(campaign_detail))
        .route("/api/campaigns/{id}/assets/{asset_id}", get(campaign_asset))
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/mark-posted",
            post(mark_campaign_posted),
        )
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/reopen",
            post(reopen_campaign_channel),
        )
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/approve",
            post(review_campaign_channel),
        )
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/hold",
            post(review_campaign_channel),
        )
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/clear-hold",
            post(review_campaign_channel),
        )
        .route(
            "/api/campaigns/{id}/posts/{post_id}/channels/{channel}/request-revision",
            post(review_campaign_channel),
        )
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
        .route("/api/publish/record", post(record_publication))
        .route("/files/{id}", get(download))
        .route("/assets/{file}", get(asset))
        .route("/", get(index))
        .route("/opportunities", get(index))
        .route("/experiments", get(index))
        .route("/handoffs", get(index))
        .route("/results", get(index))
        .route("/settings", get(index))
        .route("/brief", get(index))
        .route("/articles", get(index))
        .route("/articles/new", get(index))
        .route("/articles/{id}", get(index))
        .route("/publishing", get(index))
        .route("/platforms", get(index))
        .route("/campaigns", get(index))
        .route("/monitoring", get(index))
        .route("/credentials", get(index))
        .layer(DefaultBodyLimit::max(5 * 1024 * 1024))
        .route_layer(middleware::from_fn_with_state(
            database,
            business_write_scope,
        ))
        .with_state(Arc::new(state))
        .merge(credential_routes)
        .layer(middleware::from_fn_with_state(
            allowed_origins,
            local_boundary,
        ))
}

async fn business_write_scope(
    State(database): State<credentials::Database>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return Ok(next.run(request).await);
    }
    let scope = if request.headers().contains_key(header::AUTHORIZATION) {
        database
            .authenticate(request.headers())
            .await
            .map_err(|error| ApiError(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
            .ok_or_else(|| {
                ApiError(
                    StatusCode::UNAUTHORIZED,
                    "Invalid bearer authorization".into(),
                )
            })?
            .scope()
    } else {
        // The outer local boundary has already checked the Host and any Origin.
        Scope::Owner
    };
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    match (scope, request.method(), path) {
        (Scope::Owner, _, _)
        | (
            Scope::Agent,
            &Method::POST,
            Some("/api/workspace" | "/api/articles" | "/api/articles/{id}/package"),
        )
        | (Scope::Agent, &Method::PUT, Some("/api/articles/{id}")) => {
            request.extensions_mut().insert(scope);
            Ok(next.run(request).await)
        }
        _ => Err(owner_required()),
    }
}

fn owner_required() -> ApiError {
    ApiError(StatusCode::FORBIDDEN, "Owner authorization required".into())
}

fn agent_workspace_command(command: &Command) -> bool {
    match command {
        Command::SaveBrief { .. }
        | Command::CreateResearch { .. }
        | Command::CreateExperiment { .. }
        | Command::CreateDraftExperiment { .. }
        | Command::ReviseProposal { .. }
        | Command::PrepareHandoff { .. }
        | Command::AttachExecution { .. }
        | Command::ImportTaskReturn { .. }
        | Command::ImportReturn { .. }
        | Command::RecordAction { .. }
        | Command::RecordHistoricalAction { .. }
        | Command::RecordObservation { .. }
        | Command::PrepareDraft { .. }
        | Command::VerifyDraft { .. }
        | Command::UnknownDraft { .. }
        | Command::ReconcileDraft { .. } => true,
        Command::SaveSettings { .. }
        | Command::DecideOpportunity { .. }
        | Command::DecideProposal { .. }
        | Command::DecideNext { .. }
        | Command::AdoptLearning { .. }
        | Command::ReviewReturn { .. }
        | Command::ReconcileEffects { .. }
        | Command::ReviewDraft { .. } => false,
    }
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
    frontend_asset(&state.frontend_dir.join("assets").join(file), media_type)
}

fn frontend_asset(path: &FsPath, media_type: &'static str) -> Result<Response, ApiError> {
    let bytes = std::fs::read(path)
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
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert("no-store".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY, "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    response
}

fn forbidden(message: &str) -> Response {
    let mut response = ApiError(StatusCode::FORBIDDEN, message.into()).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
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

async fn list_campaigns(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"campaigns": state.store.campaign_store().list().await?}),
    ))
}

async fn campaign_detail(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<campaigns_track::CampaignDetail>, ApiError> {
    Ok(Json(state.store.campaign_store().detail(&id).await?))
}

#[derive(Deserialize)]
struct AssetQuery {
    download: Option<u8>,
}

async fn campaign_asset(
    State(state): State<Arc<AppState>>,
    Path((campaign, id)): Path<(String, String)>,
    Query(query): Query<AssetQuery>,
) -> Result<Response, ApiError> {
    let asset = state.store.campaign_store().asset(&campaign, &id).await?;
    let (asset, bytes) = tokio::task::spawn_blocking(move || {
        let bytes = asset.read(&state.data_dir, &id)?;
        Ok::<_, campaigns_track::Error>((asset, bytes))
    })
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read campaign image".into(),
        )
    })?
    .map_err(|_| campaigns_track::Error::NotFound)?;
    let disposition = if query.download == Some(1) {
        "attachment"
    } else {
        "inline"
    };
    Ok((
        [
            (header::CONTENT_TYPE, asset.mime_type),
            (
                header::CONTENT_DISPOSITION,
                format!("{disposition}; filename=\"{}\"", asset.filename),
            ),
        ],
        bytes,
    )
        .into_response())
}

async fn mark_campaign_posted(
    State(state): State<Arc<AppState>>,
    Path((campaign, post, channel)): Path<(String, String, String)>,
    body: Bytes,
) -> Result<Json<campaigns_track::ChannelItem>, ApiError> {
    let input = if body.is_empty() {
        MarkPosted::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            ApiError(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Invalid publication details".into(),
            )
        })?
    };
    Ok(Json(
        state
            .store
            .campaign_store()
            .transition((&campaign, &post, &channel), Transition::MarkPosted(input))
            .await?,
    ))
}

async fn reopen_campaign_channel(
    State(state): State<Arc<AppState>>,
    Path((campaign, post, channel)): Path<(String, String, String)>,
) -> Result<Json<campaigns_track::ChannelItem>, ApiError> {
    Ok(Json(
        state
            .store
            .campaign_store()
            .transition((&campaign, &post, &channel), Transition::Reopen)
            .await?,
    ))
}

async fn review_campaign_channel(
    State(state): State<Arc<AppState>>,
    Path((campaign, post, channel)): Path<(String, String, String)>,
    route: MatchedPath,
    body: Bytes,
) -> Result<Json<campaigns_track::ChannelItem>, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ApproveInput {
        draft_version: Option<i64>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct HoldInput {
        reason: String,
    }

    #[derive(Default, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct RevisionInput {
        note: String,
        chips: Vec<String>,
    }

    let invalid_details = |_| {
        ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid review details".into(),
        )
    };
    let transition = match route.as_str().rsplit('/').next() {
        Some("approve") => {
            let draft_version = if body.is_empty() {
                None
            } else {
                serde_json::from_slice::<ApproveInput>(&body)
                    .map_err(invalid_details)?
                    .draft_version
            };
            Transition::Approve { draft_version }
        }
        Some("hold") => {
            let HoldInput { reason } = serde_json::from_slice(&body).map_err(invalid_details)?;
            Transition::Hold { reason }
        }
        Some("clear-hold") => Transition::ClearHold,
        Some("request-revision") => {
            let RevisionInput { note, chips } =
                serde_json::from_slice(&body).map_err(invalid_details)?;
            Transition::RequestRevision { note, chips }
        }
        _ => return Err(campaigns_track::Error::NotFound.into()),
    };
    Ok(Json(
        state
            .store
            .campaign_store()
            .transition((&campaign, &post, &channel), transition)
            .await?,
    ))
}

#[derive(Deserialize)]
struct PlatformsQuery {
    content_kind: Option<String>,
}

async fn platforms(Query(query): Query<PlatformsQuery>) -> Result<Json<Value>, ApiError> {
    let mut catalog = publish::platform_catalog();
    match query.content_kind.as_deref().unwrap_or("article") {
        kind @ ("article" | "video") => catalog.retain(|platform| platform.content_kind == kind),
        "all" => {}
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "content_kind must be article, video, or all".into(),
            ));
        }
    }
    Ok(Json(json!({"platforms": catalog})))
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
    let (experiment_id, workspace_revision, packages) =
        publish::package_stored_article(&state.store, &id, &input.platforms)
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

fn publish_error(error: PublishError) -> ApiError {
    match error {
        PublishError::Conflict(message) => ApiError(StatusCode::CONFLICT, message),
        PublishError::Business(BusinessError::Invalid(message)) => {
            ApiError(StatusCode::BAD_REQUEST, message)
        }
        PublishError::Business(error) => error.into(),
        PublishError::Storage(error) => error.into(),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Publication operation failed".into(),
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
    let not_found = || ApiError(StatusCode::NOT_FOUND, "Package not found".into());
    if !publish::is_article_platform(&platform) {
        return Err(not_found());
    }
    let workspace = state
        .store
        .read_workspace(LOCAL_WORKSPACE_ID)
        .await?
        .ok_or_else(not_found)?;
    let experiment_id = format!("exp-article-{id}");
    let attempt = publish::latest_article_attempt(&workspace, &experiment_id, &id, &platform)
        .ok_or_else(not_found)?;
    let package = state
        .store
        .get_article_package_by_attempt(&attempt.id)
        .await?
        .ok_or_else(not_found)?;
    let manifest: Value =
        serde_json::from_str(&package.manifest_json).map_err(StorageError::from)?;
    let supervised_draft: Option<Value> = package
        .supervised_draft_json
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()
        .map_err(StorageError::from)?;
    Ok(Json(json!({
        "article_id": package.article_id,
        "platform": package.platform,
        "attempt_id": package.attempt_id,
        "proposal_version": package.proposal_version,
        "package_digest": package.package_digest,
        "manifest": manifest,
        "article_md": package.article_md,
        "article_html": package.article_html,
        "checklist_md": package.checklist_md,
        "supervised_draft": supervised_draft,
    })))
}

#[derive(Deserialize)]
struct PublishStatusQuery {
    experiment: Option<String>,
    attempt: Option<String>,
    platform: Option<String>,
}

#[derive(Deserialize)]
struct RecordPublicationInput {
    experiment_id: String,
    version: u32,
    package_digest: String,
    url: String,
}

async fn record_publication(
    State(state): State<Arc<AppState>>,
    input: Result<Json<RecordPublicationInput>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    let (action, workspace_revision) = publish::record_with_revision(
        &state.store,
        &input.experiment_id,
        input.version,
        &input.package_digest,
        &input.url,
    )
    .await
    .map_err(publish_error)?;
    Ok(Json(
        json!({"action": action, "workspace_revision": workspace_revision}),
    ))
}

async fn publish_status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PublishStatusQuery>,
) -> Result<Json<Value>, ApiError> {
    let workspace = state
        .store
        .read_workspace(LOCAL_WORKSPACE_ID)
        .await?
        .unwrap_or_else(|| Workspace::empty(LOCAL_WORKSPACE_ID));
    let items = publish::status_filtered(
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
    Extension(scope): Extension<Scope>,
    input: Result<Json<Mutation>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input.map_err(|error| ApiError(error.status(), error.body_text()))?;
    let owner = scope == Scope::Owner;
    if !owner && !agent_workspace_command(&input.command) {
        return Err(owner_required());
    }
    let mut workspace = state.store.load_workspace(&state.workspace_id).await?;
    if workspace.revision != input.expected_revision {
        return Err(StorageError::StaleRevision.into());
    }
    let result = marketing::apply_with_owner_decisions(&mut workspace, input.command, owner)?;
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

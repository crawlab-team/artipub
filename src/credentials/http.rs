use super::{
    Actor, AuditFilter, Database, Error, Payload, Provider, Result, Store,
    crypto::{Keys, random},
    providers::{LiveVerifier, Verifier, linkedin_member_check},
    timestamp,
};
use crate::{
    linkedin::{LinkedIn, REDIRECT_PATH},
    x::{self, X},
};
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, Request, State,
        rejection::{BytesRejection, QueryRejection},
    },
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use time::OffsetDateTime;
use url::Url;
use zeroize::Zeroizing;

#[derive(Clone)]
struct HttpState {
    database: Database,
    keys: KeySource,
    verifier: Arc<dyn Verifier>,
    captures: Arc<Captures>,
    linkedin: Result<LinkedIn>,
    linkedin_states: Arc<OAuthStates<()>>,
    x: Result<X>,
    x_states: Arc<OAuthStates<Zeroizing<String>>>,
}

#[derive(Clone)]
enum KeySource {
    Environment,
    Configured(Store),
}

impl HttpState {
    async fn store(&self) -> Result<Store> {
        match &self.keys {
            KeySource::Environment => self.database.open(Keys::from_env()?).await,
            KeySource::Configured(store) => Ok(store.clone()),
        }
    }
}

/// Inserted only by a trusted owner browser-session middleware after authentication.
#[derive(Clone)]
pub struct OwnerSession {
    actor: Actor,
    session_id: String,
    csrf: Arc<Zeroizing<String>>,
}

impl OwnerSession {
    pub fn new(actor_id: &str, session_id: String, csrf: String) -> Result<Self> {
        if session_id.is_empty() || csrf.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            actor: Actor::owner(actor_id)?,
            session_id,
            csrf: Arc::new(Zeroizing::new(csrf)),
        })
    }

    fn authorize_mutation(&self, headers: &HeaderMap) -> bool {
        headers
            .get("x-csrf-token")
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(self.csrf.as_bytes())))
            && same_origin(headers)
    }
}

#[derive(Clone)]
struct Owner {
    actor: Actor,
    session: Option<OwnerSession>,
}

#[derive(Clone, Copy, Debug)]
struct ApiError(StatusCode, &'static str, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "code": self.1, "error": self.2 }))).into_response()
    }
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        let (status, summary) = match error {
            Error::Invalid | Error::PartialBluesky => {
                (StatusCode::BAD_REQUEST, "Invalid credential input")
            }
            Error::NotFound => (StatusCode::NOT_FOUND, "Credential not found"),
            Error::Conflict => (StatusCode::CONFLICT, "Credential version changed"),
            Error::Unavailable => (StatusCode::CONFLICT, "Credential cannot be used"),
            Error::Target => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Credential target did not match",
            ),
            Error::ProviderAuthentication => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Provider rejected credential authentication",
            ),
            Error::ProviderExpired => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Provider credential expired",
            ),
            Error::ProviderUnavailable => (
                StatusCode::BAD_GATEWAY,
                "Provider verification failed temporarily",
            ),
            Error::WechatIpNotAllowed => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "WeChat rejected the source IP (40164). Check the Official Account IP allowlist (IP白名单).",
            ),
            Error::WechatInvalidAppId => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "WeChat rejected the AppID (40013). Check the Official Account AppID.",
            ),
            Error::WechatInvalidAppSecret => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "WeChat rejected the AppSecret (40125). Check the Official Account AppSecret.",
            ),
            Error::WechatNetwork => (
                StatusCode::BAD_GATEWAY,
                "Could not reach WeChat. Check the network and KIRZNER_WECHAT_PROXY_URL.",
            ),
            Error::LinkedInRedirectMismatch => (
                StatusCode::SERVICE_UNAVAILABLE,
                "The stored LinkedIn app redirect_uri does not match the configured KIRZNER_LINKEDIN_REDIRECT_URI or KIRZNER_PUBLIC_BASE_URL callback URI; update the stored LinkedIn app or OAuth configuration",
            ),
            Error::Key | Error::KeyLimit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Credential master key is unavailable for this operation",
            ),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Credential operation failed",
            ),
        };
        Self(status, error.code(), summary)
    }
}

type ApiResult<T> = std::result::Result<T, ApiError>;

pub(crate) fn environment_router(database: Database, verifier: Arc<dyn Verifier>) -> Router {
    routes(HttpState {
        database,
        keys: KeySource::Environment,
        verifier,
        captures: Arc::default(),
        linkedin: LinkedIn::live(),
        linkedin_states: Arc::default(),
        x: X::live(),
        x_states: Arc::default(),
    })
}

/// Build the credential routes with an explicit store and read-only verifier.
pub fn router(database: Database, store: Store, verifier: Arc<dyn Verifier>) -> Router {
    configured_router(database, store, verifier, LinkedIn::live(), X::live())
}

/// Supply an explicit LinkedIn client for a configured credential router.
pub fn router_with_linkedin(
    database: Database,
    store: Store,
    verifier: Arc<dyn Verifier>,
    linkedin: LinkedIn,
) -> Router {
    configured_router(database, store, verifier, Ok(linkedin), X::live())
}

/// Supply an explicit X client for a configured credential router.
pub fn router_with_x(
    database: Database,
    store: Store,
    verifier: Arc<dyn Verifier>,
    x: X,
) -> Router {
    configured_router(database, store, verifier, LinkedIn::live(), Ok(x))
}

fn configured_router(
    database: Database,
    store: Store,
    verifier: Arc<dyn Verifier>,
    linkedin: Result<LinkedIn>,
    x: Result<X>,
) -> Router {
    routes(HttpState {
        database,
        keys: KeySource::Configured(store),
        verifier,
        captures: Arc::default(),
        linkedin,
        linkedin_states: Arc::default(),
        x,
        x_states: Arc::default(),
    })
}

pub(crate) fn live_verifier() -> Arc<dyn Verifier> {
    Arc::new(LiveVerifier)
}

fn routes(state: HttpState) -> Router {
    let credentials = Router::new()
        .route("/", get(list).post(create))
        .route("/audit", get(audit))
        .route("/{id}/rotate", post(replace))
        .route("/{id}/revoke", post(revoke))
        .route("/{id}/verify", post(verify))
        .route("/capture/start", post(capture_start))
        .route("/capture/callback", get(capture_callback))
        .route("/capture/complete", post(capture_complete))
        .route("/oauth/linkedin/start", post(linkedin_start))
        .route("/oauth/linkedin/callback", get(linkedin_callback))
        .route("/oauth/x/start", post(x_start))
        .route("/oauth/x/callback", get(x_callback))
        .fallback(unknown)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(
            state.database.clone(),
            require_owner,
        ))
        .with_state(state);
    Router::new().nest("/api/credentials", credentials)
}

async fn require_owner(
    State(database): State<Database>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let browser_only = path.starts_with("/capture/");
    let oauth_callback = matches!(path, "/oauth/linkedin/callback" | "/oauth/x/callback")
        && request.method() == Method::GET;
    let oauth_start = matches!(path, "/oauth/linkedin/start" | "/oauth/x/start");
    let session = request.extensions().get::<OwnerSession>().cloned();
    let mut response = if oauth_callback {
        next.run(request).await
    } else if oauth_start && !request.headers().contains_key(header::AUTHORIZATION) {
        unauthorized().into_response()
    } else {
        match authorization(
            &database,
            request.headers(),
            request.method(),
            session,
            browser_only,
        )
        .await
        {
            Ok(owner) => {
                request.extensions_mut().insert(owner);
                next.run(request).await
            }
            Err(error) => error.into_response(),
        }
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    if oauth_callback {
        response.headers_mut().insert(
            header::REFERRER_POLICY,
            header::HeaderValue::from_static("no-referrer"),
        );
    }
    response
}

async fn authorization(
    database: &Database,
    headers: &HeaderMap,
    method: &Method,
    session: Option<OwnerSession>,
    browser_only: bool,
) -> ApiResult<Owner> {
    if headers.contains_key(header::AUTHORIZATION) {
        let principal = database
            .authenticate(headers)
            .await?
            .ok_or(unauthorized())?;
        let actor = principal.owner_actor().ok_or(forbidden())?;
        if !browser_only {
            return Ok(Owner {
                actor,
                session: None,
            });
        }
        if session.is_none() {
            return Err(forbidden());
        }
    }
    let session = session.ok_or(unauthorized())?;
    if !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && !session.authorize_mutation(headers)
    {
        return Err(forbidden());
    }
    Ok(Owner {
        actor: session.actor.clone(),
        session: Some(session),
    })
}

fn same_origin(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| Url::parse(value).ok())
    else {
        return false;
    };
    let expected = origin.origin().ascii_serialization();
    let loopback = matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    (origin.scheme() == "https" || origin.scheme() == "http" && loopback)
        && expected
            .split_once("://")
            .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
        && headers[header::ORIGIN].as_bytes() == expected.as_bytes()
}

fn unauthorized() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "unauthenticated",
        "Owner authentication is required",
    )
}
fn forbidden() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "forbidden",
        "Owner permission is required",
    )
}
fn unsupported() -> ApiError {
    ApiError(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unsupported_provider",
        "Capture is unavailable for this provider",
    )
}

async fn unknown() -> ApiError {
    ApiError(
        StatusCode::NOT_FOUND,
        "not_found",
        "Credential route not found",
    )
}

async fn list(State(state): State<HttpState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.store().await?.list().await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput<'a> {
    provider: Provider,
    kind: String,
    #[serde(borrow)]
    payload: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceInput<'a> {
    expected_version: i32,
    #[serde(borrow)]
    payload: &'a RawValue,
}

fn request_json<'a, T: Deserialize<'a>>(headers: &HeaderMap, bytes: &'a [u8]) -> ApiResult<T> {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
        });
    if !is_json {
        return Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "invalid_content_type",
            "An application/json request is required",
        ));
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Invalid.into())
}

fn body(bytes: std::result::Result<Bytes, BytesRejection>) -> ApiResult<Zeroizing<Vec<u8>>> {
    bytes
        .map(|bytes| Zeroizing::new(bytes.to_vec()))
        .map_err(|error| {
            ApiError(
                error.status(),
                "invalid_body",
                "Invalid credential request body",
            )
        })
}

async fn create(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    headers: HeaderMap,
    bytes: std::result::Result<Bytes, BytesRejection>,
) -> ApiResult<impl IntoResponse> {
    let bytes = body(bytes)?;
    let input: CreateInput<'_> = request_json(&headers, &bytes)?;
    if !input.provider.supports_manual_entry(&input.kind) {
        return Err(Error::Invalid.into());
    }
    let payload =
        Payload::parse_for_kind(input.provider, &input.kind, input.payload.get().as_bytes())?;
    let store = state.store().await?;
    let check = state.verifier.verify(&payload).await?;
    Ok((
        StatusCode::CREATED,
        Json(store.create(&owner.actor, &payload, &check).await?),
    ))
}

async fn replace(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    Path(id): Path<String>,
    headers: HeaderMap,
    bytes: std::result::Result<Bytes, BytesRejection>,
) -> ApiResult<impl IntoResponse> {
    let bytes = body(bytes)?;
    let input: ReplaceInput<'_> = request_json(&headers, &bytes)?;
    if input.expected_version <= 0 {
        return Err(Error::Invalid.into());
    }
    let store = state.store().await?;
    let current = store.get(&id).await?;
    if current.current_version != Some(input.expected_version) {
        return Err(Error::Conflict.into());
    }
    let provider = Provider::parse(&current.provider)?;
    if !provider.supports_manual_entry(&current.kind) {
        return Err(Error::Invalid.into());
    }
    let payload = Payload::parse_for_kind(provider, &current.kind, input.payload.get().as_bytes())?;
    let checked = state.verifier.verify(&payload).await?;
    Ok(Json(
        store
            .replace(
                &owner.actor,
                &id,
                input.expected_version,
                &payload,
                &checked,
            )
            .await?,
    ))
}

async fn revoke(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.store().await?.revoke(&owner.actor, &id).await?))
}

async fn verify(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let store = state.store().await?;
    Ok(Json(
        store
            .verify_with_x(
                &owner.actor,
                &id,
                state.verifier.as_ref(),
                Some(state.x.as_ref().map_err(|error| *error)),
            )
            .await?,
    ))
}

async fn audit(
    State(state): State<HttpState>,
    filter: std::result::Result<Query<AuditFilter>, QueryRejection>,
) -> ApiResult<impl IntoResponse> {
    let Query(filter) = filter.map_err(|_| Error::Invalid)?;
    Ok(Json(state.store().await?.audit(filter).await?))
}

const OAUTH_TTL: Duration = Duration::from_secs(600);

fn oauth_redirect_uri(override_name: &str, callback_path: &str) -> ApiResult<String> {
    let configured = std::env::var(override_name).ok();
    let base = std::env::var("KIRZNER_PUBLIC_BASE_URL").ok();
    resolve_oauth_redirect(
        configured.as_deref(),
        base.as_deref(),
        override_name,
        callback_path,
    )
}

fn resolve_oauth_redirect(
    redirect_override: Option<&str>,
    public_base: Option<&str>,
    override_name: &str,
    callback_path: &str,
) -> ApiResult<String> {
    let value = redirect_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            public_base
                .filter(|value| !value.trim().is_empty())
                .map(|base| format!("{}{}", base.trim().trim_end_matches('/'), callback_path))
        });
    let Some(value) = value else {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "oauth_redirect_unconfigured",
            "Configure KIRZNER_PUBLIC_BASE_URL or the provider redirect URI environment variable before using OAuth",
        ));
    };
    let parsed = Url::parse(&value).map_err(|_| oauth_redirect_invalid(override_name))?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != callback_path
    {
        return Err(oauth_redirect_invalid(override_name));
    }
    Ok(value)
}

fn validate_linkedin_redirect_uri(stored: &str, configured: &str) -> Result<()> {
    if stored.trim() == configured.trim() {
        return Ok(());
    }
    Err(Error::LinkedInRedirectMismatch)
}

fn oauth_redirect_invalid(override_name: &str) -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "oauth_redirect_invalid",
        if override_name == "KIRZNER_X_REDIRECT_URI" {
            "Set KIRZNER_X_REDIRECT_URI to an absolute HTTPS callback URL or configure an HTTPS KIRZNER_PUBLIC_BASE_URL"
        } else {
            "Set KIRZNER_LINKEDIN_REDIRECT_URI to an absolute HTTPS callback URL or configure an HTTPS KIRZNER_PUBLIC_BASE_URL"
        },
    )
}

#[cfg(test)]
mod oauth_redirect_tests {
    use super::*;

    #[test]
    fn redirect_override_takes_precedence() {
        assert_eq!(
            resolve_oauth_redirect(
                Some("https://oauth.example/callback"),
                Some("https://base.example"),
                "KIRZNER_X_REDIRECT_URI",
                "/callback",
            )
            .unwrap(),
            "https://oauth.example/callback"
        );
    }

    #[test]
    fn public_base_derives_callback_with_or_without_trailing_slash() {
        for base in ["https://kirzner.example", "https://kirzner.example/"] {
            assert_eq!(
                resolve_oauth_redirect(None, Some(base), "KIRZNER_X_REDIRECT_URI", "/callback")
                    .unwrap(),
                "https://kirzner.example/callback"
            );
        }
    }

    #[test]
    fn missing_or_whitespace_configuration_fails_closed() {
        for base in [None, Some(" \t ")] {
            let error = resolve_oauth_redirect(None, base, "KIRZNER_X_REDIRECT_URI", "/callback")
                .unwrap_err();
            assert_eq!(error.1, "oauth_redirect_unconfigured");
            assert!(error.2.contains("KIRZNER_PUBLIC_BASE_URL"));
        }
    }

    #[test]
    fn whitespace_override_falls_back_to_public_base() {
        assert_eq!(
            resolve_oauth_redirect(
                Some(" \t "),
                Some("https://kirzner.example/"),
                "KIRZNER_X_REDIRECT_URI",
                "/callback",
            )
            .unwrap(),
            "https://kirzner.example/callback"
        );
    }

    #[test]
    fn padded_oauth_environment_values_are_trimmed_and_blank_values_fail_closed() {
        for (name, path) in [
            (
                "KIRZNER_X_REDIRECT_URI",
                "/api/credentials/oauth/x/callback",
            ),
            (
                "KIRZNER_LINKEDIN_REDIRECT_URI",
                "/api/credentials/oauth/linkedin/callback",
            ),
        ] {
            let expected = format!("https://oauth.example{path}");
            assert_eq!(
                resolve_oauth_redirect(Some(&format!(" {expected} \t")), None, name, path).unwrap(),
                expected
            );
            assert_eq!(
                resolve_oauth_redirect(Some(" \t "), Some(" https://base.example/ "), name, path)
                    .unwrap(),
                format!("https://base.example{path}")
            );
            assert_eq!(
                resolve_oauth_redirect(None, Some(" \t "), name, path)
                    .unwrap_err()
                    .1,
                "oauth_redirect_unconfigured"
            );
        }
        assert_eq!(
            resolve_oauth_redirect(
                None,
                Some(" https://base.example/ "),
                "KIRZNER_PUBLIC_BASE_URL",
                "/callback"
            )
            .unwrap(),
            "https://base.example/callback"
        );
    }

    #[test]
    fn rejects_http_redirects_cleanly() {
        for (override_uri, public_base) in [
            (Some("http://oauth.example/callback"), None),
            (None, Some("http://base.example")),
        ] {
            let error = resolve_oauth_redirect(
                override_uri,
                public_base,
                "KIRZNER_X_REDIRECT_URI",
                "/callback",
            )
            .unwrap_err();
            assert_eq!(error.1, "oauth_redirect_invalid");
            assert!(error.2.contains("HTTPS"));
        }
    }

    #[test]
    fn rejects_wrong_path_or_query_in_base_and_override() {
        for (override_uri, base) in [
            (Some("https://oauth.example/wrong"), None),
            (Some("https://oauth.example/callback?state=x"), None),
            (None, Some("https://base.example/wrong")),
            (None, Some("https://base.example?state=x")),
        ] {
            assert_eq!(
                resolve_oauth_redirect(override_uri, base, "KIRZNER_X_REDIRECT_URI", "/callback")
                    .unwrap_err()
                    .1,
                "oauth_redirect_invalid"
            );
        }
    }

    #[test]
    fn linked_in_stored_redirect_must_match_resolved_uri() {
        assert!(
            validate_linkedin_redirect_uri(
                " https://kirzner.example/callback ",
                "https://kirzner.example/callback"
            )
            .is_ok()
        );
        let error = validate_linkedin_redirect_uri(
            "https://old.example/callback",
            "https://kirzner.example/callback",
        )
        .map_err(ApiError::from)
        .unwrap_err();
        assert_eq!(error.1, "linkedin_redirect_mismatch");
        assert!(error.2.contains("KIRZNER_LINKEDIN_REDIRECT_URI"));
        assert!(error.2.contains("KIRZNER_PUBLIC_BASE_URL"));
    }
}

const LINKEDIN_BROWSER: OAuthBrowser = OAuthBrowser {
    cookie: "kirzner_oauth_bind",
    path: "/api/credentials/oauth/linkedin/callback",
    invalid_state: ApiError(
        StatusCode::BAD_REQUEST,
        "invalid_linkedin_state",
        "LinkedIn authorization expired or could not be authenticated",
    ),
};
const X_BROWSER: OAuthBrowser = OAuthBrowser {
    cookie: "kirzner_x_oauth_bind",
    path: "/api/credentials/oauth/x/callback",
    invalid_state: ApiError(
        StatusCode::BAD_REQUEST,
        "invalid_x_state",
        "X authorization expired or could not be authenticated",
    ),
};

struct PendingOAuth<T> {
    actor: Actor,
    app_id: String,
    app_version: i32,
    expires: Instant,
    session_bind_hash: [u8; 32],
    proof: T,
}

struct OAuthStates<T>(Mutex<HashMap<String, PendingOAuth<T>>>);

impl<T> Default for OAuthStates<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> OAuthStates<T> {
    fn start(
        &self,
        actor: Actor,
        app_id: String,
        app_version: i32,
        proof: T,
        now: Instant,
    ) -> Result<(String, Zeroizing<String>)> {
        let token = URL_SAFE_NO_PAD.encode(random::<32>()?);
        let session_bind = Zeroizing::new(URL_SAFE_NO_PAD.encode(random::<32>()?));
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        pending.retain(|_, state| state.expires > now);
        pending.insert(
            token.clone(),
            PendingOAuth {
                actor,
                app_id,
                app_version,
                expires: now + OAUTH_TTL,
                session_bind_hash: Sha256::digest(session_bind.as_bytes()).into(),
                proof,
            },
        );
        Ok((token, session_bind))
    }

    fn consume(
        &self,
        browser: &OAuthBrowser,
        token: &str,
        headers: &HeaderMap,
        now: Instant,
    ) -> ApiResult<PendingOAuth<T>> {
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        pending.retain(|_, state| state.expires > now);
        let state = pending.get(token).ok_or(browser.invalid_state)?;
        if !browser.binding(headers).is_some_and(|binding| {
            let digest: [u8; 32] = Sha256::digest(binding.as_bytes()).into();
            bool::from(state.session_bind_hash.ct_eq(&digest))
        }) {
            return Err(forbidden());
        }
        Ok(pending
            .remove(token)
            .expect("state was checked under the same lock"))
    }
}

struct OAuthBrowser {
    cookie: &'static str,
    path: &'static str,
    invalid_state: ApiError,
}

impl OAuthBrowser {
    fn cookie(&self, value: &str, max_age: u64, secure: bool) -> header::HeaderValue {
        let secure = if secure { "; Secure" } else { "" };
        header::HeaderValue::from_str(&format!(
            "{}={value}; HttpOnly; SameSite=Lax; Path={}; Max-Age={max_age}{secure}",
            self.cookie, self.path,
        ))
        .expect("cookie values are base64url or empty")
    }

    fn binding<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        let mut matches = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|cookie| cookie.trim().split_once('='))
            .filter_map(|(name, value)| (name == self.cookie).then_some(value));
        let binding = matches.next()?;
        matches.next().is_none().then_some(binding)
    }

    fn started(&self, url: Url, session_bind: &str, redirect_uri: &str) -> Response {
        let expires_at = timestamp(OffsetDateTime::now_utc() + OAUTH_TTL);
        let mut response = Json(json!({ "authorize_url": url.as_str(), "expires_at": expires_at }))
            .into_response();
        response.headers_mut().insert(
            header::SET_COOKIE,
            self.cookie(
                session_bind,
                OAUTH_TTL.as_secs(),
                redirect_uri.starts_with("https://"),
            ),
        );
        response
    }

    fn finished(&self, result: ApiResult<()>, secure: bool) -> Response {
        let mut response = match result {
            Ok(()) => Json(json!({ "status": "connected" })).into_response(),
            Err(error) => error.into_response(),
        };
        response
            .headers_mut()
            .insert(header::SET_COOKIE, self.cookie("", 0, secure));
        response
    }
}

async fn linkedin_start(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
) -> ApiResult<Response> {
    let redirect_uri = oauth_redirect_uri("KIRZNER_LINKEDIN_REDIRECT_URI", REDIRECT_PATH)?;
    let linkedin = state.linkedin.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let app = store.linkedin_app().await?;
    let version = app.current_version.ok_or(Error::Unavailable)?;
    let (url, session_bind) = store
        .use_linkedin_app(
            &owner.actor,
            &app.id,
            version,
            async |client_id, _, stored_redirect_uri| {
                validate_linkedin_redirect_uri(stored_redirect_uri, &redirect_uri)?;
                let (token, session_bind) = state.linkedin_states.start(
                    owner.actor.clone(),
                    app.id.clone(),
                    version,
                    (),
                    Instant::now(),
                )?;
                Ok((
                    linkedin.authorize_url(client_id, &redirect_uri, &token),
                    session_bind,
                ))
            },
        )
        .await?;
    Ok(LINKEDIN_BROWSER.started(url, &session_bind, &redirect_uri))
}

#[derive(Deserialize)]
struct OAuthCallback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

async fn linkedin_callback(
    State(state): State<HttpState>,
    headers: HeaderMap,
    query: std::result::Result<Query<OAuthCallback>, QueryRejection>,
) -> ApiResult<Response> {
    let redirect_uri = oauth_redirect_uri("KIRZNER_LINKEDIN_REDIRECT_URI", REDIRECT_PATH)?;
    let Query(input) = query.map_err(|_| Error::Invalid)?;
    let pending =
        state
            .linkedin_states
            .consume(&LINKEDIN_BROWSER, &input.state, &headers, Instant::now())?;
    Ok(LINKEDIN_BROWSER.finished(
        finish_linkedin_callback(&state, input, pending, &redirect_uri).await,
        redirect_uri.starts_with("https://"),
    ))
}

async fn finish_linkedin_callback(
    state: &HttpState,
    input: OAuthCallback,
    pending: PendingOAuth<()>,
    redirect_uri: &str,
) -> ApiResult<()> {
    let code = input.code()?;
    let linkedin = state.linkedin.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let (payload, verified) = store
        .use_linkedin_app(
            &pending.actor,
            &pending.app_id,
            pending.app_version,
            async |client_id, client_secret, stored_redirect_uri| {
                validate_linkedin_redirect_uri(stored_redirect_uri, redirect_uri)?;
                let (payload, sub) = linkedin
                    .exchange(client_id, client_secret, redirect_uri, &code)
                    .await?;
                let verified = linkedin_member_check(&payload, sub)?;
                if verified
                    .identity
                    .display_label(&payload)?
                    .contains(client_secret)
                {
                    return Err(Error::ProviderUnavailable);
                }
                Ok((payload, verified))
            },
        )
        .await?;
    store
        .save_linkedin(&pending.actor, &payload, &verified)
        .await?;
    Ok(())
}

impl OAuthCallback {
    fn code(self) -> Result<Zeroizing<String>> {
        self.code
            .filter(|code| !code.is_empty() && self.error.is_none())
            .map(Zeroizing::new)
            .ok_or(Error::Invalid)
    }
}

async fn x_start(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
) -> ApiResult<Response> {
    let redirect_uri = oauth_redirect_uri("KIRZNER_X_REDIRECT_URI", x::REDIRECT_PATH)?;
    let x = state.x.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let app = store.x_app().await?;
    let version = app.current_version.ok_or(Error::Unavailable)?;
    let (url, session_bind) = store
        .use_x_app(&owner.actor, &app.id, version, async |app_payload| {
            let Payload::XApp {
                client_id,
                client_secret,
            } = app_payload
            else {
                return Err(Error::Target);
            };
            if client_id.contains(client_secret.as_str()) {
                return Err(Error::Invalid);
            }
            let proof = Zeroizing::new(URL_SAFE_NO_PAD.encode(random::<32>()?));
            let challenge = x::pkce_challenge(&proof);
            let (token, binding) = state.x_states.start(
                owner.actor.clone(),
                app.id.clone(),
                version,
                proof,
                Instant::now(),
            )?;
            Ok((
                x.authorize_url(client_id, &token, &challenge, &redirect_uri),
                binding,
            ))
        })
        .await?;
    Ok(X_BROWSER.started(url, &session_bind, &redirect_uri))
}

async fn x_callback(
    State(state): State<HttpState>,
    headers: HeaderMap,
    query: std::result::Result<Query<OAuthCallback>, QueryRejection>,
) -> ApiResult<Response> {
    let redirect_uri = oauth_redirect_uri("KIRZNER_X_REDIRECT_URI", x::REDIRECT_PATH)?;
    let Query(input) = query.map_err(|_| Error::Invalid)?;
    let pending = state
        .x_states
        .consume(&X_BROWSER, &input.state, &headers, Instant::now())?;
    Ok(X_BROWSER.finished(
        finish_x_callback(&state, input, pending, &redirect_uri).await,
        redirect_uri.starts_with("https://"),
    ))
}

async fn finish_x_callback(
    state: &HttpState,
    input: OAuthCallback,
    pending: PendingOAuth<Zeroizing<String>>,
    redirect_uri: &str,
) -> ApiResult<()> {
    let code = input.code()?;
    let x = state.x.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let payload = store
        .use_x_app(
            &pending.actor,
            &pending.app_id,
            pending.app_version,
            async |app| x.exchange(app, &code, &pending.proof, redirect_uri).await,
        )
        .await?;
    store
        .save_x_member(
            &pending.actor,
            &payload,
            &pending.app_id,
            pending.app_version,
        )
        .await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "intent", deny_unknown_fields)]
enum CaptureIntent {
    Create,
    Rotate {
        credential_id: String,
        expected_version: i32,
    },
}

#[derive(Deserialize)]
struct CaptureStart {
    provider: String,
    #[serde(flatten)]
    intent: CaptureIntent,
}

#[derive(Deserialize)]
struct CaptureStateInput {
    state: String,
}

struct PendingCapture {
    session_id: String,
    actor_id: String,
    expires: Instant,
    // The future OAuth connector retains this verifier and sends only its S256 challenge.
    _code_verifier: Zeroizing<String>,
    _intent: CaptureIntent,
}

#[derive(Default)]
struct Captures(Mutex<HashMap<String, PendingCapture>>);

impl Captures {
    fn start(&self, session: &OwnerSession, intent: CaptureIntent, now: Instant) -> Result<String> {
        let state = URL_SAFE_NO_PAD.encode(random::<32>()?);
        let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(random::<32>()?));
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        pending.retain(|_, capture| capture.expires > now);
        pending.insert(
            state.clone(),
            PendingCapture {
                session_id: session.session_id.clone(),
                actor_id: session.actor.id.clone(),
                expires: now + Duration::from_secs(600),
                _code_verifier: verifier,
                _intent: intent,
            },
        );
        Ok(state)
    }

    fn consume(
        &self,
        session: &OwnerSession,
        state: &str,
        now: Instant,
    ) -> ApiResult<PendingCapture> {
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        pending.retain(|_, capture| capture.expires > now);
        let capture = pending.get(state).filter(|capture| {
            capture.session_id == session.session_id && capture.actor_id == session.actor.id
        });
        if capture.is_none() {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "invalid_capture_state",
                "Capture expired or could not be authenticated",
            ));
        }
        Ok(pending
            .remove(state)
            .expect("capture was checked under the same lock"))
    }
}

async fn capture_start(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    headers: HeaderMap,
    bytes: std::result::Result<Bytes, BytesRejection>,
) -> ApiResult<Response> {
    let session = owner.session.as_ref().ok_or(forbidden())?;
    let bytes = body(bytes)?;
    let input: CaptureStart = request_json(&headers, &bytes)?;
    if let CaptureIntent::Rotate {
        credential_id,
        expected_version,
    } = &input.intent
        && (!super::crypto::valid_id(credential_id) || *expected_version <= 0)
    {
        return Err(Error::Invalid.into());
    }
    // All v1 providers use manual entry. A future OAuth adapter enables this branch.
    if !supports_oauth(&input.provider) {
        return Err(unsupported());
    }
    let state = state
        .captures
        .start(session, input.intent, Instant::now())?;
    Ok(Json(json!({ "capture_id": state, "next_step": "authorize" })).into_response())
}

fn supports_oauth(_provider: &str) -> bool {
    false
}

async fn capture_callback(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    query: std::result::Result<Query<CaptureStateInput>, QueryRejection>,
) -> ApiResult<Response> {
    let Query(input) = query.map_err(|_| Error::Invalid)?;
    complete_capture(&state, &owner, &input.state)
}

async fn capture_complete(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
    headers: HeaderMap,
    bytes: std::result::Result<Bytes, BytesRejection>,
) -> ApiResult<Response> {
    let bytes = body(bytes)?;
    let input: CaptureStateInput = request_json(&headers, &bytes)?;
    complete_capture(&state, &owner, &input.state)
}

fn complete_capture(state: &HttpState, owner: &Owner, token: &str) -> ApiResult<Response> {
    let session = owner.session.as_ref().ok_or(forbidden())?;
    state.captures.consume(session, token, Instant::now())?;
    Err(unsupported())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linkedin_state_is_random_single_use_and_expires() {
        let states = OAuthStates::default();
        let now = Instant::now();
        let owner = Actor::owner("owner").unwrap();
        let (token, binding) = states
            .start(owner.clone(), "app-id".into(), 2, (), now)
            .unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&token).unwrap().len(), 32);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(binding.as_bytes()).unwrap().len(),
            32
        );
        assert_ne!(token, *binding);
        let headers_for = |value| {
            let mut headers = HeaderMap::new();
            headers.insert(header::COOKIE, LINKEDIN_BROWSER.cookie(value, 600, true));
            headers
        };
        let headers = headers_for(&binding);
        assert!(
            states
                .consume(
                    &LINKEDIN_BROWSER,
                    &token,
                    &headers_for("unrelated-binding"),
                    now
                )
                .is_err()
        );
        let pending = states
            .consume(&LINKEDIN_BROWSER, &token, &headers, now)
            .ok()
            .unwrap();
        assert_eq!(pending.actor.id, "owner");
        assert_eq!(pending.app_version, 2);
        assert!(
            states
                .consume(&LINKEDIN_BROWSER, &token, &headers, now)
                .is_err()
        );
        let (token, binding) = states.start(owner, "app-id".into(), 2, (), now).unwrap();
        assert!(
            states
                .consume(
                    &LINKEDIN_BROWSER,
                    &token,
                    &headers_for(&binding),
                    now + OAUTH_TTL
                )
                .is_err()
        );
    }

    #[test]
    fn capture_state_is_bound_to_session_and_actor_expires_and_is_consumed_once() {
        let captures = Captures::default();
        let now = Instant::now();
        let first = OwnerSession::new("owner", "session-one".into(), "csrf".into()).unwrap();
        let second = OwnerSession::new("owner", "session-two".into(), "csrf".into()).unwrap();
        let other = OwnerSession::new("other", "session-one".into(), "csrf".into()).unwrap();
        let state = captures.start(&first, CaptureIntent::Create, now).unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&state).unwrap().len(), 32);
        assert!(captures.consume(&second, &state, now).is_err());
        assert!(captures.consume(&other, &state, now).is_err());
        assert!(captures.consume(&first, &state, now).is_ok());
        assert!(captures.consume(&first, &state, now).is_err());
        let state = captures.start(&first, CaptureIntent::Create, now).unwrap();
        assert!(
            captures
                .consume(&first, &state, now + Duration::from_secs(600))
                .is_err()
        );
    }
}

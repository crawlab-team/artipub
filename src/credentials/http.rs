use super::{
    Actor, AuditFilter, Database, Error, Payload, Provider, Result, Store,
    crypto::{Keys, random},
    providers::{LiveVerifier, Verifier, linkedin_member_check},
    timestamp,
};
use crate::linkedin::{LinkedIn, REDIRECT_URI};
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
    linkedin_states: Arc<LinkedInStates>,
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

#[derive(Clone, Copy)]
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
    })
}

/// Build the credential routes with an explicit store and read-only verifier.
pub fn router(database: Database, store: Store, verifier: Arc<dyn Verifier>) -> Router {
    configured_router(database, store, verifier, LinkedIn::live())
}

/// Supply an explicit LinkedIn client for a configured credential router.
pub fn router_with_linkedin(
    database: Database,
    store: Store,
    verifier: Arc<dyn Verifier>,
    linkedin: LinkedIn,
) -> Router {
    configured_router(database, store, verifier, Ok(linkedin))
}

fn configured_router(
    database: Database,
    store: Store,
    verifier: Arc<dyn Verifier>,
    linkedin: Result<LinkedIn>,
) -> Router {
    routes(HttpState {
        database,
        keys: KeySource::Configured(store),
        verifier,
        captures: Arc::default(),
        linkedin,
        linkedin_states: Arc::default(),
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
    let oauth_callback = path == "/oauth/linkedin/callback" && request.method() == Method::GET;
    let oauth_start = path == "/oauth/linkedin/start";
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
    if input.provider == Provider::LinkedIn || input.provider.kind() != input.kind {
        return Err(Error::Invalid.into());
    }
    let payload = Payload::parse(input.provider, input.payload.get().as_bytes())?;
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
    if current.provider == Provider::LinkedIn.as_str() {
        return Err(Error::Invalid.into());
    }
    let payload = Payload::parse(
        Provider::parse(&current.provider)?,
        input.payload.get().as_bytes(),
    )?;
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
            .verify(&owner.actor, &id, state.verifier.as_ref())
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

const LINKEDIN_TTL: Duration = Duration::from_secs(600);
const LINKEDIN_BIND_COOKIE: &str = "kirzner_oauth_bind";

struct PendingLinkedIn {
    actor: Actor,
    app_id: String,
    app_version: i32,
    expires: Instant,
    session_bind_hash: [u8; 32],
}

#[derive(Default)]
struct LinkedInStates(Mutex<HashMap<String, PendingLinkedIn>>);

impl LinkedInStates {
    fn start(
        &self,
        actor: Actor,
        app_id: String,
        app_version: i32,
        now: Instant,
    ) -> Result<(String, Zeroizing<String>)> {
        let token = URL_SAFE_NO_PAD.encode(random::<32>()?);
        let session_bind = Zeroizing::new(URL_SAFE_NO_PAD.encode(random::<32>()?));
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        pending.retain(|_, state| state.expires > now);
        pending.insert(
            token.clone(),
            PendingLinkedIn {
                actor,
                app_id,
                app_version,
                expires: now + LINKEDIN_TTL,
                session_bind_hash: Sha256::digest(session_bind.as_bytes()).into(),
            },
        );
        Ok((token, session_bind))
    }

    fn consume(
        &self,
        token: &str,
        session_bind: Option<&str>,
        now: Instant,
    ) -> ApiResult<PendingLinkedIn> {
        let mut pending = self.0.lock().map_err(|_| Error::Database)?;
        let state = pending
            .get(token)
            .filter(|state| state.expires > now)
            .ok_or(ApiError(
                StatusCode::BAD_REQUEST,
                "invalid_linkedin_state",
                "LinkedIn authorization expired or could not be authenticated",
            ))?;
        if !session_bind.is_some_and(|binding| {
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

fn linkedin_bind_cookie(value: &str, max_age: u64) -> header::HeaderValue {
    let secure = if REDIRECT_URI.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    header::HeaderValue::from_str(&format!(
        "{LINKEDIN_BIND_COOKIE}={value}; HttpOnly; SameSite=Lax; Path=/api/credentials/oauth/linkedin/callback; Max-Age={max_age}{secure}"
    )).expect("cookie values are base64url or empty")
}

fn linkedin_browser_binding(headers: &HeaderMap) -> Option<&str> {
    let mut matches = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .filter_map(|(name, value)| (name == LINKEDIN_BIND_COOKIE).then_some(value));
    let binding = matches.next()?;
    matches.next().is_none().then_some(binding)
}

async fn linkedin_start(
    State(state): State<HttpState>,
    Extension(owner): Extension<Owner>,
) -> ApiResult<Response> {
    let linkedin = state.linkedin.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let app = store.linkedin_app().await?;
    let version = app.current_version.ok_or(Error::Unavailable)?;
    let (url, session_bind) = store
        .use_linkedin_app(
            &owner.actor,
            &app.id,
            version,
            async |client_id, _, redirect_uri| {
                let (token, session_bind) = state.linkedin_states.start(
                    owner.actor.clone(),
                    app.id.clone(),
                    version,
                    Instant::now(),
                )?;
                Ok((
                    linkedin.authorize_url(client_id, redirect_uri, &token),
                    session_bind,
                ))
            },
        )
        .await?;
    let expires_at = timestamp(OffsetDateTime::now_utc() + LINKEDIN_TTL);
    let mut response =
        Json(json!({ "authorize_url": url.as_str(), "expires_at": expires_at })).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        linkedin_bind_cookie(&session_bind, LINKEDIN_TTL.as_secs()),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct LinkedInCallback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

async fn linkedin_callback(
    State(state): State<HttpState>,
    headers: HeaderMap,
    query: std::result::Result<Query<LinkedInCallback>, QueryRejection>,
) -> ApiResult<Response> {
    let Query(input) = query.map_err(|_| Error::Invalid)?;
    let pending = state.linkedin_states.consume(
        &input.state,
        linkedin_browser_binding(&headers),
        Instant::now(),
    )?;
    let mut response = match finish_linkedin_callback(&state, input, pending).await {
        Ok(()) => Json(json!({ "status": "connected" })).into_response(),
        Err(error) => error.into_response(),
    };
    response
        .headers_mut()
        .insert(header::SET_COOKIE, linkedin_bind_cookie("", 0));
    Ok(response)
}

async fn finish_linkedin_callback(
    state: &HttpState,
    input: LinkedInCallback,
    pending: PendingLinkedIn,
) -> ApiResult<()> {
    let code = input
        .code
        .filter(|code| !code.is_empty() && input.error.is_none())
        .ok_or(Error::Invalid)?;
    let code = Zeroizing::new(code);
    let linkedin = state.linkedin.as_ref().map_err(|error| *error)?;
    let store = state.store().await?;
    let (payload, verified) = store
        .use_linkedin_app(
            &pending.actor,
            &pending.app_id,
            pending.app_version,
            async |client_id, client_secret, redirect_uri| {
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
        let states = LinkedInStates::default();
        let now = Instant::now();
        let owner = Actor::owner("owner").unwrap();
        let (token, binding) = states
            .start(owner.clone(), "app-id".into(), 2, now)
            .unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&token).unwrap().len(), 32);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(binding.as_bytes()).unwrap().len(),
            32
        );
        assert_ne!(token, *binding);
        assert!(
            states
                .consume(&token, Some("unrelated-binding"), now)
                .is_err()
        );
        let pending = states.consume(&token, Some(&binding), now).ok().unwrap();
        assert_eq!(pending.actor.id, "owner");
        assert_eq!(pending.app_version, 2);
        assert!(states.consume(&token, Some(&binding), now).is_err());
        let (token, binding) = states.start(owner, "app-id".into(), 2, now).unwrap();
        assert!(
            states
                .consume(&token, Some(&binding), now + LINKEDIN_TTL)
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

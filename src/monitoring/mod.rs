mod collect;
mod store;

pub use collect::{Collection, Collector, Platforms};
pub use store::MonitoringStore;

use crate::{AppState, credentials::auth::Scope};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use std::sync::Arc;

pub(crate) async fn summary(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let database = state.store.credential_database();
    let status = match database.authenticate(&headers).await {
        Ok(Some(principal)) if matches!(principal.scope(), Scope::Monitoring | Scope::Owner) => {
            return match state.store.monitoring_store().summary().await {
                Ok(summary) => Json(summary).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            };
        }
        Ok(Some(_)) => StatusCode::FORBIDDEN,
        Ok(None) => StatusCode::UNAUTHORIZED,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    status.into_response()
}

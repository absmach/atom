//! Custom API endpoints: managing them, not calling them (that is
//! `/api/custom/*`).

use axum::{extract::State, http::StatusCode};
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    api_endpoints::service::{self, EndpointChanges, EndpointQuery, NewEndpoint, Page},
    auth::AuthContext,
    error::AppError,
    models::api_endpoint::{ApiEndpoint, ApiEndpointExecutionList, ApiEndpointList},
    state::AppState,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// `GET /api-endpoints`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<EndpointQuery>,
) -> Answer<ApiEndpointList> {
    service::list(&state, &auth, query).await.map(axum::Json)
}

/// `POST /api-endpoints`
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<NewEndpoint>,
) -> Result<(StatusCode, axum::Json<ApiEndpoint>), AppError> {
    let endpoint = service::create(&state, &auth, input).await?;
    Ok((StatusCode::CREATED, axum::Json(endpoint)))
}

/// `GET /api-endpoints/:id`
pub async fn get(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<ApiEndpoint> {
    service::get(&state, &auth, id).await.map(axum::Json)
}

/// `PATCH /api-endpoints/:id`
pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(changes): Json<EndpointChanges>,
) -> Answer<ApiEndpoint> {
    service::update(&state, &auth, id, changes)
        .await
        .map(axum::Json)
}

/// `GET /api-endpoints/:id/executions`
pub async fn executions(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Query(page): Query<Page>,
) -> Answer<ApiEndpointExecutionList> {
    service::executions(&state, &auth, id, page)
        .await
        .map(axum::Json)
}

/// `POST /api-endpoints/:id/enable`
pub async fn enable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<ApiEndpoint> {
    service::enable(&state, &auth, id).await.map(axum::Json)
}

/// `POST /api-endpoints/:id/disable`
pub async fn disable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<ApiEndpoint> {
    service::disable(&state, &auth, id).await.map(axum::Json)
}

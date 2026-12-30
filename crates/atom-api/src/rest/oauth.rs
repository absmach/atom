//! The apps that may ask people for access, for who runs the platform.

use axum::{extract::State, http::StatusCode};
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{auth::AuthContext, error::AppError, state::AppState};
use atom_domain::oauth::clients::{
    self, ClientChange, ClientList, ClientSummary, ListClients, NewClient, RegisteredClient,
};

/// `GET /oauth-clients`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(page): Query<ListClients>,
) -> Result<axum::Json<ClientList>, AppError> {
    clients::list(&state, &auth, page).await.map(axum::Json)
}

/// `POST /oauth-clients`
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<NewClient>,
) -> Result<(StatusCode, axum::Json<RegisteredClient>), AppError> {
    let made = clients::create(&state, &auth, input).await?;
    Ok((StatusCode::CREATED, axum::Json(made)))
}

/// `PATCH /oauth-clients/:id`
pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(change): Json<ClientChange>,
) -> Result<axum::Json<ClientSummary>, AppError> {
    clients::update(&state, &auth, id, change)
        .await
        .map(axum::Json)
}

/// `DELETE /oauth-clients/:id`
pub async fn delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    clients::delete(&state, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /oauth-clients/:id/secret`
pub async fn rotate_secret(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<axum::Json<RegisteredClient>, AppError> {
    clients::rotate_secret(&state, &auth, id)
        .await
        .map(axum::Json)
}

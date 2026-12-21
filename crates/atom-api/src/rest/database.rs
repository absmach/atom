//! HTTP extraction for the SQL console.
use super::Json;
use crate::{
    auth::AuthContext,
    database::{self, Answer, Query, Tables},
    error::AppError,
    state::AppState,
};
use axum::extract::State;

pub async fn tables(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<axum::Json<Tables>, AppError> {
    Ok(axum::Json(database::tables(&state, &auth).await?))
}

pub async fn query(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(q): Json<Query>,
) -> Result<axum::Json<Answer>, AppError> {
    Ok(axum::Json(database::query(&state, &auth, q).await?))
}

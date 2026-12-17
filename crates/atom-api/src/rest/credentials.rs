//! An entity's credentials, and access tokens.

use axum::{extract::State, http::StatusCode};
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    error::AppError,
    identity::credentials::{self, AccessTokenList, CredentialList},
    models::token::{
        AccessTokenQuery, AccessTokenResponse, AccessTokenScopes, CreateSharedKey, NewAccessToken,
        NewPassword, PasswordChange, SharedKeyResponse,
    },
    state::AppState,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// `GET /entities/:id/credentials`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
) -> Answer<CredentialList> {
    credentials::list(&state, &auth, entity_id)
        .await
        .map(axum::Json)
}

/// `DELETE /entities/:id/credentials/:credential_id`
pub async fn revoke(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((entity_id, credential_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AppError> {
    credentials::revoke_credential(&state, &auth, entity_id, credential_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /entities/:id/password`
pub async fn set_password(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(input): Json<NewPassword>,
) -> Result<StatusCode, AppError> {
    credentials::create_password(&state, &auth, entity_id, input).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /auth/password/change`
pub async fn change_password(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(change): Json<PasswordChange>,
) -> Result<StatusCode, AppError> {
    credentials::change_own_password(&state, &auth, change).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /entities/:id/shared-keys`
pub async fn create_shared_key(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(input): Json<CreateSharedKey>,
) -> Result<(StatusCode, axum::Json<SharedKeyResponse>), AppError> {
    let key = credentials::create_shared_key(&state, &auth, entity_id, input).await?;
    Ok((StatusCode::CREATED, axum::Json(key)))
}

/// `POST /entities/:id/shared-keys/:credential_id/reveal`
pub async fn reveal_shared_key(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((entity_id, credential_id)): Path<(Uuid, Uuid)>,
) -> Answer<SharedKeyResponse> {
    credentials::reveal_shared_key(&state, &auth, entity_id, credential_id)
        .await
        .map(axum::Json)
}

/// `GET /access-tokens`
pub async fn access_tokens(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<AccessTokenQuery>,
) -> Answer<AccessTokenList> {
    credentials::access_tokens(&state, &auth, query)
        .await
        .map(axum::Json)
}

/// `POST /access-tokens`
pub async fn create_access_token(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<NewAccessToken>,
) -> Result<(StatusCode, axum::Json<AccessTokenResponse>), AppError> {
    let token = credentials::create_access_token(&state, &auth, input).await?;
    Ok((StatusCode::CREATED, axum::Json(token)))
}

/// `PUT /access-tokens/:id/scopes`
pub async fn replace_scopes(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(credential_id): Path<Uuid>,
    Json(AccessTokenScopes { scopes }): Json<AccessTokenScopes>,
) -> Result<StatusCode, AppError> {
    credentials::replace_access_token_scopes(&state, &auth, credential_id, scopes).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /access-tokens/:id`
pub async fn revoke_access_token(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(credential_id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    credentials::revoke_access_token(&state, &auth, credential_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

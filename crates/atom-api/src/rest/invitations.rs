//! `/tenants/:id/invitations`, and `/invitations`: the caller's own.

use axum::{extract::State, http::StatusCode};
use serde::Serialize;
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    error::AppError,
    models::tenant::{
        CreateTenantInvitation, InvitationTokenRequest, ListTenantInvitations, TenantInvitation,
        TenantInvitationList,
    },
    state::AppState,
    tenants::service::invitations,
};

/// `GET /tenants/:id/invitations`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
    Query(params): Query<ListTenantInvitations>,
) -> Result<axum::Json<TenantInvitationList>, AppError> {
    let list = invitations::list(&state, &auth, tenant, params).await;
    list.map(axum::Json)
}

/// `GET /invitations`
pub async fn mine(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(params): Query<ListTenantInvitations>,
) -> Result<axum::Json<TenantInvitationList>, AppError> {
    let list = invitations::mine(&state, &auth, params).await;
    list.map(axum::Json)
}

/// `POST /tenants/:id/invitations`
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
    Json(input): Json<CreateTenantInvitation>,
) -> Result<(StatusCode, axum::Json<TenantInvitation>), AppError> {
    let invitation = invitations::create(&state, &auth, tenant, input).await?;
    Ok((StatusCode::CREATED, axum::Json(invitation)))
}

/// `DELETE /tenants/:id/invitations/:invitation_id`
pub async fn revoke(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((tenant, invitation)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AppError> {
    invitations::revoke(&state, &auth, tenant, invitation).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /tenants/:id/invitations/accept`
pub async fn accept(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    invitations::accept(&state, &auth, tenant).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /tenants/:id/invitations/reject`
pub async fn reject(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    invitations::reject(&state, &auth, tenant).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The tenant the caller joined.
#[derive(Serialize)]
pub struct Joined {
    tenant_id: Uuid,
}

/// `POST /invitations/accept`
pub async fn accept_token(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(InvitationTokenRequest { token }): Json<InvitationTokenRequest>,
) -> Result<axum::Json<Joined>, AppError> {
    let tenant_id = invitations::accept_token(&state, &auth, &token).await?;
    Ok(axum::Json(Joined { tenant_id }))
}

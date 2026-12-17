//! `/tenants`: tenants, and what may happen to one.

use axum::{extract::State, http::StatusCode};
use serde::Serialize;
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    error::AppError,
    models::{
        enums::TenantStatus,
        tenant::{CreateTenant, ListTenants, Tenant, TenantList, UpdateTenant},
    },
    state::AppState,
    tenants::service,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// `GET /tenants`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(params): Query<ListTenants>,
) -> Answer<TenantList> {
    service::list(&state, &auth, params).await.map(axum::Json)
}

/// `POST /tenants`
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<CreateTenant>,
) -> Result<(StatusCode, axum::Json<Tenant>), AppError> {
    let tenant = service::create(&state, &auth, input).await?;
    Ok((StatusCode::CREATED, axum::Json(tenant)))
}

/// `GET /tenants/:id`
pub async fn get(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Tenant> {
    service::get(&state, &auth, id).await.map(axum::Json)
}

/// `PATCH /tenants/:id`
pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateTenant>,
) -> Answer<Tenant> {
    let updated = service::update(&state, &auth, id, input).await;
    updated.map(axum::Json)
}

/// `DELETE /tenants/:id`
pub async fn delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    service::set_status(&state, &auth, id, TenantStatus::Deleted).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /tenants/:id/enable`
pub async fn enable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Tenant> {
    let changed = service::set_status(&state, &auth, id, TenantStatus::Active).await;
    changed.map(axum::Json)
}

/// `POST /tenants/:id/disable`
pub async fn disable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Tenant> {
    let changed = service::set_status(&state, &auth, id, TenantStatus::Inactive).await;
    changed.map(axum::Json)
}

/// `POST /tenants/:id/freeze`
pub async fn freeze(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Tenant> {
    let changed = service::set_status(&state, &auth, id, TenantStatus::Frozen).await;
    changed.map(axum::Json)
}

/// `POST /tenants/:id/restore`
pub async fn restore(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Tenant> {
    service::restore(&state, &auth, id).await.map(axum::Json)
}

/// `POST /tenants/:id/purge`
pub async fn purge(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    service::purge(&state, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The roles of the caller in a tenant, by name.
#[derive(Serialize)]
pub struct Roles {
    roles: Vec<String>,
}

/// `GET /tenants/:id/my-roles`
pub async fn my_roles(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Roles> {
    let roles = service::my_roles(&state, &auth, id).await?;
    Ok(axum::Json(Roles { roles }))
}

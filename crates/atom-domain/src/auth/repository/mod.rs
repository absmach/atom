//! Authentication state persistence. Verification, cache coordination and authorization gates remain shared.
mod postgres;
mod sqlite;
use super::{CredentialSnapshot, SessionEntityTenantSnapshot};
use crate::error::db_err;
use crate::{
    db::{on_db, on_pool, on_tx, Database, DbTransaction, IntoTarget},
    error::AppError,
    models::enums::{CredentialKind, CredentialStatus, EntityStatus, TenantStatus},
};
use chrono::Utc;
use uuid::Uuid;

pub(super) async fn check_access_token(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    auth: &super::AuthContext,
) -> Result<(), AppError> {
    let row: Option<ActiveToken> = on_tx!(tx, |conn| sqlx::query_as(
        "SELECT c.scoped, e.tenant_id, c.expires_at FROM credentials c
         JOIN entities e ON e.id = c.entity_id
         WHERE c.id = $1 AND c.entity_id = $2 AND c.kind = 'access_token'
           AND c.status = 'active' AND e.deleted_at IS NULL AND e.status = 'active'",
    )
    .bind(id)
    .bind(auth.entity_id)
    .fetch_optional(conn)
    .await)
    .map_err(crate::error::db_err)?;
    let Some((scoped, tenant, expires)) = row else {
        return Err(AppError::unauthorized("invalid api key"));
    };
    if scoped != auth.scoped
        || tenant != auth.tenant_id
        || expires.is_some_and(|exp| exp < Utc::now())
    {
        return Err(AppError::unauthorized("invalid api key"));
    }
    Ok(())
}

type ActiveToken = (bool, Option<Uuid>, Option<chrono::DateTime<Utc>>);

pub(super) async fn load_session_entity_tenant<'a>(
    executor: impl IntoTarget<'a>,
    session_id: Uuid,
    entity_id: Uuid,
) -> Result<SessionEntityTenantSnapshot, AppError> {
    let row =
        on_db!(executor, load_session_entity_tenant(session_id, entity_id)).map_err(|error| {
            match error {
                sqlx::Error::RowNotFound => AppError::unauthorized("session not found"),
                other => AppError::Database(other),
            }
        })?;
    Ok(SessionEntityTenantSnapshot {
        session_entity_id: entity_id,
        revoked_at: row.revoked_at,
        expires_at: row
            .expires_at
            .map_err(|_| AppError::unauthorized("corrupt session"))?,
        entity_tenant_id: row.entity_tenant_id,
        entity_status: row
            .entity_status
            .map_err(|_| AppError::unauthorized("corrupt entity"))?,
        tenant_status: row.tenant_status,
    })
}
pub(super) async fn load_credential_row(
    pool: &Database,
    cred_id: Uuid,
) -> Result<CredentialSnapshot, AppError> {
    let row = on_pool!(pool, load_credential_row(cred_id)).map_err(|error| match error {
        sqlx::Error::RowNotFound => AppError::unauthorized("api key not found"),
        other => AppError::Database(other),
    })?;
    Ok(CredentialSnapshot {
        entity_id: row.entity_id.map_err(crate::error::db_err)?,
        tenant_id: row.tenant_id,
        secret_hash: row.secret_hash,
        secret_lookup_hash: row.secret_lookup_hash,
        status: row.status.map_err(crate::error::db_err)?,
        expires_at: row.expires_at,
        scoped: row.scoped,
        entity_status: row
            .entity_status
            .map_err(|_| AppError::unauthorized("corrupt entity"))?,
        tenant_status: row.tenant_status,
    })
}
pub(super) async fn upgrade_verifier(
    pool: &Database,
    cred_id: Uuid,
    digest: &[u8],
) -> Result<(), AppError> {
    on_pool!(pool, |pool| {
        sqlx::query(
            "UPDATE credentials SET secret_lookup_hash = $1, secret_hash = NULL WHERE id = $2",
        )
        .bind(digest)
        .bind(cred_id)
        .execute(pool)
        .await
        .map_err(db_err)?;
        Ok(())
    })
}
pub(super) async fn touch_usage(pool: &Database, cred_id: Uuid) -> Result<(), AppError> {
    on_pool!(pool, touch_usage(cred_id))
}

// Decode errors remain attached to required fields until shared authentication
// mapping classifies them. Optional legacy fields retain their old defaults.
pub(super) struct SessionRow {
    revoked_at: Option<chrono::DateTime<Utc>>,
    expires_at: Result<chrono::DateTime<Utc>, sqlx::Error>,
    entity_tenant_id: Option<Uuid>,
    entity_status: Result<EntityStatus, sqlx::Error>,
    tenant_status: Option<TenantStatus>,
}
pub(super) struct CredentialRow {
    entity_id: Result<Uuid, sqlx::Error>,
    tenant_id: Option<Uuid>,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    status: Result<CredentialStatus, sqlx::Error>,
    expires_at: Option<chrono::DateTime<Utc>>,
    scoped: bool,
    entity_status: Result<EntityStatus, sqlx::Error>,
    tenant_status: Option<TenantStatus>,
}

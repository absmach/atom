//! Access-token storage operations. Secret generation, scope validation and ownership guards stay shared.
mod postgres;
mod sqlite;
use super::ListAccessTokens;
use crate::error::db_err;
use crate::models::enums::CredentialKind;
use crate::{
    db::{on_pool, on_tx, Database, DbTransaction},
    error::AppError,
    models::token::{AccessTokenScope, AccessTokenSummary},
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

/// One stored scope: its token, model, action, tenant and record.
type ScopeRow = (Uuid, String, String, Option<Uuid>, Option<Uuid>);

pub(super) struct NewToken {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub key_prefix: String,
    pub secret_hash: Option<String>,
    pub secret_lookup_hash: Option<Vec<u8>>,
    pub scoped: bool,
    pub expires_at: Option<DateTime<Utc>>,
    pub metadata: Value,
}

pub(super) async fn insert_token(
    tx: &mut DbTransaction<'_>,
    input: NewToken,
) -> Result<(), AppError> {
    on_tx!(tx, insert_token(input))
}

pub(super) async fn lock_active_token(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<Option<(bool, Option<String>)>, AppError> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as(&format!("SELECT scoped, managed_by FROM credentials WHERE id = $1 AND entity_id = $2 AND kind = 'access_token' AND status = 'active' {}", locking("FOR UPDATE")))
        .bind(cred_id).bind(entity_id).fetch_optional(conn).await.map_err(db_err)
    })
}

pub(super) async fn clear_scopes(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, |conn| {
        sqlx::query("DELETE FROM access_token_scopes WHERE credential_id = $1")
            .bind(cred_id)
            .execute(conn)
            .await
            .map_err(db_err)?;
        Ok(())
    })
}

/// The model, action and tenant of each of the credential's scopes.
pub(super) async fn scopes(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
) -> Result<Vec<(String, String, Option<Uuid>)>, AppError> {
    on_tx!(tx, |conn| sqlx::query_as(
        "SELECT model, action, tenant_id FROM access_token_scopes WHERE credential_id = $1"
    )
    .bind(cred_id)
    .fetch_all(conn)
    .await
    .map_err(db_err))
}

pub(super) async fn insert_scope(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
    scope: &AccessTokenScope,
) -> Result<(), AppError> {
    on_tx!(tx, |conn| {
        sqlx::query(
            "INSERT INTO access_token_scopes (credential_id, model, action, tenant_id, record_id)
         VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(cred_id)
        .bind(&scope.model)
        .bind(&scope.action)
        .bind(scope.tenant_id)
        .bind(scope.record_id)
        .execute(conn)
        .await
        .map_err(|error| {
            if crate::error::is_check_violation(&error)
                || crate::error::is_foreign_key_violation(&error)
            {
                AppError::bad_request("invalid access token scope")
            } else {
                AppError::Database(error)
            }
        })?;
        Ok(())
    })
}

pub(super) async fn lock_token_owner(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<Option<Option<String>>, AppError> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_scalar(&format!("SELECT managed_by FROM credentials WHERE id = $1 AND entity_id = $2 AND kind = 'access_token' {}", locking("FOR UPDATE")))
        .bind(cred_id).bind(entity_id).fetch_optional(conn).await.map_err(db_err)
    })
}

pub(super) async fn revoke(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, revoke(entity_id, cred_id))
}

pub(super) async fn list_access_tokens(
    pool: &Database,
    entity_id: Uuid,
    params: ListAccessTokens,
) -> Result<(Vec<AccessTokenSummary>, i64), AppError> {
    on_pool!(pool, list_access_tokens(entity_id, params))
}

pub(super) async fn access_token_owner(pool: &Database, cred_id: Uuid) -> Result<Uuid, AppError> {
    on_pool!(pool, |pool| sqlx::query_scalar(
        r#"SELECT entity_id FROM credentials WHERE id = $1 AND kind = $2"#
    )
    .bind(cred_id)
    .bind(CredentialKind::AccessToken)
    .fetch_optional(pool)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::not_found("access token not found")))
}

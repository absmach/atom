//! Native sqlite access-token storage.
use super::{ListAccessTokens, NewToken};
use crate::{
    error::{db_err, AppError},
    models::{
        enums::CredentialKind,
        token::{AccessTokenScope, AccessTokenSummary},
    },
};
use sqlx::{Row, SqliteConnection as Connection, SqlitePool as Database};
use uuid::Uuid;

pub(super) async fn insert_token(conn: &mut Connection, input: NewToken) -> Result<(), AppError> {
    sqlx::query("INSERT INTO credentials (id, entity_id, kind, identifier, secret_hash, secret_lookup_hash, scoped, expires_at, metadata)
        VALUES ($1, $2, 'access_token', $3, $4, $5, $6, $7, $8)")
        .bind(input.id).bind(input.entity_id).bind(input.key_prefix).bind(input.secret_hash)
        .bind(input.secret_lookup_hash).bind(input.scoped).bind(input.expires_at.map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))).bind(input.metadata.to_string())
        .execute(conn).await.map_err(db_err)?;
    Ok(())
}

pub(super) async fn lock_active_token(
    conn: &mut Connection,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<Option<(bool, Option<String>)>, AppError> {
    sqlx::query_as("SELECT scoped, managed_by FROM credentials WHERE id = $1 AND entity_id = $2 AND kind = 'access_token' AND status = 'active'")
        .bind(cred_id).bind(entity_id).fetch_optional(conn).await.map_err(db_err)
}

pub(super) async fn clear_scopes(conn: &mut Connection, cred_id: Uuid) -> Result<(), AppError> {
    sqlx::query("DELETE FROM access_token_scopes WHERE credential_id = $1")
        .bind(cred_id)
        .execute(conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn insert_scope(
    conn: &mut Connection,
    cred_id: Uuid,
    scope: &AccessTokenScope,
) -> Result<(), AppError> {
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
}

pub(super) async fn lock_token_owner(
    conn: &mut Connection,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<Option<Option<String>>, AppError> {
    sqlx::query_scalar("SELECT managed_by FROM credentials WHERE id = $1 AND entity_id = $2 AND kind = 'access_token'")
        .bind(cred_id).bind(entity_id).fetch_optional(conn).await.map_err(db_err)
}

pub(super) async fn revoke(
    conn: &mut Connection,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<(), AppError> {
    let result = sqlx::query("UPDATE credentials SET status = 'revoked',
        metadata = atom_json_merge(atom_json_remove(atom_json_remove(metadata, 'revoked_at'), 'revocation_reason'), json_object('revoked_at', now(), 'revocation_reason', 'manual'))
        WHERE id = $1 AND entity_id = $2 AND kind = 'access_token'")
        .bind(cred_id).bind(entity_id).execute(conn).await.map_err(db_err)?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("access token not found"));
    }
    Ok(())
}

pub(super) async fn list_access_tokens(
    pool: &Database,
    entity_id: Uuid,
    params: ListAccessTokens,
) -> Result<(Vec<AccessTokenSummary>, i64), AppError> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    // Config-managed tokens are surfaced with `managed_by='config'` so the
    // UI can flag them read-only; the mutation endpoints refuse to touch
    // them with 409 conflict.
    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM credentials
           WHERE entity_id = $1
             AND kind = $2
             AND ($3 IS NULL OR status = $3)"#,
    )
    .bind(entity_id)
    .bind(CredentialKind::AccessToken)
    .bind(params.status.clone())
    .fetch_one(pool)
    .await
    .map_err(db_err)?;

    let rows = sqlx::query(
        r#"SELECT id,
                  COALESCE(NULLIF(metadata->>'name', ''), identifier, 'Access token') AS name,
                  NULLIF(metadata->>'description', '') AS description,
                  identifier,
                  status,
                  scoped,
                  expires_at,
                  last_used_at,
                  created_at,
                  managed_by
           FROM credentials
           WHERE entity_id = $1
             AND kind = $2
             AND ($3 IS NULL OR status = $3)
           ORDER BY created_at DESC
           LIMIT $4 OFFSET $5"#,
    )
    .bind(entity_id)
    .bind(CredentialKind::AccessToken)
    .bind(params.status)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let credential_ids: Vec<Uuid> = rows
        .iter()
        .map(|row| row.try_get("id").map_err(db_err))
        .collect::<Result<Vec<_>, AppError>>()?;
    let mut scopes = load_access_token_scopes(pool, &credential_ids).await?;

    let items = rows
        .into_iter()
        .map(|row| {
            let credential_id: Uuid = row.try_get("id").map_err(db_err)?;
            Ok(AccessTokenSummary {
                credential_id,
                name: row.try_get("name").map_err(db_err)?,
                description: row.try_get("description").map_err(db_err)?,
                identifier: row.try_get("identifier").map_err(db_err)?,
                status: row.try_get("status").map_err(db_err)?,
                scoped: row.try_get("scoped").map_err(db_err)?,
                scopes: scopes.remove(&credential_id).unwrap_or_default(),
                expires_at: row.try_get("expires_at").map_err(db_err)?,
                last_used_at: row.try_get("last_used_at").map_err(db_err)?,
                created_at: row.try_get("created_at").map_err(db_err)?,
                managed_by: row.try_get("managed_by").map_err(db_err)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok((items, total))
}

pub(super) async fn access_token_owner(pool: &Database, cred_id: Uuid) -> Result<Uuid, AppError> {
    sqlx::query_scalar(r#"SELECT entity_id FROM credentials WHERE id = $1 AND kind = $2"#)
        .bind(cred_id)
        .bind(CredentialKind::AccessToken)
        .fetch_optional(pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::not_found("access token not found"))
}

async fn load_access_token_scopes(
    pool: &Database,
    credential_ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, Vec<AccessTokenScope>>, AppError> {
    let rows: Vec<super::ScopeRow> = sqlx::query_as(
        r#"SELECT credential_id, model, action, tenant_id, record_id
           FROM access_token_scopes
           WHERE credential_id IN (SELECT unhex(value) FROM json_each($1))
           ORDER BY model, action, created_at"#,
    )
    .bind(crate::db::native::uuid_array_json(credential_ids))
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let mut by_credential: std::collections::HashMap<Uuid, Vec<AccessTokenScope>> =
        std::collections::HashMap::new();
    for (credential_id, model, action, tenant_id, record_id) in rows {
        by_credential
            .entry(credential_id)
            .or_default()
            .push(AccessTokenScope {
                model,
                action,
                tenant_id,
                record_id,
            });
    }
    Ok(by_credential)
}

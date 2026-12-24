//! Native postgres certificate storage. Mutations borrow the caller transaction.
use super::{CertificateCredential, CertificateListFilter, CrlState};
use crate::error::{db_err, AppError};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection as Connection, PgPool as Database};
use uuid::Uuid;

pub(super) async fn insert_managed_certificate_credential(
    tx: &mut Connection,
    entity_id: Uuid,
    issuer_id: Uuid,
    serial_number: &str,
    metadata: Value,
    expires_at: DateTime<Utc>,
) -> Result<Uuid, AppError> {
    sqlx::query_scalar(
        r#"
        INSERT INTO credentials (
            id, entity_id, kind, identifier, metadata, expires_at, issuer_id
        )
        VALUES ($1, $2, 'certificate', $3, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(serial_number)
    .bind(metadata)
    .bind(expires_at)
    .bind(issuer_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(AppError::Database)
}

pub(super) async fn list_certificates_filtered(
    pool: &Database,
    filter: &CertificateListFilter,
) -> Result<Vec<CertificateCredential>, AppError> {
    let mut query = sqlx::QueryBuilder::new(
        r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
        "#,
    );
    if let Some(entity_id) = filter.entity_id {
        query.push(" AND c.entity_id = ");
        query.push_bind(entity_id);
    }
    if let Some(tenant_id) = filter.tenant_id {
        query.push(" AND e.tenant_id = ");
        query.push_bind(tenant_id);
    }
    if let Some(issuer_id) = filter.issuer_id {
        query.push(" AND c.issuer_id = ");
        query.push_bind(issuer_id);
    }
    if let Some(status) = filter.status.as_deref() {
        query.push(" AND c.status = ");
        query.push_bind(status);
    }
    if let Some(expires_from) = filter.expires_from.as_ref() {
        query.push(" AND c.expires_at >= ");
        query.push_bind(expires_from);
    }
    if let Some(expires_before) = filter.expires_before.as_ref() {
        query.push(" AND c.expires_at < ");
        query.push_bind(expires_before);
    }
    if filter.expires_from.is_some() || filter.expires_before.is_some() {
        query.push(" ORDER BY c.expires_at ASC NULLS LAST, c.id ASC LIMIT ");
    } else {
        query.push(" ORDER BY c.created_at DESC, c.id ASC LIMIT ");
    }
    query.push_bind(filter.limit);
    query.push(" OFFSET ");
    query.push_bind(filter.offset);

    query
        .build_query_as::<CertificateCredential>()
        .fetch_all(pool)
        .await
        .map_err(AppError::Database)
}

pub(super) async fn count_certificates(
    pool: &Database,
    filter: &CertificateListFilter,
) -> Result<i64, AppError> {
    let mut query = sqlx::QueryBuilder::new(
        r#"
        SELECT COUNT(*)::bigint
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
        "#,
    );
    if let Some(entity_id) = filter.entity_id {
        query.push(" AND c.entity_id = ");
        query.push_bind(entity_id);
    }
    if let Some(tenant_id) = filter.tenant_id {
        query.push(" AND e.tenant_id = ");
        query.push_bind(tenant_id);
    }
    if let Some(issuer_id) = filter.issuer_id {
        query.push(" AND c.issuer_id = ");
        query.push_bind(issuer_id);
    }
    if let Some(status) = filter.status.as_deref() {
        query.push(" AND c.status = ");
        query.push_bind(status);
    }
    if let Some(expires_from) = filter.expires_from.as_ref() {
        query.push(" AND c.expires_at >= ");
        query.push_bind(expires_from);
    }
    if let Some(expires_before) = filter.expires_before.as_ref() {
        query.push(" AND c.expires_at < ");
        query.push_bind(expires_before);
    }
    query
        .build_query_scalar()
        .fetch_one(pool)
        .await
        .map_err(AppError::Database)
}

pub(super) async fn revoke_certificate_if_active(
    tx: &mut Connection,
    credential_id: Uuid,
    metadata: Value,
) -> Result<bool, AppError> {
    let result = sqlx::query(
        r#"
        UPDATE credentials
        SET status = 'revoked', metadata = $2
        WHERE id = $1 AND kind = 'certificate' AND status = 'active'
        "#,
    )
    .bind(credential_id)
    .bind(metadata)
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;
    Ok(result.rows_affected() == 1)
}

pub(super) async fn issuer_crl_state_tx(
    tx: &mut Connection,
    issuer_id: Uuid,
    issuer_fingerprint_sha256: &str,
) -> Result<CrlState, AppError> {
    sqlx::query(
        r#"
        INSERT INTO certificate_crl_state
            (issuer_id, issuer_fingerprint_sha256, crl_number, dirty)
        VALUES ($1, $2, 0, TRUE)
        ON CONFLICT (issuer_id) DO NOTHING
        "#,
    )
    .bind(issuer_id)
    .bind(issuer_fingerprint_sha256)
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    let state = sqlx::query_as::<_, CrlState>(
        r#"
        SELECT issuer_fingerprint_sha256, crl_number, crl_der, crl_sha256,
               this_update, next_update, dirty
        FROM certificate_crl_state
        WHERE issuer_id = $1
        FOR UPDATE
        "#,
    )
    .bind(issuer_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    Ok(state)
}

pub(super) async fn store_issuer_crl_tx(
    tx: &mut Connection,
    issuer_id: Uuid,
    crl_number: i64,
    crl_der: &[u8],
    crl_sha256: &str,
    this_update: DateTime<Utc>,
    next_update: DateTime<Utc>,
) -> Result<(), AppError> {
    let result = sqlx::query(
        r#"
        UPDATE certificate_crl_state
        SET crl_number = $1,
            crl_der = $2,
            crl_sha256 = $3,
            this_update = $4,
            next_update = $5,
            dirty = FALSE,
            updated_at = now()
        WHERE issuer_id = $6
        "#,
    )
    .bind(crl_number)
    .bind(crl_der)
    .bind(crl_sha256)
    .bind(this_update)
    .bind(next_update)
    .bind(issuer_id)
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;
    if result.rows_affected() != 1 {
        return Err(AppError::not_found("issuer CRL state not found"));
    }
    Ok(())
}

const ISSUER_CRL_LOCK_DOMAIN: i64 = 0x504b_4939_4352_4c00;

fn issuer_crl_lock_id(issuer_id: Uuid) -> i64 {
    let bytes = issuer_id.as_bytes();
    let first = i64::from_be_bytes(bytes[..8].try_into().expect("UUID first half"));
    let second = i64::from_be_bytes(bytes[8..].try_into().expect("UUID second half"));
    first ^ second ^ ISSUER_CRL_LOCK_DOMAIN
}
pub(super) async fn lock_crl_publication(
    conn: &mut Connection,
    issuer_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(issuer_crl_lock_id(issuer_id))
        .execute(conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

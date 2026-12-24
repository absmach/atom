mod postgres;
mod sqlite;

use crate::db::{on_db, on_pool, on_tx, Database};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

use crate::error::db_err;
use crate::{db::DbTransaction, error::AppError};

#[derive(Debug, Clone, FromRow)]
pub struct CertificateCredential {
    pub id: Uuid,
    pub issuer_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub identifier: String,
    pub status: String,
    pub metadata: Value,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Certificate row plus every lifecycle state needed by the authoritative
/// runtime resolver. Keeping this projection separate prevents management
/// queries from accidentally treating their less restrictive joins as an
/// authentication decision.
#[derive(Debug, Clone, FromRow)]
pub struct RuntimeCertificateCredential {
    pub id: Uuid,
    pub issuer_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub identifier: String,
    pub credential_status: String,
    pub metadata: Value,
    pub expires_at: Option<DateTime<Utc>>,
    pub entity_status: String,
    pub entity_deleted_at: Option<DateTime<Utc>>,
    pub tenant_status: Option<String>,
    pub tenant_deleted_at: Option<DateTime<Utc>>,
    pub issuer_status: Option<String>,
    pub issuer_issuance_enabled: Option<bool>,
    pub issuer_not_before: Option<DateTime<Utc>>,
    pub issuer_not_after: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertificateIssuanceRequestClaim {
    New { request_id: Uuid },
    Replay { credential_id: Uuid },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertificateRenewalRequestClaim {
    New { renewal_id: Uuid },
    Replay { credential_id: Uuid },
}

#[derive(Debug, Clone, FromRow)]
pub struct CrlState {
    pub issuer_fingerprint_sha256: String,
    pub crl_number: i64,
    pub crl_der: Option<Vec<u8>>,
    pub crl_sha256: Option<String>,
    pub this_update: Option<DateTime<Utc>>,
    pub next_update: Option<DateTime<Utc>>,
    pub dirty: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct IssuerRevocationEntry {
    pub credential_id: Uuid,
    pub serial_number: String,
    pub reason: String,
    pub revoked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct CertificateRevocationRecord {
    pub credential_id: Uuid,
    pub issuer_id: Option<Uuid>,
    pub issuer_fingerprint_sha256: Option<String>,
    pub serial_number: String,
    pub reason: String,
    pub actor_entity_id: Option<Uuid>,
    pub revoked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct CertificateListFilter {
    pub entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub issuer_id: Option<Uuid>,
    pub status: Option<String>,
    pub expires_from: Option<DateTime<Utc>>,
    pub expires_before: Option<DateTime<Utc>>,
    pub limit: i64,
    pub offset: i64,
}

pub async fn entity_tenant_id<'e, E>(executor: E, entity_id: Uuid) -> Result<Option<Uuid>, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_scalar(
        r#"
        SELECT e.tenant_id
        FROM entities e
        LEFT JOIN tenants t ON t.id = e.tenant_id
        WHERE e.id = $1
          AND e.status = 'active'
          AND e.deleted_at IS NULL
          AND (e.tenant_id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))
        "#,
    )
    .bind(entity_id)
    .fetch_optional(executor)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::not_found("entity not found")))
}

pub async fn insert_managed_certificate_credential(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    issuer_id: Uuid,
    serial_number: &str,
    metadata: Value,
    expires_at: DateTime<Utc>,
) -> Result<Uuid, AppError> {
    on_tx!(
        tx,
        insert_managed_certificate_credential(
            entity_id,
            issuer_id,
            serial_number,
            metadata,
            expires_at
        )
    )
}

pub async fn claim_certificate_issuance_request(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    request_key_hash: &str,
    request_fingerprint_sha256: &str,
) -> Result<CertificateIssuanceRequestClaim, AppError> {
    on_tx!(tx, |tx, locking| {
        let request_id = Uuid::new_v4();
        let inserted = sqlx::query_scalar::<_, Uuid>(
            r#"
        INSERT INTO certificate_issuance_requests (
            id, entity_id, request_key_hash, request_fingerprint_sha256
        )
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (entity_id, request_key_hash) DO NOTHING
        RETURNING id
        "#,
        )
        .bind(request_id)
        .bind(entity_id)
        .bind(request_key_hash)
        .bind(request_fingerprint_sha256)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::Database)?;
        if inserted.is_some() {
            return Ok(CertificateIssuanceRequestClaim::New { request_id });
        }

        let existing = sqlx::query_as::<_, (String, Option<Uuid>)>(&format!(
            r#"
        SELECT request_fingerprint_sha256, credential_id
        FROM certificate_issuance_requests
        WHERE entity_id = $1 AND request_key_hash = $2
        {}
        "#,
            locking("FOR UPDATE")
        ))
        .bind(entity_id)
        .bind(request_key_hash)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        existing_issuance_claim(existing, request_fingerprint_sha256)
    })
}

pub async fn complete_certificate_issuance_request(
    tx: &mut DbTransaction<'_>,
    request_id: Uuid,
    credential_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, |tx| {
        let completed = sqlx::query_scalar::<_, Uuid>(
            r#"
        UPDATE certificate_issuance_requests
        SET credential_id = $2, completed_at = now()
        WHERE id = $1 AND credential_id IS NULL
        RETURNING id
        "#,
        )
        .bind(request_id)
        .bind(credential_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::Database)?;
        if completed.is_none() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "certificate issuance request could not be completed"
            )));
        }
        Ok(())
    })
}

pub async fn claim_certificate_renewal(
    tx: &mut DbTransaction<'_>,
    previous_credential_id: Uuid,
    request_key_hash: &str,
    request_fingerprint_sha256: &str,
    key_mode: &str,
) -> Result<CertificateRenewalRequestClaim, AppError> {
    on_tx!(tx, |tx, locking| {
        let renewal_id = Uuid::new_v4();
        let inserted = sqlx::query_scalar::<_, Uuid>(
            r#"
        INSERT INTO certificate_renewals (
            id, previous_credential_id, request_key_hash,
            request_fingerprint_sha256, key_mode
        )
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (previous_credential_id) DO NOTHING
        RETURNING id
        "#,
        )
        .bind(renewal_id)
        .bind(previous_credential_id)
        .bind(request_key_hash)
        .bind(request_fingerprint_sha256)
        .bind(key_mode)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::Database)?;
        if inserted.is_some() {
            return Ok(CertificateRenewalRequestClaim::New { renewal_id });
        }

        let existing = sqlx::query_as::<_, (String, String, String, Option<Uuid>)>(&format!(
            r#"
        SELECT request_key_hash, request_fingerprint_sha256, key_mode,
               replacement_credential_id
        FROM certificate_renewals
        WHERE previous_credential_id = $1
        {}
        "#,
            locking("FOR UPDATE")
        ))
        .bind(previous_credential_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        existing_renewal_claim(
            existing,
            request_key_hash,
            request_fingerprint_sha256,
            key_mode,
        )
    })
}

pub async fn complete_certificate_renewal(
    tx: &mut DbTransaction<'_>,
    renewal_id: Uuid,
    replacement_credential_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, |tx| {
        let completed = sqlx::query_scalar::<_, Uuid>(
            r#"
        UPDATE certificate_renewals
        SET replacement_credential_id = $2, completed_at = now()
        WHERE id = $1 AND replacement_credential_id IS NULL
        RETURNING id
        "#,
        )
        .bind(renewal_id)
        .bind(replacement_credential_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::Database)?;
        if completed.is_none() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "certificate renewal request could not be completed"
            )));
        }
        Ok(())
    })
}

pub async fn runtime_certificate_by_fingerprint(
    pool: &Database,
    fingerprint_sha256: &str,
) -> Result<RuntimeCertificateCredential, AppError> {
    on_pool!(pool, |pool| {
        sqlx::query_as::<_, RuntimeCertificateCredential>(
            r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier,
               c.status AS credential_status, c.metadata, c.expires_at,
               e.status AS entity_status, e.deleted_at AS entity_deleted_at,
               t.status AS tenant_status, t.deleted_at AS tenant_deleted_at,
               a.status AS issuer_status,
               a.issuance_enabled AS issuer_issuance_enabled,
               a.not_before AS issuer_not_before,
               a.not_after AS issuer_not_after
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        LEFT JOIN tenants t ON t.id = e.tenant_id
        LEFT JOIN pki_authorities a ON a.id = c.issuer_id
        WHERE c.kind = 'certificate'
          AND c.issuer_id IS NOT NULL
          AND c.metadata->>'fingerprint_sha256' = $1
        "#,
        )
        .bind(fingerprint_sha256)
        .fetch_one(pool)
        .await
        .map_err(db_err)
    })
}

pub async fn runtime_certificate_by_issuer_fingerprint_serial(
    pool: &Database,
    issuer_fingerprint_sha256: &str,
    serial_number: &str,
) -> Result<RuntimeCertificateCredential, AppError> {
    on_pool!(pool, |pool| {
        sqlx::query_as::<_, RuntimeCertificateCredential>(
            r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier,
               c.status AS credential_status, c.metadata, c.expires_at,
               e.status AS entity_status, e.deleted_at AS entity_deleted_at,
               t.status AS tenant_status, t.deleted_at AS tenant_deleted_at,
               a.status AS issuer_status,
               a.issuance_enabled AS issuer_issuance_enabled,
               a.not_before AS issuer_not_before,
               a.not_after AS issuer_not_after
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        LEFT JOIN tenants t ON t.id = e.tenant_id
        LEFT JOIN pki_authorities a ON a.id = c.issuer_id
        WHERE c.kind = 'certificate'
          AND c.issuer_id IS NOT NULL
          AND c.identifier = $2
          AND a.fingerprint_sha256 = $1
        "#,
        )
        .bind(issuer_fingerprint_sha256)
        .bind(serial_number)
        .fetch_one(pool)
        .await
        .map_err(db_err)
    })
}

pub async fn certificate_by_id(
    pool: &Database,
    credential_id: Uuid,
) -> Result<CertificateCredential, AppError> {
    fetch_certificate_by_id(pool, credential_id).await
}

/// Executor-generic `certificate_by_id`, so an issuing transaction can read the
/// row it just wrote without committing first.
pub async fn fetch_certificate_by_id<'e, E>(
    executor: E,
    credential_id: Uuid,
) -> Result<CertificateCredential, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as::<
        _,
        CertificateCredential,
    >(
        r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate' AND c.id = $1
        "#,
    )
    .bind(credential_id)
    .fetch_one(executor)
    .await
    .map_err(db_err))
}

pub async fn lock_certificate_by_id(
    tx: &mut DbTransaction<'_>,
    credential_id: Uuid,
) -> Result<CertificateCredential, AppError> {
    on_tx!(tx, |tx, locking| {
        sqlx::query_as::<_, CertificateCredential>(&format!(
            r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate' AND c.id = $1
        {}
        "#,
            locking("FOR UPDATE OF c")
        ))
        .bind(credential_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)
    })
}

pub async fn certificate_by_fingerprint<'e, E>(
    executor: E,
    fingerprint_sha256: &str,
) -> Result<CertificateCredential, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as::<
        _,
        CertificateCredential,
    >(
        r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
          AND c.metadata->>'fingerprint_sha256' = $1
        "#,
    )
    .bind(fingerprint_sha256)
    .fetch_one(executor)
    .await
    .map_err(db_err))
}

pub async fn lock_certificate_by_fingerprint(
    tx: &mut DbTransaction<'_>,
    fingerprint_sha256: &str,
) -> Result<CertificateCredential, AppError> {
    on_tx!(tx, |tx, locking| {
        sqlx::query_as::<_, CertificateCredential>(&format!(
            r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
          AND c.metadata->>'fingerprint_sha256' = $1
        {}
        "#,
            locking("FOR UPDATE OF c")
        ))
        .bind(fingerprint_sha256)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)
    })
}

pub async fn certificate_by_issuer_serial<'e, E>(
    executor: E,
    issuer_id: Uuid,
    serial_number: &str,
) -> Result<CertificateCredential, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as::<
        _,
        CertificateCredential,
    >(
        r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
          AND c.issuer_id = $1
          AND c.identifier = $2
        "#,
    )
    .bind(issuer_id)
    .bind(serial_number)
    .fetch_one(executor)
    .await
    .map_err(db_err))
}

pub async fn lock_certificate_by_issuer_serial(
    tx: &mut DbTransaction<'_>,
    issuer_id: Uuid,
    serial_number: &str,
) -> Result<CertificateCredential, AppError> {
    on_tx!(tx, |tx, locking| {
        sqlx::query_as::<_, CertificateCredential>(&format!(
            r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate'
          AND c.issuer_id = $1
          AND c.identifier = $2
        {}
        "#,
            locking("FOR UPDATE OF c")
        ))
        .bind(issuer_id)
        .bind(serial_number)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)
    })
}

pub async fn list_certificates_filtered(
    pool: &Database,
    filter: &CertificateListFilter,
) -> Result<Vec<CertificateCredential>, AppError> {
    on_pool!(pool, list_certificates_filtered(filter))
}

pub async fn count_certificates(
    pool: &Database,
    filter: &CertificateListFilter,
) -> Result<i64, AppError> {
    on_pool!(pool, count_certificates(filter))
}

pub async fn revoke_certificate_if_active(
    tx: &mut DbTransaction<'_>,
    credential_id: Uuid,
    metadata: Value,
) -> Result<bool, AppError> {
    on_tx!(tx, revoke_certificate_if_active(credential_id, metadata))
}

pub async fn certificate_revocation_by_id<'e, E>(
    executor: E,
    credential_id: Uuid,
) -> Result<CertificateRevocationRecord, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as::<
        _,
        CertificateRevocationRecord,
    >(
        r#"
        SELECT credential_id, issuer_id, issuer_fingerprint_sha256,
               serial_number, reason, actor_entity_id, revoked_at
        FROM certificate_revocations
        WHERE credential_id = $1
        "#,
    )
    .bind(credential_id)
    .fetch_one(executor)
    .await
    .map_err(db_err))
}

pub async fn certificate_revocation_by_issuer_serial<'e, E>(
    executor: E,
    issuer_id: Uuid,
    serial_number: &str,
) -> Result<Option<CertificateRevocationRecord>, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as::<
        _,
        CertificateRevocationRecord,
    >(
        r#"
        SELECT credential_id, issuer_id, issuer_fingerprint_sha256,
               serial_number, reason, actor_entity_id, revoked_at
        FROM certificate_revocations
        WHERE issuer_id = $1 AND serial_number = $2
        "#,
    )
    .bind(issuer_id)
    .bind(serial_number)
    .fetch_optional(executor)
    .await
    .map_err(AppError::Database))
}

pub async fn active_entity_certificates(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Vec<CertificateCredential>, AppError> {
    on_tx!(tx, |conn, locking| sqlx::query_as(&format!(
        r#"
        SELECT c.id, c.issuer_id, c.entity_id, e.tenant_id, c.identifier, c.status, c.metadata,
               c.expires_at, c.created_at
        FROM credentials c
        JOIN entities e ON e.id = c.entity_id
        WHERE c.kind = 'certificate' AND c.entity_id = $1 AND c.status = 'active'
        {}
        "#,
        locking("FOR UPDATE OF c")
    ))
    .bind(entity_id)
    .fetch_all(conn)
    .await
    .map_err(AppError::Database))
}

pub async fn issuer_crl_state(
    pool: &Database,
    issuer_id: Uuid,
) -> Result<Option<CrlState>, AppError> {
    on_pool!(pool, |pool| sqlx::query_as::<_, CrlState>(
        r#"
        SELECT issuer_fingerprint_sha256, crl_number, crl_der, crl_sha256,
               this_update, next_update, dirty
        FROM certificate_crl_state
        WHERE issuer_id = $1
        "#,
    )
    .bind(issuer_id)
    .fetch_optional(pool)
    .await
    .map_err(AppError::Database))
}

pub async fn issuer_crl_state_tx(
    tx: &mut DbTransaction<'_>,
    issuer_id: Uuid,
    issuer_fingerprint_sha256: &str,
) -> Result<CrlState, AppError> {
    let state = on_tx!(
        tx,
        issuer_crl_state_tx(issuer_id, issuer_fingerprint_sha256)
    )?;
    if state.issuer_fingerprint_sha256 != issuer_fingerprint_sha256 {
        return Err(AppError::conflict(
            "issuer CRL state fingerprint does not match the authority certificate",
        ));
    }

    Ok(state)
}

pub async fn issuer_revocations_tx(
    tx: &mut DbTransaction<'_>,
    issuer_id: Uuid,
) -> Result<Vec<IssuerRevocationEntry>, AppError> {
    on_tx!(tx, |tx| sqlx::query_as::<_, IssuerRevocationEntry>(
        r#"
        SELECT credential_id, serial_number, reason, revoked_at
        FROM certificate_revocations
        WHERE issuer_id = $1
          AND expires_at > now()
        ORDER BY revoked_at, credential_id
        "#,
    )
    .bind(issuer_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(AppError::Database))
}

pub async fn store_issuer_crl_tx(
    tx: &mut DbTransaction<'_>,
    issuer_id: Uuid,
    crl_number: i64,
    crl_der: &[u8],
    crl_sha256: &str,
    this_update: DateTime<Utc>,
    next_update: DateTime<Utc>,
) -> Result<(), AppError> {
    on_tx!(
        tx,
        store_issuer_crl_tx(
            issuer_id,
            crl_number,
            crl_der,
            crl_sha256,
            this_update,
            next_update
        )
    )
}

fn existing_issuance_claim(
    existing: (String, Option<Uuid>),
    request_fingerprint_sha256: &str,
) -> Result<CertificateIssuanceRequestClaim, AppError> {
    if existing.0 != request_fingerprint_sha256 {
        return Err(AppError::conflict(
            "idempotency key was already used for a different certificate request",
        ));
    }
    existing
        .1
        .map(|credential_id| CertificateIssuanceRequestClaim::Replay { credential_id })
        .ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!(
                "stored certificate issuance request is incomplete"
            ))
        })
}

fn existing_renewal_claim(
    existing: (String, String, String, Option<Uuid>),
    request_key_hash: &str,
    request_fingerprint_sha256: &str,
    key_mode: &str,
) -> Result<CertificateRenewalRequestClaim, AppError> {
    if existing.0 != request_key_hash
        || existing.1 != request_fingerprint_sha256
        || existing.2 != key_mode
    {
        return Err(AppError::conflict(
            "certificate was already renewed by a different request",
        ));
    }
    existing
        .3
        .map(|credential_id| CertificateRenewalRequestClaim::Replay { credential_id })
        .ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!(
                "stored certificate renewal request is incomplete"
            ))
        })
}

pub(crate) async fn lock_crl_publication(
    tx: &mut DbTransaction<'_>,
    issuer_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, lock_crl_publication(issuer_id))
}

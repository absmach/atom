mod postgres;
mod sqlite;

use crate::db::{on_db, on_pool, on_tx, Database};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{db::DbTransaction, error::AppError};

use super::{
    key_provider::ManagedAuthorityKey, AuthorityKeyBackend, AuthorityKind, AuthorityRecord,
    AuthorityStatus,
};
use crate::error::db_err;

const AUTHORITY_COLUMNS: &str = r#"
    id,
    tenant_id,
    parent_id,
    kind,
    version,
    status,
    issuance_enabled,
    subject,
    serial_number,
    fingerprint_sha256,
    subject_key_id,
    authority_key_id,
    certificate_pem,
    chain_pem,
    not_before,
    not_after,
    key_backend,
    key_reference,
    encrypted_private_key,
    private_key_nonce,
    wrapped_dek,
    wrapped_dek_nonce,
    key_encryption_key_id,
    encryption_algorithm,
    provisioning_mode,
    csr_pem,
    failure_reason,
    ocsp_url,
    ca_issuers_url,
    crl_distribution_point_url,
    created_at,
    updated_at,
    activated_at,
    retiring_at,
    retired_at
"#;

const PROVISIONING_ADVISORY_LOCK_ID: i64 = 0x4154_4f4d_504b_4933;

/// Per-authority publication routes recorded at activation so
/// `PkiIssuer::from_managed_authority` finds populated values for every
/// active leaf issuer. Provisioning derives these from the deployment's
/// public base URL; `None` fields preserve any existing column value
/// (COALESCE), so an operator's manual SQL update survives a re-activation.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryUrls {
    pub ocsp_url: Option<String>,
    pub ca_issuers_url: Option<String>,
    pub crl_distribution_point_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct EncryptedKeyRequirement {
    pub key_encryption_key_id: String,
    pub encryption_algorithm: String,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct LeafIssuerReadiness {
    pub active_count: i64,
    #[sqlx(try_from = "crate::db::TextListOf<AuthorityKeyBackend>")]
    pub active_backends: Vec<AuthorityKeyBackend>,
}

pub async fn authority_by_id(
    pool: &Database,
    authority_id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    fetch_authority_by_id(pool, authority_id).await
}

pub async fn fetch_authority_by_id<'e, E>(
    executor: E,
    authority_id: Uuid,
) -> Result<AuthorityRecord, AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    on_db!(executor, |executor| {
        let query = format!("SELECT {AUTHORITY_COLUMNS} FROM pki_authorities WHERE id = $1");
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .bind(authority_id)
            .fetch_one(executor)
            .await
            .map_err(db_err)
    })
}

/// Select and lock the active issuer used by one issuance transaction.
///
/// The share lock prevents a lifecycle transition from retiring the authority
/// after policy validation but before the issuer-bound credential commits.
pub async fn lock_active_leaf_issuer_for_scope(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, lock_active_leaf_issuer_for_scope(tenant_id))
}

/// Hold a shared lock while an already-issued certificate is used as renewal
/// authentication. Lifecycle transitions may wait, but they cannot revoke or
/// retire the presented issuer between validation and renewal commit.
pub async fn lock_authority_for_certificate_authentication(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, |tx, locking| {
        let query = format!(
            r#"
        SELECT {AUTHORITY_COLUMNS}
        FROM pki_authorities
        WHERE id = $1
        {}
        "#,
            locking("FOR SHARE")
        );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .bind(authority_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)
    })
}

/// Return the active issuer count and the key backends used by authorities that
/// can issue leaves now. Readiness ignores provisioning and historical rows,
/// while an active-but-disabled or out-of-window issuer remains an error. The
/// single non-secret snapshot avoids both a second query and a cross-query race.
pub async fn leaf_issuer_readiness(pool: &Database) -> Result<LeafIssuerReadiness, AppError> {
    on_pool!(pool, leaf_issuer_readiness())
}

/// Return only non-secret metadata needed to validate the encrypted CA provider
/// before the process starts serving. Private-key columns are deliberately not
/// selected, so startup validation cannot preload tenant keys.
pub async fn encrypted_key_requirements(
    pool: &Database,
) -> Result<Vec<EncryptedKeyRequirement>, AppError> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EncryptedKeyRequirement>(
        r#"SELECT DISTINCT key_encryption_key_id, encryption_algorithm
           FROM pki_authorities
           WHERE key_backend = 'encrypted_database'
           ORDER BY key_encryption_key_id, encryption_algorithm"#,
    )
    .fetch_all(pool)
    .await
    .map_err(db_err))
}

/// Return PKCS#11-backed authorities for fail-closed startup validation. The
/// selected rows contain public certificate metadata and opaque references;
/// they cannot contain encrypted or plaintext private-key bytes by constraint.
pub async fn pkcs11_authorities(pool: &Database) -> Result<Vec<AuthorityRecord>, AppError> {
    on_pool!(pool, |pool| {
        let query = format!(
        "SELECT {AUTHORITY_COLUMNS} FROM pki_authorities WHERE key_backend = 'pkcs11' ORDER BY id"
    );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .fetch_all(pool)
            .await
            .map_err(db_err)
    })
}

pub async fn kms_authority_count(pool: &Database) -> Result<i64, AppError> {
    on_pool!(pool, |pool| sqlx::query_scalar(
        "SELECT count(*) FROM pki_authorities WHERE key_backend = 'kms'"
    )
    .fetch_one(pool)
    .await
    .map_err(db_err))
}

pub struct PendingAuthorityInsert<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub parent_id: Uuid,
    pub kind: AuthorityKind,
    pub version: i32,
    pub subject: &'a str,
    pub csr_pem: &'a str,
    pub provisioning_mode: &'a str,
    pub key: &'a ManagedAuthorityKey,
}

pub struct CompletedAuthority {
    pub subject: String,
    pub serial_number: String,
    pub fingerprint_sha256: String,
    pub subject_key_id: String,
    pub authority_key_id: Option<String>,
    pub certificate_pem: String,
    pub chain_pem: String,
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
}

pub async fn lock_provisioning(tx: &mut DbTransaction<'_>) -> Result<(), AppError> {
    on_tx!(tx, lock_provisioning())
}

pub async fn lock_active_tenant(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(tx, |tx, locking| {
        sqlx::query_scalar::<_, Uuid>(&format!(
            "SELECT id FROM tenants WHERE id = $1 AND status = 'active' AND deleted_at IS NULL {}",
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        Ok(())
    })
}

pub async fn authority_by_id_for_update(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, |conn, locking| sqlx::query_as(&format!(
        "SELECT {AUTHORITY_COLUMNS} FROM pki_authorities WHERE id = $1 {}",
        locking("FOR UPDATE")
    ))
    .bind(authority_id)
    .fetch_one(conn)
    .await
    .map_err(db_err))
}

pub async fn authority_by_fingerprint(
    tx: &mut DbTransaction<'_>,
    fingerprint_sha256: &str,
) -> Result<Option<AuthorityRecord>, AppError> {
    on_tx!(tx, |tx| {
        let query = format!(
            "SELECT {AUTHORITY_COLUMNS} FROM pki_authorities WHERE fingerprint_sha256 = $1"
        );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .bind(fingerprint_sha256)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)
    })
}

pub async fn next_authority_version(
    tx: &mut DbTransaction<'_>,
    kind: AuthorityKind,
    tenant_id: Option<Uuid>,
) -> Result<i32, AppError> {
    on_tx!(tx, |tx| sqlx::query_scalar(
        r#"SELECT COALESCE(MAX(version), 0) + 1
           FROM pki_authorities
           WHERE kind = $1 AND tenant_id IS NOT DISTINCT FROM $2"#,
    )
    .bind(kind)
    .bind(tenant_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err))
}

pub async fn pending_authority_for_scope(
    tx: &mut DbTransaction<'_>,
    kind: AuthorityKind,
    tenant_id: Option<Uuid>,
) -> Result<Option<AuthorityRecord>, AppError> {
    on_tx!(tx, |tx, locking| {
        let query = format!(
            r#"SELECT {AUTHORITY_COLUMNS}
           FROM pki_authorities
           WHERE kind = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND status IN ('provisioning', 'pending_signature')
           ORDER BY version DESC
           LIMIT 1
           {}"#,
            locking("FOR UPDATE")
        );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .bind(kind)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)
    })
}

pub async fn active_authority_for_scope(
    tx: &mut DbTransaction<'_>,
    kind: AuthorityKind,
    tenant_id: Option<Uuid>,
) -> Result<Option<AuthorityRecord>, AppError> {
    on_tx!(tx, |tx, locking| {
        let query = format!(
            r#"SELECT {AUTHORITY_COLUMNS}
           FROM pki_authorities
           WHERE kind = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND status = 'active'
             AND not_before <= now()
             AND not_after > now()
           ORDER BY version DESC
           LIMIT 1
           {}"#,
            locking("FOR UPDATE")
        );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .bind(kind)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)
    })
}

pub async fn active_root(tx: &mut DbTransaction<'_>) -> Result<AuthorityRecord, AppError> {
    active_authority_for_scope(tx, AuthorityKind::Root, None)
        .await?
        .ok_or_else(|| AppError::not_found("no active root authority"))
}

pub async fn active_platform_intermediate(
    tx: &mut DbTransaction<'_>,
) -> Result<AuthorityRecord, AppError> {
    active_authority_for_scope(tx, AuthorityKind::PlatformIntermediate, None)
        .await?
        .ok_or_else(|| AppError::not_found("no active platform intermediate authority"))
}

pub async fn insert_root_authority(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    version: i32,
    completed: &CompletedAuthority,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, insert_root_authority(id, version, completed))?;
    authority_by_id_for_update(tx, id).await
}

pub struct ActiveAuthorityInsert<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub parent_id: Uuid,
    pub kind: AuthorityKind,
    pub version: i32,
    pub provisioning_mode: &'a str,
    pub issuance_enabled: bool,
    pub key: &'a ManagedAuthorityKey,
    pub completed: &'a CompletedAuthority,
    pub discovery: Option<&'a DiscoveryUrls>,
}

/// Insert an already-active authority whose certificate was supplied by the
/// operator (bring-your-own) rather than produced by the internal
/// CSR/import round-trip. Used by config-driven bootstraps that persist a
/// pre-signed authority together with its encrypted private key.
pub async fn insert_active_authority(
    tx: &mut DbTransaction<'_>,
    input: &ActiveAuthorityInsert<'_>,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, insert_active_authority(input))?;
    authority_by_id_for_update(tx, input.id).await
}

pub async fn insert_pending_authority(
    tx: &mut DbTransaction<'_>,
    input: &PendingAuthorityInsert<'_>,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, |tx| {
        let key = input.key.columns();
        sqlx::query(
            r#"INSERT INTO pki_authorities (
               id, tenant_id, parent_id, kind, version, status,
               issuance_enabled, subject, key_backend, key_reference,
               encrypted_private_key, private_key_nonce, wrapped_dek,
               wrapped_dek_nonce, key_encryption_key_id, encryption_algorithm,
               provisioning_mode, csr_pem
           ) VALUES (
               $1, $2, $3, $4, $5, 'pending_signature',
               false, $6, $7, $8, $9,
               $10, $11, $12, $13, $14, $15, $16
           )"#,
        )
        .bind(input.id)
        .bind(input.tenant_id)
        .bind(input.parent_id)
        .bind(input.kind)
        .bind(input.version)
        .bind(input.subject)
        .bind(key.backend)
        .bind(key.key_reference)
        .bind(key.encrypted_private_key)
        .bind(key.private_key_nonce)
        .bind(key.wrapped_dek)
        .bind(key.wrapped_dek_nonce)
        .bind(key.key_encryption_key_id)
        .bind(key.encryption_algorithm)
        .bind(input.provisioning_mode)
        .bind(input.csr_pem)
        .execute(&mut *tx)
        .await
        .map(drop)
        .map_err(db_err)
    })?;
    authority_by_id_for_update(tx, input.id).await
}

pub async fn activate_authority(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
    completed: &CompletedAuthority,
    issuance_enabled: bool,
    discovery: Option<&DiscoveryUrls>,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(
        tx,
        activate_authority(authority_id, completed, issuance_enabled, discovery)
    )?;
    authority_by_id_for_update(tx, authority_id).await
}

pub async fn mark_authority_failed(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
    reason: &str,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, |tx| {
        sqlx::query(
            r#"UPDATE pki_authorities
           SET status = 'failed', issuance_enabled = false,
               failure_reason = $2, updated_at = now()
           WHERE id = $1 AND status IN ('provisioning', 'pending_signature')"#,
        )
        .bind(authority_id)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map(drop)
        .map_err(db_err)
    })?;
    authority_by_id_for_update(tx, authority_id).await
}

pub async fn retire_other_active_authorities(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
    kind: AuthorityKind,
    tenant_id: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    on_tx!(tx, |tx| sqlx::query_scalar(
        r#"UPDATE pki_authorities
           SET status = 'retiring', issuance_enabled = false,
               retiring_at = now(), updated_at = now()
           WHERE id <> $1
             AND kind = $2
             AND tenant_id IS NOT DISTINCT FROM $3
             AND status = 'active'
           RETURNING id"#,
    )
    .bind(authority_id)
    .bind(kind)
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err))
}

pub async fn transition_authority(
    tx: &mut DbTransaction<'_>,
    authority_id: Uuid,
    from: AuthorityStatus,
    to: AuthorityStatus,
) -> Result<AuthorityRecord, AppError> {
    on_tx!(tx, |tx| {
        let result = sqlx::query(
        r#"UPDATE pki_authorities
           SET status = $3,
               issuance_enabled = false,
               retiring_at = CASE WHEN $3 = 'retiring' THEN COALESCE(retiring_at, now()) ELSE retiring_at END,
               retired_at = CASE WHEN $3 = 'retired' THEN COALESCE(retired_at, now()) ELSE retired_at END,
               updated_at = now()
           WHERE id = $1 AND status = $2"#,
    )
    .bind(authority_id)
    .bind(from)
    .bind(to)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
        if result.rows_affected() != 1 {
            return Err(AppError::conflict("authority lifecycle state changed"));
        }
    });
    authority_by_id_for_update(tx, authority_id).await
}

pub async fn list_authorities(
    pool: &Database,
    tenant_id: Option<Uuid>,
) -> Result<Vec<AuthorityRecord>, AppError> {
    on_pool!(pool, list_authorities(tenant_id))
}

pub async fn trust_bundle_authorities(pool: &Database) -> Result<Vec<AuthorityRecord>, AppError> {
    on_pool!(pool, |pool| {
        let query = format!(
            r#"SELECT {AUTHORITY_COLUMNS}
           FROM pki_authorities
           WHERE status IN ('active', 'retiring', 'retired')
             AND certificate_pem IS NOT NULL
             AND chain_pem IS NOT NULL
           ORDER BY CASE kind WHEN 'root' THEN 0 ELSE 1 END,
                    tenant_id NULLS FIRST, kind, version DESC"#
        );
        sqlx::query_as::<_, AuthorityRecord>(&query)
            .fetch_all(pool)
            .await
            .map_err(db_err)
    })
}

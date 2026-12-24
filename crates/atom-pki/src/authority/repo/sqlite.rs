//! Native sqlite authority storage; key and certificate policy stays shared.
use super::{
    ActiveAuthorityInsert, AuthorityRecord, CompletedAuthority, DiscoveryUrls, LeafIssuerReadiness,
    AUTHORITY_COLUMNS,
};
use crate::error::{db_err, AppError};
use sqlx::{SqliteConnection as Connection, SqlitePool as Database};
use uuid::Uuid;

pub(super) async fn lock_active_leaf_issuer_for_scope(
    tx: &mut Connection,
    tenant_id: Option<Uuid>,
) -> Result<AuthorityRecord, AppError> {
    let query = format!(
        r#"
        SELECT {AUTHORITY_COLUMNS}
        FROM pki_authorities
        WHERE (($1 IS NULL
                AND tenant_id IS NULL
                AND kind = 'platform_leaf_issuer')
            OR ($1 IS NOT NULL
                AND tenant_id = $1
                AND kind = 'tenant_intermediate'))
          AND status = 'active'
          AND issuance_enabled = true
          AND not_before <= now()
          AND not_after > now()

        "#
    );
    sqlx::query_as::<_, AuthorityRecord>(&query)
        .bind(tenant_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| match error {
            sqlx::Error::RowNotFound => {
                AppError::not_found("no active issuing authority is available for the entity scope")
            }
            other => AppError::Database(other),
        })
}

pub(super) async fn leaf_issuer_readiness(
    pool: &Database,
) -> Result<LeafIssuerReadiness, AppError> {
    sqlx::query_as(
        r#"
        SELECT COUNT(*) FILTER (WHERE status = 'active') AS active_count,
               COALESCE(
                   json_group_array(DISTINCT key_backend ORDER BY key_backend)
                       FILTER (
                           WHERE status = 'active'
                             AND issuance_enabled = true
                             AND not_before <= now()
                             AND not_after > now()
                       ),
                   '[]'
               ) AS active_backends
        FROM pki_authorities
        WHERE kind IN ('platform_leaf_issuer', 'tenant_intermediate')
        "#,
    )
    .fetch_one(pool)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_provisioning(_tx: &mut Connection) -> Result<(), AppError> {
    // The caller's BEGIN IMMEDIATE serializes all SQLite writers.
    Ok(())
}

pub(super) async fn insert_root_authority(
    tx: &mut Connection,
    id: Uuid,
    version: i32,
    completed: &CompletedAuthority,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO pki_authorities (
               id, kind, version, status, issuance_enabled, subject,
               serial_number, fingerprint_sha256, subject_key_id,
               authority_key_id, certificate_pem, chain_pem, not_before,
               not_after, key_backend, provisioning_mode, activated_at
           ) VALUES (
               $1, 'root', $2, 'active', false, $3,
               $4, $5, $6, $7, $8, $9, $10, $11,
               'public_only', 'imported', now()
           )"#,
    )
    .bind(id)
    .bind(version)
    .bind(&completed.subject)
    .bind(&completed.serial_number)
    .bind(&completed.fingerprint_sha256)
    .bind(&completed.subject_key_id)
    .bind(&completed.authority_key_id)
    .bind(&completed.certificate_pem)
    .bind(&completed.chain_pem)
    .bind(
        completed
            .not_before
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .bind(
        completed
            .not_after
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn insert_active_authority(
    tx: &mut Connection,
    input: &ActiveAuthorityInsert<'_>,
) -> Result<(), AppError> {
    let key = input.key.columns();
    let (ocsp_url, ca_issuers_url, crl_distribution_point_url) = input
        .discovery
        .map(|urls| {
            (
                urls.ocsp_url.clone(),
                urls.ca_issuers_url.clone(),
                urls.crl_distribution_point_url.clone(),
            )
        })
        .unwrap_or((None, None, None));
    sqlx::query(
        r#"INSERT INTO pki_authorities (
               id, tenant_id, parent_id, kind, version, status,
               issuance_enabled, subject, serial_number, fingerprint_sha256,
               subject_key_id, authority_key_id, certificate_pem, chain_pem,
               not_before, not_after,
               key_backend, key_reference,
               encrypted_private_key, private_key_nonce, wrapped_dek,
               wrapped_dek_nonce, key_encryption_key_id, encryption_algorithm,
               provisioning_mode,
               ocsp_url, ca_issuers_url, crl_distribution_point_url,
               activated_at
           ) VALUES (
               $1, $2, $3, $4, $5, 'active',
               $6, $7, $8, $9,
               $10, $11, $12, $13,
               $14, $15,
               $16, $17,
               $18, $19, $20,
               $21, $22, $23,
               $24,
               $25, $26, $27,
               now()
           )"#,
    )
    .bind(input.id)
    .bind(input.tenant_id)
    .bind(input.parent_id)
    .bind(input.kind)
    .bind(input.version)
    .bind(input.issuance_enabled)
    .bind(&input.completed.subject)
    .bind(&input.completed.serial_number)
    .bind(&input.completed.fingerprint_sha256)
    .bind(&input.completed.subject_key_id)
    .bind(&input.completed.authority_key_id)
    .bind(&input.completed.certificate_pem)
    .bind(&input.completed.chain_pem)
    .bind(
        input
            .completed
            .not_before
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .bind(
        input
            .completed
            .not_after
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .bind(key.backend)
    .bind(key.key_reference)
    .bind(key.encrypted_private_key)
    .bind(key.private_key_nonce)
    .bind(key.wrapped_dek)
    .bind(key.wrapped_dek_nonce)
    .bind(key.key_encryption_key_id)
    .bind(key.encryption_algorithm)
    .bind(input.provisioning_mode)
    .bind(ocsp_url)
    .bind(ca_issuers_url)
    .bind(crl_distribution_point_url)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn activate_authority(
    tx: &mut Connection,
    authority_id: Uuid,
    completed: &CompletedAuthority,
    issuance_enabled: bool,
    discovery: Option<&DiscoveryUrls>,
) -> Result<(), AppError> {
    let (ocsp_url, ca_issuers_url, crl_distribution_point_url) = discovery
        .map(|urls| {
            (
                urls.ocsp_url.clone(),
                urls.ca_issuers_url.clone(),
                urls.crl_distribution_point_url.clone(),
            )
        })
        .unwrap_or((None, None, None));
    sqlx::query(
        r#"UPDATE pki_authorities
           SET status = 'active', issuance_enabled = $2, subject = $3,
               serial_number = $4, fingerprint_sha256 = $5,
               subject_key_id = $6, authority_key_id = $7,
               certificate_pem = $8, chain_pem = $9, not_before = $10,
               not_after = $11, failure_reason = NULL, activated_at = now(),
               ocsp_url = COALESCE($12, ocsp_url),
               ca_issuers_url = COALESCE($13, ca_issuers_url),
               crl_distribution_point_url = COALESCE($14, crl_distribution_point_url),
               updated_at = now()
           WHERE id = $1 AND status = 'pending_signature'"#,
    )
    .bind(authority_id)
    .bind(issuance_enabled)
    .bind(&completed.subject)
    .bind(&completed.serial_number)
    .bind(&completed.fingerprint_sha256)
    .bind(&completed.subject_key_id)
    .bind(&completed.authority_key_id)
    .bind(&completed.certificate_pem)
    .bind(&completed.chain_pem)
    .bind(
        completed
            .not_before
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .bind(
        completed
            .not_after
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    )
    .bind(ocsp_url)
    .bind(ca_issuers_url)
    .bind(crl_distribution_point_url)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn list_authorities(
    pool: &Database,
    tenant_id: Option<Uuid>,
) -> Result<Vec<AuthorityRecord>, AppError> {
    let query = format!(
        r#"SELECT {AUTHORITY_COLUMNS}
           FROM pki_authorities
           WHERE ($1 IS NULL OR tenant_id = $1)
           ORDER BY tenant_id NULLS FIRST, kind, version DESC"#
    );
    sqlx::query_as::<_, AuthorityRecord>(&query)
        .bind(tenant_id)
        .fetch_all(pool)
        .await
        .map_err(db_err)
}

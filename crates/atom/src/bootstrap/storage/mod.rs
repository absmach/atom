//! Storage snapshots used by shared bootstrap reconciliation.
mod postgres;
mod sqlite;
use super::*;
use crate::db::on_tx;

pub(super) async fn stamp_access_token(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, stamp_access_token(cred_id, managed_by_config))
}

pub(super) async fn access_token_state(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
) -> Result<AccessTokenState, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as::<_, AccessTokenState>(&format!(
            r#"SELECT entity_id, kind, status, identifier, secret_hash,
                  secret_lookup_hash, scoped, expires_at IS NULL AS no_expiry,
                  metadata
           FROM credentials
           WHERE id = $1
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(cred_id)
        .fetch_one(&mut *conn)
        .await
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_access_token(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
    entity_id: Uuid,
    credential_kind: CredentialKind,
    identifier: &str,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    metadata: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        tx,
        insert_access_token(
            cred_id,
            entity_id,
            credential_kind,
            identifier,
            secret_hash,
            secret_lookup_hash,
            metadata,
            managed_by_config
        )
    )
}

pub(super) async fn stamp_credential(
    tx: &mut DbTransaction<'_>,
    credential_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, stamp_credential(credential_id, managed_by_config))
}

pub(super) async fn shared_key_credentials(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<SharedKeyState>, sqlx::Error> {
    on_tx!(tx, shared_key_credentials(entity_id, credential_kind))
}

pub(super) async fn password_credentials(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<PasswordState>, sqlx::Error> {
    on_tx!(tx, password_credentials(entity_id, credential_kind))
}

pub(super) async fn stamp_entity(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, stamp_entity(entity_id, managed_by_config))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn entity_state(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    entity_kind: &EntityKind,
    entity_name: &str,
    alias: &Option<String>,
    entity_tenant_id: Option<Uuid>,
    entity_status: &EntityStatus,
    attributes: &Value,
) -> Result<Option<EntityState>, sqlx::Error> {
    on_tx!(
        tx,
        entity_state(
            entity_id,
            entity_kind,
            entity_name,
            alias,
            entity_tenant_id,
            entity_status,
            attributes
        )
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_entity(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    entity_kind: &EntityKind,
    entity_name: &str,
    alias: &Option<String>,
    entity_tenant_id: Option<Uuid>,
    entity_status: &EntityStatus,
    attributes: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        tx,
        insert_entity(
            entity_id,
            entity_kind,
            entity_name,
            alias,
            entity_tenant_id,
            entity_status,
            attributes,
            managed_by_config
        )
    )
}

pub(super) async fn entity_tenant(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    on_tx!(tx, entity_tenant(entity_id))
}

pub(super) async fn stamp_tenant(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, stamp_tenant(tenant_id, managed_by_config))
}

pub(super) async fn tenant_matches(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    tenant_name: &str,
    alias: &Option<String>,
    tenant_status: &TenantStatus,
    tenant_tags: &[String],
    attributes: &Value,
) -> Result<Option<bool>, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        let _tenant_tags: &[String] = tenant_tags;
        let _attributes: &Value = attributes;
        // Tenants keep no tags or attributes any more.
        sqlx::query_scalar::<_, bool>(&format!(
            r#"SELECT name = $2
                  AND alias IS NOT DISTINCT FROM $3
                  AND status = $4
                  AND deleted_at IS NULL
           FROM tenants
           WHERE id = $1
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .bind(tenant_name)
        .bind(alias)
        .bind(tenant_status)
        .fetch_optional(&mut *conn)
        .await
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_tenant(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    tenant_name: &str,
    alias: &Option<String>,
    tenant_status: &TenantStatus,
    tenant_tags: &[String],
    attributes: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| {
        let _tenant_tags: &[String] = tenant_tags;
        let _attributes: &Value = attributes;
        sqlx::query(
            r#"INSERT INTO tenants (id, name, alias, status, managed_by)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (id) DO NOTHING"#,
        )
        .bind(tenant_id)
        .bind(tenant_name)
        .bind(alias)
        .bind(tenant_status)
        .bind(managed_by_config)
        .execute(&mut *conn)
        .await
        .map(|result| result.rows_affected())
    })
}

pub(super) async fn lock_configuration_tables(
    tx: &mut DbTransaction<'_>,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, lock_configuration_tables())
}

pub(super) async fn lock_bootstrap(
    tx: &mut DbTransaction<'_>,
    lock_key: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, lock_bootstrap(lock_key))
}

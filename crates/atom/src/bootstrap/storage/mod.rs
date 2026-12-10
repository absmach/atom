//! Storage snapshots used by shared bootstrap reconciliation.
mod postgres;
mod sqlite;
use super::*;

pub(super) async fn stamp_access_token(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::stamp_access_token(conn, cred_id, managed_by_config).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::stamp_access_token(conn, cred_id, managed_by_config).await
        }
    }
}

pub(super) async fn access_token_state(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
) -> Result<AccessTokenState, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::access_token_state(conn, cred_id).await,
        DbTransaction::Sqlite(conn) => sqlite::access_token_state(conn, cred_id).await,
    }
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
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::insert_access_token(
                conn,
                cred_id,
                entity_id,
                credential_kind,
                identifier,
                secret_hash,
                secret_lookup_hash,
                metadata,
                managed_by_config,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::insert_access_token(
                conn,
                cred_id,
                entity_id,
                credential_kind,
                identifier,
                secret_hash,
                secret_lookup_hash,
                metadata,
                managed_by_config,
            )
            .await
        }
    }
}

pub(super) async fn stamp_credential(
    tx: &mut DbTransaction<'_>,
    credential_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::stamp_credential(conn, credential_id, managed_by_config).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::stamp_credential(conn, credential_id, managed_by_config).await
        }
    }
}

pub(super) async fn shared_key_credentials(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<SharedKeyState>, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::shared_key_credentials(conn, entity_id, credential_kind).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::shared_key_credentials(conn, entity_id, credential_kind).await
        }
    }
}

pub(super) async fn password_credentials(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<PasswordState>, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::password_credentials(conn, entity_id, credential_kind).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::password_credentials(conn, entity_id, credential_kind).await
        }
    }
}

pub(super) async fn stamp_entity(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::stamp_entity(conn, entity_id, managed_by_config).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::stamp_entity(conn, entity_id, managed_by_config).await
        }
    }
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
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::entity_state(
                conn,
                entity_id,
                entity_kind,
                entity_name,
                alias,
                entity_tenant_id,
                entity_status,
                attributes,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::entity_state(
                conn,
                entity_id,
                entity_kind,
                entity_name,
                alias,
                entity_tenant_id,
                entity_status,
                attributes,
            )
            .await
        }
    }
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
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::insert_entity(
                conn,
                entity_id,
                entity_kind,
                entity_name,
                alias,
                entity_tenant_id,
                entity_status,
                attributes,
                managed_by_config,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::insert_entity(
                conn,
                entity_id,
                entity_kind,
                entity_name,
                alias,
                entity_tenant_id,
                entity_status,
                attributes,
                managed_by_config,
            )
            .await
        }
    }
}

pub(super) async fn entity_tenant(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::entity_tenant(conn, entity_id).await,
        DbTransaction::Sqlite(conn) => sqlite::entity_tenant(conn, entity_id).await,
    }
}

pub(super) async fn stamp_tenant(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::stamp_tenant(conn, tenant_id, managed_by_config).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::stamp_tenant(conn, tenant_id, managed_by_config).await
        }
    }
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
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::tenant_matches(
                conn,
                tenant_id,
                tenant_name,
                alias,
                tenant_status,
                tenant_tags,
                attributes,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::tenant_matches(
                conn,
                tenant_id,
                tenant_name,
                alias,
                tenant_status,
                tenant_tags,
                attributes,
            )
            .await
        }
    }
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
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::insert_tenant(
                conn,
                tenant_id,
                tenant_name,
                alias,
                tenant_status,
                tenant_tags,
                attributes,
                managed_by_config,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::insert_tenant(
                conn,
                tenant_id,
                tenant_name,
                alias,
                tenant_status,
                tenant_tags,
                attributes,
                managed_by_config,
            )
            .await
        }
    }
}

pub(super) async fn entity_ids(tx: &mut DbTransaction<'_>) -> Result<Vec<Uuid>, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::entity_ids(conn).await,
        DbTransaction::Sqlite(conn) => sqlite::entity_ids(conn).await,
    }
}

pub(super) async fn lock_configuration_tables(
    tx: &mut DbTransaction<'_>,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::lock_configuration_tables(conn).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_configuration_tables(conn).await,
    }
}

pub(super) async fn lock_bootstrap(
    tx: &mut DbTransaction<'_>,
    lock_key: &str,
) -> Result<u64, sqlx::Error> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::lock_bootstrap(conn, lock_key).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_bootstrap(conn, lock_key).await,
    }
}

use super::*;

pub(super) async fn stamp_access_token(
    conn: &mut sqlx::SqliteConnection,
    cred_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"UPDATE credentials SET managed_by = $2 WHERE id = $1"#)
        .bind(cred_id)
        .bind(managed_by_config)
        .execute(&mut *conn)
        .await
        .map(|result| result.rows_affected())
}

pub(super) async fn access_token_state(
    conn: &mut sqlx::SqliteConnection,
    cred_id: Uuid,
) -> Result<AccessTokenState, sqlx::Error> {
    sqlx::query_as::<_, AccessTokenState>(
        r#"SELECT entity_id, kind, status, identifier, secret_hash,
                  secret_lookup_hash, scoped, expires_at IS NULL AS no_expiry,
                  metadata
           FROM credentials
           WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(&mut *conn)
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_access_token(
    conn: &mut sqlx::SqliteConnection,
    cred_id: Uuid,
    entity_id: Uuid,
    credential_kind: CredentialKind,
    identifier: &str,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    metadata: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO credentials
             (id, entity_id, kind, identifier, secret_hash, secret_lookup_hash,
              scoped, expires_at, metadata, managed_by)
           VALUES ($1, $2, $3, $4, $5, $6, false, NULL, $7, $8)
           ON CONFLICT (id) DO NOTHING"#,
    )
    .bind(cred_id)
    .bind(entity_id)
    .bind(credential_kind)
    .bind(identifier)
    .bind(secret_hash)
    .bind(secret_lookup_hash)
    .bind(metadata.to_string())
    .bind(managed_by_config)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn stamp_credential(
    conn: &mut sqlx::SqliteConnection,
    credential_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"UPDATE credentials SET managed_by = $2 WHERE id = $1"#)
        .bind(credential_id)
        .bind(managed_by_config)
        .execute(&mut *conn)
        .await
        .map(|result| result.rows_affected())
}

pub(super) async fn shared_key_credentials(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<SharedKeyState>, sqlx::Error> {
    sqlx::query_as::<_, SharedKeyState>(r#"SELECT id, secret_hash, secret_lookup_hash, metadata, scoped, expires_at FROM credentials WHERE entity_id = $1 AND kind = $2 AND status = 'active'"#).bind(entity_id).bind(credential_kind).fetch_all(&mut *conn).await
}

pub(super) async fn password_credentials(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    credential_kind: CredentialKind,
) -> Result<Vec<PasswordState>, sqlx::Error> {
    sqlx::query_as::<_, PasswordState>(r#"SELECT id, secret_hash, metadata, scoped, expires_at FROM credentials WHERE entity_id = $1 AND kind = $2 AND status = 'active'"#).bind(entity_id).bind(credential_kind).fetch_all(&mut *conn).await
}

pub(super) async fn stamp_entity(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    // A write through the `entities` view counts no changed rows on SQLite
    // (its triggers do the writing); count what it returns instead.
    sqlx::query(
        r#"UPDATE entities SET managed_by = $2 WHERE id = $1
           RETURNING id"#,
    )
    .bind(entity_id)
    .bind(managed_by_config)
    .fetch_all(&mut *conn)
    .await
    .map(|rows| rows.len() as u64)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn entity_state(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    entity_kind: &EntityKind,
    entity_name: &str,
    alias: &Option<String>,
    entity_tenant_id: Option<Uuid>,
    entity_status: &EntityStatus,
    attributes: &Value,
) -> Result<Option<EntityState>, sqlx::Error> {
    sqlx::query_as::<_, EntityState>(
        // Callers keep no attributes (an app declares fields instead), so the
        // configured ones are what identity syncing reads: the login email
        // lives in `entity_emails`.
        r#"SELECT kind, $7 AS attributes,
                  kind = $2
                  AND name = $3
                  AND alias IS NOT DISTINCT FROM $4
                  AND tenant_id IS NOT DISTINCT FROM $5
                  AND status = $6
                  -- The login email is kept in entity_emails: one other
                  -- than the configured one is drift.
                  AND NOT EXISTS (
                      SELECT 1 FROM entity_emails em
                      WHERE em.entity_id = $1 AND em.email IS NOT lower(json_extract($7, '$.email'))
                  )
                  AND deleted_at IS NULL AS matches
           FROM entities
           WHERE id = $1"#,
    )
    .bind(entity_id)
    .bind(entity_kind)
    .bind(entity_name)
    .bind(alias)
    .bind(entity_tenant_id)
    .bind(entity_status)
    .bind(attributes.to_string())
    .fetch_optional(&mut *conn)
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_entity(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    entity_kind: &EntityKind,
    entity_name: &str,
    alias: &Option<String>,
    entity_tenant_id: Option<Uuid>,
    entity_status: &EntityStatus,
    attributes: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    // A write through the `entities` view counts no changed rows on SQLite
    // (its triggers do the writing); count what it returns instead.
    sqlx::query(
        r#"INSERT INTO entities (id, kind, name, alias, tenant_id, status, attributes, managed_by)
           SELECT $1, $2, $3, $4, $5, $6, $7, $8
           WHERE NOT EXISTS (SELECT 1 FROM principals WHERE id = $1)
           RETURNING id"#,
    )
    .bind(entity_id)
    .bind(entity_kind)
    .bind(entity_name)
    .bind(alias)
    .bind(entity_tenant_id)
    .bind(entity_status)
    .bind(attributes.to_string())
    .bind(managed_by_config)
    .fetch_all(&mut *conn)
    .await
    .map(|rows| rows.len() as u64)
}

pub(super) async fn entity_tenant(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Uuid>>(r#"SELECT tenant_id FROM entities WHERE id = $1"#)
        .bind(entity_id)
        .fetch_optional(&mut *conn)
        .await
}

pub(super) async fn stamp_tenant(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"UPDATE tenants SET managed_by = $2 WHERE id = $1"#)
        .bind(tenant_id)
        .bind(managed_by_config)
        .execute(&mut *conn)
        .await
        .map(|result| result.rows_affected())
}

pub(super) async fn tenant_matches(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    tenant_name: &str,
    alias: &Option<String>,
    tenant_status: &TenantStatus,
    _tenant_tags: &[String],
    _attributes: &Value,
) -> Result<Option<bool>, sqlx::Error> {
    // Tenants keep no tags or attributes any more.
    sqlx::query_scalar::<_, bool>(
        r#"SELECT name = $2
                  AND alias IS NOT DISTINCT FROM $3
                  AND status = $4
                  AND deleted_at IS NULL
           FROM tenants
           WHERE id = $1"#,
    )
    .bind(tenant_id)
    .bind(tenant_name)
    .bind(alias)
    .bind(tenant_status)
    .fetch_optional(&mut *conn)
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_tenant(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    tenant_name: &str,
    alias: &Option<String>,
    tenant_status: &TenantStatus,
    _tenant_tags: &[String],
    _attributes: &Value,
    managed_by_config: &str,
) -> Result<u64, sqlx::Error> {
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
}

pub(super) async fn entity_ids(
    conn: &mut sqlx::SqliteConnection,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(r#"SELECT id FROM entities"#)
        .fetch_all(&mut *conn)
        .await
}

pub(super) async fn lock_configuration_tables(
    _conn: &mut sqlx::SqliteConnection,
) -> Result<u64, sqlx::Error> {
    // The caller already holds SQLite's exclusive write reservation.
    Ok(0)
}

pub(super) async fn lock_bootstrap(
    _conn: &mut sqlx::SqliteConnection,
    _lock_key: &str,
) -> Result<u64, sqlx::Error> {
    // The caller already holds SQLite's exclusive write reservation.
    Ok(0)
}

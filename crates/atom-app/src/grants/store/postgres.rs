//! Grants and custom roles on PostgreSQL.

use std::collections::HashMap;

use sqlx::PgConnection;
use uuid::Uuid;

use super::RecordRef;

/// The grants of `tenant` on the record `r`, as JSON objects.
pub(super) async fn on_record(
    conn: &mut PgConnection,
    grants: &str,
    tenant: Uuid,
    r: &RecordRef,
) -> Result<Vec<serde_json::Value>, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT to_jsonb(g) FROM {grants} g
         WHERE g.tenant_id = $1 AND g.resource_type = $2 AND g.resource_id = $3 ORDER BY g.id"
    ))
    .bind(tenant)
    .bind(&r.model)
    .bind(r.id)
    .fetch_all(conn)
    .await
}

/// The sets of roles the active members of `tenant` hold.
pub(super) async fn role_sets(
    conn: &mut PgConnection,
    memberships: &str,
    tenant: Uuid,
) -> Result<Vec<Vec<String>>, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT DISTINCT roles FROM {memberships} WHERE tenant_id = $1 AND status = 'active'"
    ))
    .bind(tenant)
    .fetch_all(conn)
    .await
}

/// The names of the callers `ids`.
pub(super) async fn names(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, String>, sqlx::Error> {
    let rows = sqlx::query_as("SELECT id, name FROM principal_info WHERE id = ANY($1)")
        .bind(ids)
        .fetch_all(conn)
        .await?;
    Ok(rows.into_iter().collect())
}

//! Grants and custom roles on PostgreSQL.

use std::collections::HashMap;

use sqlx::PgConnection;
use uuid::Uuid;

use super::{GrantRow, RecordRef};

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

/// Make the grant `g`; its id. An app without groups of callers has no columns
/// for one.
pub(super) async fn insert(
    conn: &mut PgConnection,
    grants: &str,
    with_groups: bool,
    g: &GrantRow<'_>,
    recipient: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let (columns, values) = match with_groups {
        true => (", group_type, group_id", ", $9, $10"),
        false => ("", ""),
    };
    let sql = format!(
        "INSERT INTO {grants} (tenant_id, \"grant\", role_id, principal_kind, principal_id, resource_type, resource_id, expires_at{columns})
         SELECT $1, $2, $3, $4, $5, $6, $7, $8{values} WHERE EXISTS ({recipient}) RETURNING id"
    );
    let insert = sqlx::query_scalar(&sql)
        .bind(g.tenant)
        .bind(g.template)
        .bind(g.role)
        .bind(g.principal.map(|p| &p.model))
        .bind(g.principal.map(|p| p.id))
        .bind(&g.resource.model)
        .bind(g.resource.id)
        .bind(g.expires_at);
    let insert = match with_groups {
        true => insert
            .bind(g.group.map(|r| &r.model))
            .bind(g.group.map(|r| r.id)),
        false => insert,
    };
    insert.fetch_optional(conn).await
}

/// The model and id of the record the grant `id` of `tenant` points at.
pub(super) async fn resource(
    conn: &mut PgConnection,
    grants: &str,
    tenant: Uuid,
    id: Uuid,
) -> Result<Option<(String, Uuid)>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT resource_type, resource_id FROM {grants} WHERE id = $1 AND tenant_id = $2"
    ))
    .bind(id)
    .bind(tenant)
    .fetch_optional(conn)
    .await
}

/// Delete the row `id` of `tenant` from `table`: whether there was one.
pub(super) async fn delete(
    conn: &mut PgConnection,
    table: &str,
    tenant: Uuid,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query(&format!(
        "DELETE FROM {table} WHERE id = $1 AND tenant_id = $2"
    ))
    .bind(id)
    .bind(tenant)
    .execute(conn)
    .await
    .map(|r| r.rows_affected() > 0)
}

/// Run `sql`, which deletes the grants that name record `id` of `model`.
pub(super) async fn forget(
    conn: &mut PgConnection,
    sql: &str,
    model: &str,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(sql)
        .bind(model)
        .bind(id)
        .execute(conn)
        .await
        .map(drop)
}

/// Make a custom role of `templates`; its id.
pub(super) async fn insert_role(
    conn: &mut PgConnection,
    roles: &str,
    bundles: &str,
    tenant: Uuid,
    name: &str,
    templates: &[String],
) -> Result<Uuid, sqlx::Error> {
    let id = sqlx::query_scalar(&format!(
        "INSERT INTO {roles} (tenant_id, name) VALUES ($1, $2) RETURNING id"
    ))
    .bind(tenant)
    .bind(name)
    .fetch_one(&mut *conn)
    .await?;
    let bundle = format!("INSERT INTO {bundles} (role_id, \"grant\") VALUES ($1, $2)");
    for template in templates {
        sqlx::query(&bundle)
            .bind(id)
            .bind(template)
            .execute(&mut *conn)
            .await?;
    }
    Ok(id)
}

/// Delete what hangs on the custom role `id` of `tenant`: the grants of it,
/// and the templates it bundles.
pub(super) async fn empty_role(
    conn: &mut PgConnection,
    grants: &str,
    bundles: &str,
    tenant: Uuid,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "DELETE FROM {grants} WHERE role_id = $1 AND tenant_id = $2"
    ))
    .bind(id)
    .bind(tenant)
    .execute(&mut *conn)
    .await?;
    sqlx::query(&format!("DELETE FROM {bundles} WHERE role_id = $1"))
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

//! Grants and custom roles on SQLite.

use std::collections::HashMap;

use proton_core::schema::{FieldType, Model, Scalar};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{GrantRow, RecordRef};

/// The grants of `tenant` on the record `r`, as JSON objects: each column of
/// `grant`, the app's grant model, as PostgreSQL's `to_jsonb` gives it, with
/// ids as text.
pub(super) async fn on_record(
    conn: &mut SqliteConnection,
    grant: &Model,
    tenant: Uuid,
    r: &RecordRef,
) -> Result<Vec<serde_json::Value>, sqlx::Error> {
    let columns = grant
        .fields
        .values()
        .filter(|f| !matches!(f.ty, FieldType::Many { .. }))
        .map(|f| {
            let c = proton_core::sql::ident(&f.column);
            match f.ty {
                FieldType::Ref { .. }
                | FieldType::PrincipalRef
                | FieldType::Scalar {
                    scalar: Scalar::Uuid,
                } => format!("'{}', atom_text(g.{c})", f.column),
                _ => format!("'{}', g.{c}", f.column),
            }
        });
    let pairs: Vec<String> = std::iter::once("'id', atom_text(g.id)".to_string())
        .chain(columns)
        .collect();
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT json_object({}) FROM {} g
         WHERE g.tenant_id = $1 AND g.resource_type = $2 AND g.resource_id = $3 ORDER BY g.id",
        pairs.join(", "),
        proton_core::sql::ident(&grant.table)
    ))
    .bind(tenant)
    .bind(&r.model)
    .bind(r.id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|s| serde_json::from_str(s).ok())
        .collect())
}

/// The sets of roles the active members of `tenant` hold.
pub(super) async fn role_sets(
    conn: &mut SqliteConnection,
    memberships: &str,
    tenant: Uuid,
) -> Result<Vec<Vec<String>>, sqlx::Error> {
    let sets: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT roles FROM {memberships} WHERE tenant_id = $1 AND status = 'active'"
    ))
    .bind(tenant)
    .fetch_all(conn)
    .await?;
    Ok(sets
        .iter()
        .map(|s| serde_json::from_str(s).unwrap_or_default())
        .collect())
}

/// The names of the callers `ids`.
pub(super) async fn names(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, String>, sqlx::Error> {
    let mut names = HashMap::new();
    for id in ids {
        let name: Option<String> =
            sqlx::query_scalar("SELECT name FROM principal_info WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?;
        names.extend(name.map(|n| (*id, n)));
    }
    Ok(names)
}

/// Make the grant `g`; its id. An app without groups of callers has no columns
/// for one.
pub(super) async fn insert(
    conn: &mut SqliteConnection,
    grants: &str,
    with_groups: bool,
    g: &GrantRow<'_>,
    recipient: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let (columns, values, group) = match with_groups {
        true => (
            ", group_type, group_id",
            ", $9, $10",
            " AND group_type IS NOT DISTINCT FROM $9 AND group_id IS NOT DISTINCT FROM $10",
        ),
        false => ("", "", ""),
    };
    let renew = format!(
        "UPDATE {grants} SET expires_at = $8
         WHERE tenant_id = $1 AND resource_type = $6 AND resource_id = $7
           AND \"grant\" IS NOT DISTINCT FROM $2 AND role_id IS NOT DISTINCT FROM $3
           AND principal_kind IS NOT DISTINCT FROM $4 AND principal_id IS NOT DISTINCT FROM $5{group}
           AND EXISTS ({recipient}) RETURNING id"
    );
    let insert = format!(
        "INSERT INTO {grants} (tenant_id, \"grant\", role_id, principal_kind, principal_id, resource_type, resource_id, expires_at{columns})
         SELECT $1, $2, $3, $4, $5, $6, $7, $8{values} WHERE EXISTS ({recipient}) RETURNING id"
    );
    for sql in [renew, insert] {
        let write = sqlx::query_scalar(&sql)
            .bind(g.tenant)
            .bind(g.template)
            .bind(g.role)
            .bind(g.principal.map(|p| &p.model))
            .bind(g.principal.map(|p| p.id))
            .bind(&g.resource.model)
            .bind(g.resource.id)
            .bind(g.expires_at);
        let write = match with_groups {
            true => write
                .bind(g.group.map(|r| &r.model))
                .bind(g.group.map(|r| r.id)),
            false => write,
        };
        let ids: Vec<Uuid> = write.fetch_all(&mut *conn).await?;
        if let Some(id) = ids.into_iter().min() {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// The model and id of the record the grant `id` of `tenant` points at.
pub(super) async fn resource(
    conn: &mut SqliteConnection,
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
    conn: &mut SqliteConnection,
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

/// The ids `sql` selects of the records that reference record `id`.
pub(super) async fn ids(
    conn: &mut SqliteConnection,
    sql: &str,
    id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(sql).bind(id).fetch_all(conn).await
}

/// Run `sql`, which deletes the grants that name record `id` of `model`.
pub(super) async fn forget(
    conn: &mut SqliteConnection,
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

/// Take back the grant `id` of `tenant`, with any other that gives the same to
/// the same (two made at once): access that was taken back must not stay.
pub(super) async fn revoke(
    conn: &mut SqliteConnection,
    grants: &str,
    with_groups: bool,
    tenant: Uuid,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    let group = match with_groups {
        true => {
            " AND g.group_type IS NOT DISTINCT FROM o.group_type
              AND g.group_id IS NOT DISTINCT FROM o.group_id"
        }
        false => "",
    };
    sqlx::query(&format!(
        "DELETE FROM {grants} WHERE id IN (
           SELECT o.id FROM {grants} g JOIN {grants} o
             ON o.tenant_id = g.tenant_id AND o.resource_type = g.resource_type
            AND o.resource_id = g.resource_id
            AND g.\"grant\" IS NOT DISTINCT FROM o.\"grant\"
            AND g.role_id IS NOT DISTINCT FROM o.role_id
            AND g.principal_kind IS NOT DISTINCT FROM o.principal_kind
            AND g.principal_id IS NOT DISTINCT FROM o.principal_id{group}
           WHERE g.id = $1 AND g.tenant_id = $2)"
    ))
    .bind(id)
    .bind(tenant)
    .execute(conn)
    .await
    .map(|done| done.rows_affected() > 0)
}

/// Make a custom role of `templates`; its id.
pub(super) async fn insert_role(
    conn: &mut SqliteConnection,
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
    conn: &mut SqliteConnection,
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

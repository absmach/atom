//! Grants and custom roles on SQLite.

use std::collections::HashMap;

use proton_core::schema::{FieldType, Model, Scalar};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::RecordRef;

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

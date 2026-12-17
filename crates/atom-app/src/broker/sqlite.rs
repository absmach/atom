//! Finding the record a topic addresses, on SQLite.

use proton_core::schema::Model;
use proton_core::sql::ident;
use sqlx::SqlitePool;
use uuid::Uuid;

/// The records of `m`, two at most, whose `column` (the id when none) reads
/// `value`, in `tenant` when given: each its id and its tenant. Ids are
/// blobs, compared as text, as PostgreSQL does.
pub(super) async fn locate(
    pool: &SqlitePool,
    m: &Model,
    column: Option<&str>,
    value: &str,
    tenant: Option<Uuid>,
) -> Result<Vec<(Uuid, Option<Uuid>)>, sqlx::Error> {
    let tenant_of = super::tenant_column(m).unwrap_or_else(|| "NULL".into());
    let read = match column {
        None => "atom_text(t.id)".to_string(),
        Some(c) => format!("t.{c}"),
    };
    sqlx::query_as(&format!(
        "SELECT t.id, {tenant_of} FROM {} t
         WHERE {read} = $1 AND ($2 IS NULL OR {tenant_of} = $2){} LIMIT 2",
        ident(&m.table),
        super::and_live(m)
    ))
    .bind(value)
    .bind(tenant)
    .fetch_all(pool)
    .await
}

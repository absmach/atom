//! Finding the record a topic addresses, on PostgreSQL.

use proton_core::schema::Model;
use proton_core::sql::ident;
use sqlx::PgPool;
use uuid::Uuid;

/// The records of `m`, two at most, whose `column` (the id when none) reads
/// `value`, in `tenant` when given: each its id and its tenant.
pub(super) async fn locate(
    pool: &PgPool,
    m: &Model,
    column: Option<&str>,
    value: &str,
    tenant: Option<Uuid>,
) -> Result<Vec<(Uuid, Option<Uuid>)>, sqlx::Error> {
    let tenant_of = super::tenant_column(m).unwrap_or_else(|| "NULL::uuid".into());
    sqlx::query_as(&format!(
        "SELECT t.id, {tenant_of} FROM {} t
         WHERE t.{}::text = $1 AND ($2::uuid IS NULL OR {tenant_of} = $2){} LIMIT 2",
        ident(&m.table),
        column.unwrap_or("id"),
        super::and_live(m)
    ))
    .bind(value)
    .bind(tenant)
    .fetch_all(pool)
    .await
}

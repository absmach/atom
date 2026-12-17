//! Alias lookups on SQLite.

use sqlx::SqlitePool;
use uuid::Uuid;

/// The tenant `id`, if it is active.
pub(super) async fn active_tenant(
    pool: &SqlitePool,
    id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM tenants WHERE id = $1 AND status = 'active' AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub(super) async fn active_tenant_by_alias(
    pool: &SqlitePool,
    alias: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM tenants
         WHERE lower(alias) = lower($1) AND status = 'active' AND deleted_at IS NULL",
    )
    .bind(alias)
    .fetch_optional(pool)
    .await
}

/// The entity of `tenant`, or the global one, whose alias is `alias`, in
/// lower case.
pub(super) async fn entity(
    pool: &SqlitePool,
    tenant: Option<Uuid>,
    alias: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM entities
         WHERE tenant_id IS NOT DISTINCT FROM $1 AND lower(alias) = $2 AND deleted_at IS NULL",
    )
    .bind(tenant)
    .bind(alias)
    .fetch_optional(pool)
    .await
}

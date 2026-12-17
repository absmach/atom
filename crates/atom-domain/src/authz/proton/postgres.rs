//! What a check looks up on PostgreSQL.

use sqlx::PgPool;
use uuid::Uuid;

/// The kind and tenant of the caller `id`.
pub(super) async fn caller(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<(String, Option<Uuid>)>, sqlx::Error> {
    sqlx::query_as("SELECT kind, tenant_id FROM entities WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// The tenant of the API endpoint `id`, `Some(None)` for a platform-wide one.
pub(super) async fn endpoint_tenant(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    sqlx::query_scalar("SELECT tenant_id FROM api_endpoints WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

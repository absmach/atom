//! Platform roles on PostgreSQL.

use sqlx::PgPool;
use uuid::Uuid;

use super::PlatformRole;

pub(super) async fn list(
    pool: &PgPool,
    principal: Option<Uuid>,
) -> Result<Vec<PlatformRole>, sqlx::Error> {
    sqlx::query_as(
        "SELECT principal_id, role, managed_by, created_at FROM platform_roles
         WHERE ($1::uuid IS NULL OR principal_id = $1) ORDER BY principal_id, role",
    )
    .bind(principal)
    .fetch_all(pool)
    .await
}

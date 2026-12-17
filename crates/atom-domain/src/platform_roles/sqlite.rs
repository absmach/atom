//! Platform roles on SQLite.

use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use super::PlatformRole;

pub(super) async fn list(
    pool: &SqlitePool,
    principal: Option<Uuid>,
) -> Result<Vec<PlatformRole>, sqlx::Error> {
    sqlx::query_as(
        "SELECT principal_id, role, managed_by, created_at FROM platform_roles
         WHERE ($1 IS NULL OR principal_id = $1) ORDER BY principal_id, role",
    )
    .bind(principal)
    .fetch_all(pool)
    .await
}

/// Whether a row was added.
pub(super) async fn insert(
    conn: &mut SqliteConnection,
    principal: Uuid,
    role: &str,
    managed_by: Option<&str>,
) -> Result<bool, sqlx::Error> {
    sqlx::query(
        "INSERT INTO platform_roles (principal_id, role, managed_by) VALUES ($1, $2, $3)
         ON CONFLICT (principal_id, role) DO NOTHING",
    )
    .bind(principal)
    .bind(role)
    .bind(managed_by)
    .execute(conn)
    .await
    .map(|r| r.rows_affected() == 1)
}

/// What provisions the role `principal` holds, if anything does; `None` when
/// it does not hold it.
pub(super) async fn managed_by(
    conn: &mut SqliteConnection,
    principal: Uuid,
    role: &str,
) -> Result<Option<Option<String>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT managed_by FROM platform_roles WHERE principal_id = $1 AND role = $2",
    )
    .bind(principal)
    .bind(role)
    .fetch_optional(conn)
    .await
}

pub(super) async fn delete(
    conn: &mut SqliteConnection,
    principal: Uuid,
    role: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM platform_roles WHERE principal_id = $1 AND role = $2")
        .bind(principal)
        .bind(role)
        .execute(conn)
        .await
        .map(|_| ())
}

pub(super) async fn set_managed_by(
    conn: &mut SqliteConnection,
    principal: Uuid,
    role: &str,
    managed_by: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE platform_roles SET managed_by = $3 WHERE principal_id = $1 AND role = $2")
        .bind(principal)
        .bind(role)
        .bind(managed_by)
        .execute(conn)
        .await
        .map(|_| ())
}

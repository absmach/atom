use crate::error::{db_err, AppError};
use sqlx::SqliteConnection as Connection;
use uuid::Uuid;

pub(super) async fn locked_marker(
    conn: &mut Connection,
    table: &'static str,
    id: Uuid,
) -> Result<Option<Option<String>>, AppError> {
    let sql = match table {
        "entities" => "SELECT managed_by FROM entities WHERE id = $1",
        "credentials" => "SELECT managed_by FROM credentials WHERE id = $1",
        "tenants" => "SELECT managed_by FROM tenants WHERE id = $1",
        "principal_groups" => "SELECT managed_by FROM principal_groups WHERE id = $1",
        _ => {
            return Err(AppError::Internal(anyhow::anyhow!(
                "ensure_not_config_managed_in_tx called with unknown or non-lockable table {table}"
            )))
        }
    };
    let managed_by: Option<Option<String>> = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)?;
    Ok(managed_by)
}

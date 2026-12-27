//! Native sqlite storage for the administrative listings.
use super::*;
use sqlx::Row;

pub(super) async fn audit_logs(
    pool: &sqlx::SqlitePool,
    params: crate::models::access::AuditQuery,
    allowed_tenant_ids: Option<Vec<Uuid>>,
) -> Result<AuditLogResponse, AppError> {
    let limit = params.limit.clamp(1, 200);
    let offset = params.offset.max(0);
    let items = sqlx::query_as::<_, AuditLogItem>(
        r#"SELECT id, actor_entity_id, tenant_id, target_kind, target_id, event, outcome, details, created_at
           FROM audit_logs
           WHERE ($1 IS NULL OR actor_entity_id = $1)
             AND ($2 IS NULL OR event = $2)
             AND ($3 IS NULL OR outcome = $3)
             AND ($4 IS NULL OR created_at >= $4)
             AND ($5 IS NULL OR created_at < $5)
             AND ($6 IS NULL OR tenant_id = $6)
             AND ($7 IS NULL OR tenant_id IN (SELECT unhex(value) FROM json_each($7)))
             AND ($8 IS NULL OR target_kind = $8)
             AND ($9 IS NULL OR target_id = $9)
           ORDER BY created_at DESC, id
           LIMIT $10 OFFSET $11"#,
    )
    .bind(params.actor_entity_id)
    .bind(params.event.clone())
    .bind(params.outcome.clone())
    .bind(params.from.map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)))
    .bind(params.to.map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)))
    .bind(params.tenant_id)
    .bind(allowed_tenant_ids.as_deref().map(crate::db::native::uuid_array_json))
    .bind(params.target_kind.clone())
    .bind(params.target_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM audit_logs
           WHERE ($1 IS NULL OR actor_entity_id = $1)
             AND ($2 IS NULL OR event = $2)
             AND ($3 IS NULL OR outcome = $3)
             AND ($4 IS NULL OR created_at >= $4)
             AND ($5 IS NULL OR created_at < $5)
             AND ($6 IS NULL OR tenant_id = $6)
             AND ($7 IS NULL OR tenant_id IN (SELECT unhex(value) FROM json_each($7)))
             AND ($8 IS NULL OR target_kind = $8)
             AND ($9 IS NULL OR target_id = $9)"#,
    )
    .bind(params.actor_entity_id)
    .bind(params.event)
    .bind(params.outcome)
    .bind(
        params
            .from
            .map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)),
    )
    .bind(
        params
            .to
            .map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)),
    )
    .bind(params.tenant_id)
    .bind(
        allowed_tenant_ids
            .as_deref()
            .map(crate::db::native::uuid_array_json),
    )
    .bind(params.target_kind)
    .bind(params.target_id)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    Ok(AuditLogResponse { items, total })
}

pub(super) async fn expiring_credentials(
    pool: &sqlx::SqlitePool,
    params: ExpiringCredentialsQuery,
) -> Result<ExpiringCredentialsResponse, AppError> {
    let limit = params.limit.clamp(1, 200);
    let offset = params.offset.max(0);
    let days = params.days.max(0);
    let rows = sqlx::query(
        r#"SELECT c.id, c.entity_id, e.name AS entity_name, e.kind AS entity_kind,
                  c.kind, c.status, c.expires_at, c.created_at
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.status = 'active'
             AND c.expires_at IS NOT NULL
             AND c.expires_at <= atom_ts_add(now(), (CAST($1 AS REAL) * 86400))
             AND ($2 IS NULL OR c.entity_id = $2)
             AND ($3 IS NULL OR c.kind = $3)
           ORDER BY c.expires_at ASC, c.id
           LIMIT $4 OFFSET $5"#,
    )
    .bind(days.to_string())
    .bind(params.entity_id)
    .bind(params.kind)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM credentials c
           WHERE c.status = 'active'
             AND c.expires_at IS NOT NULL
             AND c.expires_at <= atom_ts_add(now(), (CAST($1 AS REAL) * 86400))
             AND ($2 IS NULL OR c.entity_id = $2)
             AND ($3 IS NULL OR c.kind = $3)"#,
    )
    .bind(days.to_string())
    .bind(params.entity_id)
    .bind(params.kind)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    let now = Utc::now();
    let items = rows
        .into_iter()
        .map(|row| {
            let expires_at = row.try_get("expires_at").map_err(db_err)?;
            Ok(ExpiringCredentialItem {
                id: row.try_get("id").map_err(db_err)?,
                entity_id: row.try_get("entity_id").map_err(db_err)?,
                entity_name: row.try_get("entity_name").map_err(db_err)?,
                entity_kind: row.try_get("entity_kind").map_err(db_err)?,
                kind: row.try_get::<CredentialKind, _>("kind").map_err(db_err)?,
                status: row.try_get("status").map_err(db_err)?,
                expires_at,
                days_remaining: (expires_at - now).num_days(),
                created_at: row.try_get("created_at").map_err(db_err)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(ExpiringCredentialsResponse { items, total })
}

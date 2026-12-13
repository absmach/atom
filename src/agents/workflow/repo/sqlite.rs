use super::*;
use sqlx::SqliteConnection;

pub(super) async fn lock_tenant(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
) -> Result<bool, AppError> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM tenants WHERE id=$1")
        .bind(tenant_id)
        .fetch_optional(conn)
        .await
        .map(|row| row.is_some())
        .map_err(db_err)
}

pub(super) async fn mailbox(
    conn: &mut SqliteConnection,
    scope: &Scope,
) -> Result<Option<String>, AppError> {
    sqlx::query_scalar(
        "SELECT ee.email FROM entity_emails ee
         JOIN entities e ON e.id=ee.entity_id
         JOIN tenant_memberships m ON m.entity_id=e.id AND m.tenant_id=$1
         JOIN tenants t ON t.id=m.tenant_id
         WHERE e.id=$2 AND e.kind='human' AND e.status='active' AND e.deleted_at IS NULL
           AND (e.tenant_id IS NULL OR e.tenant_id=t.id)
           AND m.status='active' AND t.status='active' AND t.deleted_at IS NULL
           AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL",
    )
    .bind(scope.tenant_id)
    .bind(scope.owner_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn definition(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<DefinitionRow>, AppError> {
    sqlx::query_as("SELECT * FROM agent_definitions WHERE id=$1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
}

pub(super) async fn definitions(
    conn: &mut SqliteConnection,
    scope: &Scope,
) -> Result<Vec<DefinitionRow>, AppError> {
    sqlx::query_as("SELECT * FROM agent_definitions WHERE tenant_id=$1 AND owner_id=$2 ORDER BY id")
        .bind(scope.tenant_id)
        .bind(scope.owner_id)
        .fetch_all(conn)
        .await
        .map_err(db_err)
}

pub(super) async fn due_definitions(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<Vec<DefinitionRow>, AppError> {
    sqlx::query_as(
        "SELECT * FROM agent_definitions WHERE paused=0 AND next_due<=$1 ORDER BY next_due,id LIMIT $2",
    )
    .bind(now)
    .bind(BATCH)
    .fetch_all(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn insert_definition(
    conn: &mut SqliteConnection,
    row: &DefinitionRow,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO agent_definitions (id,tenant_id,owner_id,version,paused,next_due,data)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(row.id)
    .bind(row.tenant_id)
    .bind(row.owner_id)
    .bind(row.version)
    .bind(row.paused)
    .bind(row.next_due)
    .bind(&row.data)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn update_definition(
    conn: &mut SqliteConnection,
    row: &DefinitionRow,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE agent_definitions SET version=$2,paused=$3,next_due=$4,data=$5 WHERE id=$1",
    )
    .bind(row.id)
    .bind(row.version)
    .bind(row.paused)
    .bind(row.next_due)
    .bind(&row.data)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn revoke_version(
    conn: &mut SqliteConnection,
    agent_id: Uuid,
    version: i64,
    now: i64,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE agent_attempts SET status='cancelled' WHERE status='running' AND run_id IN
         (SELECT id FROM agent_runs WHERE agent_id=$1 AND version=$2)",
    )
    .bind(agent_id)
    .bind(version)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE agent_actions SET status=CASE WHEN status IN ('awaiting_approval','approved') THEN 'cancelled' ELSE status END,
         updated_at=CASE WHEN status IN ('awaiting_approval','approved') THEN $3 ELSE updated_at END,
         data=json_remove(data,'$.preview') WHERE run_id IN
         (SELECT id FROM agent_runs WHERE agent_id=$1 AND version=$2)",
    )
    .bind(agent_id).bind(version).bind(now).execute(&mut *conn).await.map_err(db_err)?;
    sqlx::query(
        "UPDATE agent_runs SET status=CASE WHEN status IN ('queued','running','awaiting_approval','approved')
         THEN 'cancelled' ELSE status END, lease_until=NULL, credential_id=NULL, due_at=$3,
         data=json_remove(data,'$.source_ids','$.source_stamps','$.chunks','$.answer','$.citations')
         WHERE agent_id=$1 AND version=$2",
    )
    .bind(agent_id).bind(version).bind(i64::MAX).execute(conn).await.map_err(db_err)?;
    Ok(())
}

pub(super) async fn run(conn: &mut SqliteConnection, id: Uuid) -> Result<Option<RunRow>, AppError> {
    sqlx::query_as("SELECT * FROM agent_runs WHERE id=$1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
}

pub(super) async fn runs(
    conn: &mut SqliteConnection,
    definition: &DefinitionRow,
) -> Result<Vec<RunRow>, AppError> {
    sqlx::query_as(
        "SELECT * FROM agent_runs WHERE agent_id=$1 AND tenant_id=$2 AND owner_id=$3
         ORDER BY created_at DESC,id DESC LIMIT $4",
    )
    .bind(definition.id)
    .bind(definition.tenant_id)
    .bind(definition.owner_id)
    .bind(HISTORY_LIMIT)
    .fetch_all(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn insert_run(
    conn: &mut SqliteConnection,
    row: &RunRow,
    occurrence: Option<&str>,
) -> Result<bool, AppError> {
    let result = sqlx::query(
        "INSERT INTO agent_runs (id,agent_id,tenant_id,owner_id,version,status,created_at,due_at,occurrence,attempts,fence,data)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT (agent_id,occurrence) DO NOTHING",
    )
    .bind(row.id).bind(row.agent_id).bind(row.tenant_id).bind(row.owner_id).bind(row.version)
    .bind(&row.status).bind(row.created_at).bind(row.due_at).bind(occurrence).bind(row.attempts)
    .bind(row.fence).bind(&row.data).execute(conn).await.map_err(db_err)?;
    Ok(result.rows_affected() == 1)
}

pub(super) async fn update_run(conn: &mut SqliteConnection, row: &RunRow) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE agent_runs SET status=$2,due_at=$3,attempts=$4,fence=$5,lease_until=$6,credential_id=$7,data=$8
         WHERE id=$1",
    )
    .bind(row.id).bind(&row.status).bind(row.due_at).bind(row.attempts).bind(row.fence)
    .bind(row.lease_until).bind(row.credential_id).bind(&row.data)
    .execute(conn).await.map_err(db_err)?;
    Ok(())
}

pub(super) async fn claim_candidates(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<Vec<RunRow>, AppError> {
    sqlx::query_as(
        "SELECT r.* FROM agent_runs r WHERE r.status='queued' AND r.due_at<=$1
         AND NOT EXISTS (SELECT 1 FROM agent_runs active WHERE active.tenant_id=r.tenant_id AND active.status='running')
         ORDER BY r.due_at,r.id LIMIT $2",
    )
    .bind(now).bind(BATCH).fetch_all(conn).await.map_err(db_err)
}

pub(super) async fn tenant_running(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
) -> Result<bool, AppError> {
    sqlx::query_scalar::<_, i32>(
        "SELECT 1 FROM agent_runs WHERE tenant_id=$1 AND status='running' LIMIT 1",
    )
    .bind(tenant_id)
    .fetch_optional(conn)
    .await
    .map(|row| row.is_some())
    .map_err(db_err)
}

pub(super) async fn recoverable(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<Vec<RunRow>, AppError> {
    sqlx::query_as(
        "SELECT * FROM agent_runs WHERE status='running' AND lease_until<=$1 ORDER BY lease_until,id LIMIT $2",
    )
    .bind(now).bind(BATCH).fetch_all(conn).await.map_err(db_err)
}

pub(super) async fn privacy_due(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<Vec<RunRow>, AppError> {
    sqlx::query_as(
        "SELECT * FROM agent_runs WHERE status IN ('awaiting_approval','completed','approved',
         'dispatching','accepted','failed','outcome_unknown','rejected','expired','cancelled') AND due_at<=$1
         ORDER BY due_at,id LIMIT $2",
    )
    .bind(now).bind(BATCH).fetch_all(conn).await.map_err(db_err)
}

pub(super) async fn queue(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<(i64, Option<i64>), AppError> {
    sqlx::query_as(
        "SELECT COUNT(*),MIN(CASE WHEN due_at<=$1 THEN due_at END) FROM agent_runs WHERE status='queued'",
    )
    .bind(now)
    .fetch_one(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn add_attempt(
    conn: &mut SqliteConnection,
    row: &RunRow,
    now: i64,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO agent_attempts (run_id,fence,started_at,status) VALUES ($1,$2,$3,'running')",
    )
    .bind(row.id)
    .bind(row.fence)
    .bind(now)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn finish_attempt(
    conn: &mut SqliteConnection,
    row: &RunRow,
    status: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE agent_attempts SET status=$3 WHERE run_id=$1 AND fence=$2 AND status='running'",
    )
    .bind(row.id)
    .bind(row.fence)
    .bind(status)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn action(
    conn: &mut SqliteConnection,
    run_id: Uuid,
) -> Result<Option<ActionRow>, AppError> {
    sqlx::query_as("SELECT * FROM agent_actions WHERE run_id=$1")
        .bind(run_id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
}

pub(super) async fn insert_action(
    conn: &mut SqliteConnection,
    row: &ActionRow,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO agent_actions (id,run_id,status,expires_at,updated_at,data) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(row.id).bind(row.run_id).bind(&row.status).bind(row.expires_at).bind(row.updated_at).bind(&row.data)
    .execute(conn).await.map_err(db_err)?;
    Ok(())
}

pub(super) async fn update_action(
    conn: &mut SqliteConnection,
    row: &ActionRow,
) -> Result<(), AppError> {
    sqlx::query("UPDATE agent_actions SET status=$2,updated_at=$3,data=$4 WHERE id=$1")
        .bind(row.id)
        .bind(&row.status)
        .bind(row.updated_at)
        .bind(&row.data)
        .execute(conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn action_candidates(
    conn: &mut SqliteConnection,
    selection: ActionSelection,
    at: i64,
) -> Result<Vec<ActionRow>, AppError> {
    let sql = match selection {
        ActionSelection::Approved =>
            "SELECT * FROM agent_actions WHERE status='approved' AND expires_at>$1 ORDER BY updated_at,id LIMIT $2",
        ActionSelection::Expired =>
            "SELECT * FROM agent_actions WHERE status IN ('awaiting_approval','approved') AND expires_at<=$1
             ORDER BY expires_at,id LIMIT $2",
        ActionSelection::Uncertain =>
            "SELECT * FROM agent_actions WHERE status='dispatching' AND updated_at<=$1 ORDER BY updated_at,id LIMIT $2",
    };
    sqlx::query_as(sql)
        .bind(at)
        .bind(BATCH)
        .fetch_all(conn)
        .await
        .map_err(db_err)
}

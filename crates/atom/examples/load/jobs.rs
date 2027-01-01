//! What the app's jobs cost: to look for them while many wait, to start one in
//! each of many tenants, and how many a process runs.

use std::time::Instant;

use atom::{
    bootstrap,
    db::{on_pool, At, Database},
    jobs,
    state::AppState,
};
use atom_app::{jobs::Does, App};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::Client;

/// Jobs that run, and tenants the clock starts one in.
const RUN: usize = 10_000;

/// Starts `$name` on each record of `$from`, `$due` after now.
macro_rules! start {
    ($db:expr, $name:expr, $from:expr, $due:expr) => {{
        let sql = format!(
            "INSERT INTO jobs (name, target_id, tenant_id, due_at) SELECT $1, id, {}",
            $from
        );
        on_pool!($db, |pool| sqlx::query(&sql)
            .bind($name)
            .bind(At(Utc::now() + $due))
            .execute(pool)
            .await
            .map(drop))?;
        plain($db, "ANALYZE").await?;
    }};
}

pub async fn plain(db: &Database, sql: &str) -> Result<(), sqlx::Error> {
    on_pool!(db, |pool| sqlx::query(sql).execute(pool).await.map(drop))
}

/// Milliseconds of one look for jobs, and of taking one: the middle of many.
pub async fn looks(app: &App, db: &Database) -> anyhow::Result<f64> {
    let mut took = Vec::new();
    for _ in 0..200 {
        let began = Instant::now();
        app.tick(db).await?;
        app.take(db, Does::Operation, 4).await?;
        took.push(began.elapsed());
    }
    took.sort_unstable();
    Ok(took[took.len() / 2].as_secs_f64() * 1e3)
}

/// How long a person's own writes take until `stop`, one after another: the
/// middle and the 95th of a hundred, in milliseconds.
pub async fn beside(
    client: Client,
    token: String,
    body: Value,
    stop: CancellationToken,
) -> (f64, f64) {
    let mut took = Vec::new();
    while !stop.is_cancelled() {
        let began = Instant::now();
        let answer = client.post("/app/update", &token, &body).await;
        assert!(answer.is_ok_and(|(status, _)| status == 200), "a write");
        took.push(began.elapsed().as_secs_f64() * 1e3);
    }
    took.sort_by(f64::total_cmp);
    let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
    (at(0.5), at(0.95))
}

/// Run all that is due with the worker of one process: jobs a second.
async fn drained(state: &AppState, count: usize) -> anyhow::Result<f64> {
    let (stop, began) = (CancellationToken::new(), Instant::now());
    let worker = jobs::spawn_with_shutdown(state.clone(), stop.clone());
    loop {
        let left: i64 = on_pool!(state.pool(), |pool| sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs WHERE due_at <= $1 OR claim_id IS NOT NULL"
        )
        .bind(At(Utc::now()))
        .fetch_one(pool)
        .await)?;
        if left == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let rate = count as f64 / began.elapsed().as_secs_f64();
    stop.cancel();
    if let Some(worker) = worker {
        worker.await?;
    }
    Ok(rate)
}

/// `client` changes `record` as `token` while the jobs run.
pub async fn measure(
    state: &AppState,
    client: &Client,
    token: &str,
    record: Value,
) -> anyhow::Result<Value> {
    let app = atom_app::atom_project().map_err(|e| anyhow::anyhow!("{e}"))?;
    let db = state.pool();
    bootstrap::prepare_jobs(db, &state.config.signing_keys, app).await?;
    plain(db, "DELETE FROM jobs WHERE tenant_id IS NOT NULL").await?;
    let none = looks(app, db).await?;
    start!(
        db,
        "stamp",
        "tenant_id, $2 FROM document",
        Duration::days(300)
    );
    let waiting = looks(app, db).await?;

    // Due for long, of a tenant that is frozen.
    let frozen = Uuid::new_v4();
    on_pool!(db, |pool| sqlx::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, 'Frozen', 'frozen')"
    )
    .bind(frozen)
    .execute(pool)
    .await
    .map(drop))?;
    let of_frozen =
        format!("(SELECT t.id FROM tenants t WHERE t.name = 'Frozen'), $2 FROM page LIMIT {RUN}");
    start!(db, "stamp", of_frozen, Duration::days(-1));
    let behind_frozen = looks(app, db).await?;

    let notes = format!("tenant_id, $2 FROM note LIMIT {RUN}");
    start!(db, "stamp", notes, Duration::zero());
    // The frozen ones are not done: they are not counted.
    plain(
        db,
        "DELETE FROM jobs WHERE tenant_id = (SELECT id FROM tenants WHERE name = 'Frozen')",
    )
    .await?;
    let mut writes = Vec::new();
    let mut on_records = 0.0;
    // First alone, for two seconds.
    for run in [false, true] {
        let stop = CancellationToken::new();
        let (client, token, record) = (client.clone(), token.to_string(), record.clone());
        let person = tokio::spawn(beside(client, token, record, stop.clone()));
        match run {
            true => on_records = drained(state, RUN).await?,
            false => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
        }
        stop.cancel();
        writes.push(person.await?);
    }

    for from in (0..RUN).step_by(500) {
        on_pool!(db, |pool| {
            let mut query = sqlx::QueryBuilder::new("INSERT INTO tenants (id, name) ");
            query.push_values(from..from + 500, |mut b, n| {
                b.push_bind(Uuid::new_v4()).push_bind(format!("Tenant {n}"));
            });
            query.build().execute(pool).await.map(drop)
        })?;
    }
    on_pool!(db, |pool| sqlx::query(
        "UPDATE jobs SET due_at = $1 WHERE name = 'sweep'"
    )
    .bind(At(Utc::now()))
    .execute(pool)
    .await
    .map(drop))?;
    let began = Instant::now();
    app.tick(db).await?;
    let clock = began.elapsed().as_secs_f64() * 1e3;
    let in_tenants = drained(state, RUN).await?;
    Ok(json!({
        "look_ms": none, "look_with_future_jobs_ms": waiting,
        "look_behind_frozen_ms": behind_frozen, "clock_in_10000_tenants_ms": clock,
        "write_p50_p95_ms": writes[0], "write_beside_jobs_p50_p95_ms": writes[1],
        "jobs_per_second_beside_writes": on_records, "tenant_jobs_per_second": in_tenants,
    }))
}

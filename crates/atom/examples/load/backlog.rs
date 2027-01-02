//! Jobs when much goes on at once, or went wrong: who waits behind a tenant
//! with a backlog, what one job that starts many costs, a worker that is stopped,
//! jobs that fail, and what a month of failures leaves.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use atom::{
    db::{on_pool, At, Database},
    jobs,
    state::AppState,
};
use atom_app::App;
use chrono::Utc;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    jobs::{beside, looks, plain},
    world::World,
    Client,
};

/// Start `job` on `count` notes of the large tenant, or on all if it has fewer.
/// How many that were.
async fn start(state: &AppState, job: &str, count: usize) -> anyhow::Result<usize> {
    let started = on_pool!(state.pool(), |pool| {
        sqlx::query(
        "INSERT INTO jobs (name, target_id, tenant_id, due_at)
         SELECT $1, id, tenant_id, $2 FROM note
         WHERE tenant_id = (SELECT tenant_id FROM note GROUP BY tenant_id ORDER BY COUNT(*) DESC LIMIT 1)
         ORDER BY id LIMIT $3"
    )
    .bind(job)
    .bind(At(Utc::now()))
    .bind(count as i64)
    .execute(pool)
    .await
    .map(|done| done.rows_affected())
    })?;
    state.jobs.send_modify(|_| {});
    Ok(started as usize)
}

async fn number(db: &Database, sql: &str) -> Result<i64, sqlx::Error> {
    on_pool!(db, |pool| sqlx::query_scalar(sql).fetch_one(pool).await)
}

/// Jobs that are not done yet, of those that Atom still tries.
const LEFT: &str = "SELECT COUNT(*) FROM jobs WHERE failed_at IS NULL AND name <> 'sweep'";

/// Bytes of the whole database.
async fn bytes(db: &Database) -> Result<i64, sqlx::Error> {
    match db {
        Database::Postgres(_) => number(db, "SELECT pg_database_size(current_database())").await,
        Database::Sqlite(_) => {
            let sql = "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()";
            number(db, sql).await
        }
    }
}

/// A note in each of `count` tenants of their own.
async fn others(db: &Database, world: &World, count: usize) -> anyhow::Result<Vec<(Uuid, Uuid)>> {
    let mut all = Vec::new();
    for n in 0..count {
        let (tenant, note) = (Uuid::new_v4(), Uuid::new_v4());
        on_pool!(db, |pool| sqlx::query(
            "INSERT INTO tenants (id, name) VALUES ($1, $2)"
        )
        .bind(tenant)
        .bind(format!("Other {n} {tenant}"))
        .execute(pool)
        .await
        .map(drop))?;
        on_pool!(db, |pool| sqlx::query(
            "INSERT INTO note (id, tenant_id, owner_id, title, made) VALUES ($1, $2, $3, 'one', 0)"
        )
        .bind(note)
        .bind(tenant)
        .bind(world.member)
        .execute(pool)
        .await
        .map(drop))?;
        all.push((tenant, note));
    }
    Ok(all)
}

/// One tenant starts `count` of `job`. Meanwhile another one each half second
/// starts one: how many seconds each of those took, and the whole.
async fn behind(
    state: &AppState,
    job: &str,
    count: usize,
    others: &[(Uuid, Uuid)],
) -> anyhow::Result<Value> {
    let (db, stop) = (state.pool(), CancellationToken::new());
    let count = start(state, job, count).await?;
    let began = Instant::now();
    let worker = jobs::spawn_with_shutdown(state.clone(), stop.clone());
    let (mut waiting, mut took) = (HashMap::new(), Vec::new());
    let mut drained = None;
    let mut next = others.iter();
    let mut due = Instant::now() + Duration::from_millis(500);
    while drained.is_none() || !waiting.is_empty() {
        if drained.is_none() && due <= Instant::now() {
            due += Duration::from_millis(500);
            if let Some((tenant, note)) = next.next() {
                on_pool!(db, |pool| sqlx::query(
                    "INSERT INTO jobs (name, target_id, tenant_id, due_at) VALUES ($1, $2, $3, $4)"
                )
                .bind(job)
                .bind(*note)
                .bind(*tenant)
                .bind(At(Utc::now()))
                .execute(pool)
                .await
                .map(drop))?;
                state.jobs.send_modify(|_| {});
                waiting.insert(*tenant, Instant::now());
            }
        }
        let left: Vec<(Option<Uuid>, i64)> = on_pool!(db, |pool| sqlx::query_as(
            "SELECT tenant_id, COUNT(*) FROM jobs WHERE name = $1 GROUP BY tenant_id"
        )
        .bind(job)
        .fetch_all(pool)
        .await)?;
        let has = |id: &Uuid| left.iter().any(|(tenant, _)| *tenant == Some(*id));
        waiting.retain(|tenant, since: &mut Instant| {
            let still = has(tenant);
            if !still {
                took.push(since.elapsed().as_secs_f64());
            }
            still
        });
        if drained.is_none()
            && left
                .iter()
                .all(|(t, _)| t.is_some_and(|t| waiting.contains_key(&t)))
        {
            drained = Some(began.elapsed().as_secs_f64());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop.cancel();
    if let Some(worker) = worker {
        worker.await?;
    }
    took.sort_by(f64::total_cmp);
    Ok(json!({
        "jobs_of_one_tenant": count, "seconds_for_all": drained,
        "others": took.len(), "others_waited_p50_s": took.get(took.len() / 2),
        "others_waited_most_s": took.last(),
    }))
}

/// Run what is due until nothing of `left` is, beside the writes of a person.
async fn drained(
    state: &AppState,
    person: (&Client, &str, &Value),
    left: &str,
) -> anyhow::Result<Value> {
    let (stop, own) = (CancellationToken::new(), CancellationToken::new());
    let (client, token, record) = person;
    let writes = tokio::spawn(beside(
        client.clone(),
        token.into(),
        record.clone(),
        own.clone(),
    ));
    let began = Instant::now();
    let worker = jobs::spawn_with_shutdown(state.clone(), stop.clone());
    while number(state.pool(), left).await? > 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let seconds = began.elapsed().as_secs_f64();
    stop.cancel();
    own.cancel();
    if let Some(worker) = worker {
        worker.await?;
    }
    Ok(json!({ "seconds": seconds, "write_beside_p50_p95_ms": writes.await? }))
}

pub async fn measure(
    state: &AppState,
    world: &World,
    client: &Client,
    token: &str,
    record: &Value,
) -> anyhow::Result<Value> {
    let app: &App = atom_app::atom_project().map_err(|e| anyhow::anyhow!("{e}"))?;
    let db = state.pool();
    let person = (client, token, record);
    atom::bootstrap::prepare_jobs(db, &state.config.signing_keys, app).await?;
    plain(db, "DELETE FROM jobs WHERE tenant_id IS NOT NULL").await?;
    let others = others(db, world, 40).await?;

    let before = bytes(db).await?;
    let operations = behind(state, "stamp", 5_000, &others).await?;
    let grew = (bytes(db).await? - before) / operations["jobs_of_one_tenant"].as_i64().unwrap_or(1);
    let functions = behind(state, "tell", 800, &others).await?;

    // In each of twenty tenants, a job that makes 100 records, which each
    // start a job.
    for (tenant, _) in &others[..20] {
        on_pool!(db, |pool| sqlx::query(
            "INSERT INTO jobs (name, target_id, tenant_id, due_at) VALUES ('fan', $1, $1, $2)"
        )
        .bind(*tenant)
        .bind(At(Utc::now()))
        .execute(pool)
        .await
        .map(drop))?;
    }
    let fan = drained(state, person, LEFT).await?;

    // A worker that is stopped in the middle: what it had waits for the end of its
    // claim, and the next does the rest at once.
    let begun = start(state, "stamp", 3_000).await?;
    let worker = jobs::spawn_with_shutdown(state.clone(), CancellationToken::new());
    while number(db, LEFT).await? > begun as i64 / 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    if let Some(worker) = worker {
        worker.abort();
        let _ = worker.await;
    }
    let claimed = number(db, "SELECT COUNT(*) FROM jobs WHERE claim_id IS NOT NULL").await?;
    let free = "SELECT COUNT(*) FROM jobs WHERE claim_id IS NULL AND name = 'stamp'";
    let rest = drained(state, person, free).await?;
    plain(db, "DELETE FROM jobs WHERE name = 'stamp'").await?;

    // Each fails, and waits for its next attempt.
    let broken = start(state, "break", 2_000).await?;
    let fresh = "SELECT COUNT(*) FROM jobs WHERE name = 'break' AND attempts = 0";
    let failing = drained(state, person, fresh).await?;
    plain(db, "DELETE FROM jobs WHERE name = 'break'").await?;
    let churned = looks(app, db).await?;

    // Failures of more than a month ago.
    let before = bytes(db).await?;
    let notes = number(db, "SELECT COUNT(*) FROM note").await?;
    let mut old = 0;
    while old < 500_000 {
        on_pool!(db, |pool| sqlx::query(
            "INSERT INTO jobs (name, target_id, tenant_id, due_at, attempts, error, failed_at)
             SELECT $1, id, tenant_id, $2, 12, $3, $2 FROM note"
        )
        .bind(format!("old{old}"))
        .bind(At(Utc::now() - chrono::Duration::days(31)))
        .bind("the mail service did not answer in time. ".repeat(5))
        .execute(pool)
        .await
        .map(drop))?;
        old += notes;
    }
    let each = (bytes(db).await? - before) / old;
    let with_old = looks(app, db).await?;
    let listed = Instant::now();
    let failed = jobs::Filter {
        job: None,
        failed: Some(true),
        limit: None,
        offset: None,
    };
    app.shown(db, &failed).await?;
    let listed = listed.elapsed().as_secs_f64() * 1e3;
    let began = Instant::now();
    let forgotten = app.forget(db).await?;
    let forgetting = began.elapsed().as_secs_f64();
    Ok(json!({
        "operations_behind_a_backlog": operations, "database_bytes_for_each_job": grew,
        "functions_of_200_ms_behind_a_backlog": functions,
        "twenty_jobs_start_100_each": fan,
        "stopped_after_half_of": begun, "stopped_with": claimed, "rest_after_stop": rest,
        "failing_jobs": broken, "failing": failing, "look_after_all_this_ms": churned,
        "failed_long_ago": old, "bytes_each": each, "look_with_them_ms": with_old,
        "list_failed_ms": listed, "forgotten_at_once": forgotten, "in_seconds": forgetting,
    }))
}

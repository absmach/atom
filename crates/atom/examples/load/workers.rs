//! What servers that do the app's jobs cost: while there is nothing to do,
//! until they get a job, and how many they do.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::Context as _;
use atom::{
    db::{on_pool, At, Database},
    state::AppState,
};
use atom_app::jobs::Asks;
use chrono::Utc;
use serde_json::{json, Value};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::Client;

/// Who waits at the same time, and who works.
const WAIT: usize = 100;
const WORK: usize = 16;
const JOBS: usize = 5_000;

/// Start the job on `count` notes, `after` so many others, as a write does. How
/// many that were: there may be fewer.
async fn start(state: &AppState, count: usize, after: usize) -> anyhow::Result<usize> {
    let started = on_pool!(state.pool(), |pool| sqlx::query(
        "INSERT INTO jobs (name, target_id, tenant_id, due_at)
         SELECT 'index', id, tenant_id, $1 FROM note ORDER BY id LIMIT $2 OFFSET $3"
    )
    .bind(At(Utc::now()))
    .bind(count as i64)
    .bind(after as i64)
    .execute(pool)
    .await
    .map(|done| done.rows_affected()))?;
    state.jobs.send_modify(|_| {});
    Ok(started as usize)
}

/// Seconds of a processor the threads of this process used so far. Not from
/// `/proc/self/stat`, which counts in hundredths of a second.
fn used() -> f64 {
    let threads = std::fs::read_dir("/proc/self/task").into_iter().flatten();
    let spent = threads.flatten().filter_map(|thread| {
        let text = std::fs::read_to_string(thread.path().join("schedstat")).ok()?;
        text.split(' ').next()?.parse::<f64>().ok()
    });
    spent.sum::<f64>() / 1e9
}

async fn take(client: &Client, token: &str, wait: u64) -> Option<String> {
    let body = json!({ "jobs": ["index"], "wait": wait });
    let taken = client.post("/app/jobs/take", token, &body).await;
    let (status, said) = taken.expect("an answer");
    assert_eq!(status, 200, "{said}");
    said["job"]["claim"].as_str().map(String::from)
}

async fn done(client: &Client, token: &str, claim: String) {
    let body = json!({ "claim": claim });
    let said = client.post("/app/jobs/done", token, &body);
    assert_eq!(said.await.expect("an answer").0, 204);
}

/// Milliseconds of one look for a tenant that has no jobs, when all notes of
/// others have one that is due: at first, as the database knows the table from
/// before, and once it was analysed. With how many those are.
async fn look_beside(state: &AppState) -> anyhow::Result<([f64; 2], usize)> {
    let app = atom_app::atom_project().map_err(|e| anyhow::anyhow!("{e}"))?;
    let db = state.pool();
    let run =
        async |sql: &str| on_pool!(db, |pool| sqlx::raw_sql(sql).execute(pool).await.map(drop));
    if let Database::Postgres(_) = db {
        run("ALTER TABLE jobs SET (autovacuum_enabled = off)").await?;
    }
    // A few that wait for later are all that it knows of.
    start(state, 100, 0).await?;
    let later = At(Utc::now() + Duration::from_secs(3600));
    on_pool!(db, |pool| sqlx::query("UPDATE jobs SET due_at = $1")
        .bind(later)
        .execute(pool)
        .await
        .map(drop))?;
    run("ANALYZE").await?;
    let others = start(state, 1_000_000, 100).await?;
    let asks = Asks {
        who: Uuid::new_v4(),
        jobs: &[app.job("index").context("the job")?],
        tenant: Some(Uuid::new_v4()),
    };
    let mut both = [0.0; 2];
    for (n, look) in both.iter_mut().enumerate() {
        if n == 1 {
            run("ANALYZE").await?;
        }
        let mut took = Vec::new();
        for _ in 0..50 {
            let began = Instant::now();
            let found = app.take_for(db, &asks).await?;
            anyhow::ensure!(found.is_none(), "a job of another tenant");
            took.push(began.elapsed().as_secs_f64() * 1e3);
        }
        took.sort_by(f64::total_cmp);
        *look = took[took.len() / 2];
    }
    run("DELETE FROM jobs").await?;
    if let Database::Postgres(_) = db {
        run("ALTER TABLE jobs RESET (autovacuum_enabled)").await?;
    }
    Ok((both, others))
}

pub async fn measure(state: &AppState, client: &Client) -> anyhow::Result<Value> {
    let (worker, token) = client.person("load-worker").await?;
    on_pool!(state.pool(), |pool| sqlx::query(
        "INSERT INTO platform_roles (principal_id, role) VALUES ($1, 'load-worker')"
    )
    .bind(worker)
    .execute(pool)
    .await
    .map(drop))?;

    // Nothing to do, for ten seconds: with nobody there, and with many.
    let mut shares = Vec::new();
    let mut busiest = 0;
    let mut waiting = JoinSet::new();
    for waiters in [0, WAIT] {
        for _ in 0..waiters {
            let (client, token) = (client.clone(), token.clone());
            waiting.spawn(async move {
                let claim = take(&client, &token, 20).await;
                (claim.expect("a job"), Instant::now())
            });
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (began, before) = (Instant::now(), used());
        while began.elapsed() < Duration::from_secs(10) {
            let pool = state.pool();
            busiest = busiest.max(pool.size() as usize - pool.num_idle());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        shares.push((used() - before) / began.elapsed().as_secs_f64() * 100.0);
    }
    // Each of them gets one that starts now.
    let mut woke = Vec::new();
    for n in 0..WAIT {
        let began = Instant::now();
        start(state, 1, n).await?;
        let (claim, at) = waiting.join_next().await.expect("one of them")?;
        woke.push((at - began).as_secs_f64() * 1e3);
        done(client, &token, claim).await;
    }
    woke.sort_by(f64::total_cmp);

    let jobs = start(state, JOBS, 0).await?;
    let began = Instant::now();
    let mut working = JoinSet::new();
    let (ended, nothing) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    for _ in 0..WORK {
        let (client, token) = (client.clone(), token.clone());
        let (ended, nothing) = (ended.clone(), nothing.clone());
        working.spawn(async move {
            // Nobody leaves before all is done, whatever it is told.
            while ended.load(Ordering::Relaxed) < jobs {
                match take(&client, &token, 0).await {
                    Some(claim) => {
                        done(&client, &token, claim).await;
                        ended.fetch_add(1, Ordering::Relaxed);
                    }
                    None => _ = nothing.fetch_add(1, Ordering::Relaxed),
                }
            }
        });
    }
    while let Some(one) = working.join_next().await {
        one?;
    }
    let rate = jobs as f64 / began.elapsed().as_secs_f64();
    let (look, others) = look_beside(state).await?;
    Ok(json!({
        "look_for_one_tenant_ms_old_and_new_statistics": look, "beside_jobs_of_others": others,
        "waiting": WAIT, "cpu_percent_idle_and_waiting": shares, "most_connections_in_use": busiest,
        "given_p50_p95_ms": [woke[WAIT / 2], woke[WAIT * 95 / 100]],
        "told_there_is_nothing": nothing.load(Ordering::Relaxed),
        "servers": WORK, "jobs": jobs, "jobs_per_second": rate,
    }))
}

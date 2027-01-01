//! Runs the app's jobs, and shows who keeps Atom those that wait or failed.
//!
//! A job is a call of an operation as a service of Atom's own, on the same path
//! as a request: the callout on it is asked, the app's rules decide, and its
//! writes, events and history are those of any call. [`atom_app::jobs`] has
//! how one is started, taken and ended.

use std::time::{Duration, Instant};

pub use atom_app::jobs::Filter;
use atom_app::jobs::{account, drop_it, went_wrong, Taken};
use atom_app::operations::{Call, Fault};
use atom_app::{App, ListError, Who};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::authz::proton::{self, Check};
use crate::operation::callout;
use crate::{
    app, audit, auth::AuthContext, error::AppError, metrics, models::enums::AuditOutcome,
    state::AppState,
};

/// How many run at once in this process.
const AT_ONCE: usize = 4;
/// How soon a job is seen that nobody woke this process for: one whose time
/// has come, or that another process started and did not run.
const LOOK: Duration = Duration::from_secs(1);
/// The pause after the database did not answer.
const PAUSE: Duration = Duration::from_secs(5);
/// How often what failed long ago is looked for.
const TIDY: Duration = Duration::from_secs(3600);

fn project() -> Result<&'static App, AppError> {
    atom_app::atom_project()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom's Proton project: {e}")))
}

/// Run the app's jobs until `stop`, then end those under way. `None` for an
/// app that declares none: it costs nothing there.
pub fn spawn_with_shutdown(state: AppState, stop: CancellationToken) -> Option<JoinHandle<()>> {
    let app = project().ok().filter(|app| !app.jobs().is_empty())?;
    let tasks = state.background_tasks.clone();
    Some(tasks.spawn(async move {
        let mut running = JoinSet::new();
        let mut tidied: Option<Instant> = None;
        while !stop.is_cancelled() {
            if tidied.is_none_or(|at| at.elapsed() > TIDY) {
                tidied = Some(Instant::now());
                if let Err(e) = app.forget(state.pool()).await {
                    tracing::warn!("old jobs stay: {e}");
                }
            }
            let wait = match take(&state, app, AT_ONCE - running.len()).await {
                Ok(taken) => {
                    for job in taken {
                        let state = state.clone();
                        running.spawn(async move { one(&state, app, job).await });
                    }
                    LOOK
                }
                Err(e) => {
                    tracing::warn!("the app's jobs wait: {e}");
                    PAUSE
                }
            };
            tokio::select! {
                biased;
                _ = stop.cancelled() => {}
                // One ended: there is room for the next.
                Some(ended) = running.join_next() => {
                    if let Err(e) = ended {
                        tracing::error!("a job stopped half way: {e}");
                    }
                }
                _ = state.jobs.notified(), if running.len() < AT_ONCE => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
        while running.join_next().await.is_some() {}
    }))
}

/// Run as many of the jobs that are due as run at once: how many there were.
/// Tests drive the jobs with it, instead of waiting for the worker.
pub async fn pass(state: &AppState) -> Result<usize, AppError> {
    let app = project()?;
    let taken = take(state, app, AT_ONCE).await?;
    let count = taken.len();
    let mut running = JoinSet::new();
    for job in taken {
        let state = state.clone();
        running.spawn(async move { one(&state, app, job).await });
    }
    while running.join_next().await.is_some() {}
    Ok(count)
}

/// Up to `room` jobs to run now.
async fn take(state: &AppState, app: &App, room: usize) -> Result<Vec<Taken>, sqlx::Error> {
    if room == 0 {
        return Ok(Vec::new());
    }
    app.tick(state.pool()).await?;
    app.take(state.pool(), room).await
}

/// Why a job did nothing, and whether another attempt may go through.
struct Wrong {
    why: String,
    again: bool,
}

impl From<Fault> for Wrong {
    fn from(e: Fault) -> Self {
        // A refusal is an answer, and stays one. The tenant that was made
        // inactive since the job was taken is none: the job waits for it.
        let inactive = matches!(e, Fault::App(ListError::Inactive));
        Self {
            again: inactive || e.status() == 409 || e.status() >= 500,
            why: e.to_string(),
        }
    }
}

impl From<AppError> for Wrong {
    fn from(e: AppError) -> Self {
        Self {
            again: !matches!(e, AppError::Forbidden | AppError::Denied(_)),
            why: match &e {
                AppError::Internal(why) => format!("{why:#}"),
                _ => e.to_string(),
            },
        }
    }
}

/// Run one job, and keep what became of it.
async fn one(state: &AppState, app: &'static App, job: Taken) {
    let db = state.pool();
    let outcome = match run(state, app, &job).await {
        Ok(()) => "done",
        Err(wrong) => {
            // A job ends with its record. What it was refused is not asked
            // about then.
            let of = app.job(&job.name).map_or("", |of| of.model());
            let kept = match app.is_there(db, of, job.target).await {
                Ok(false) => drop_it(db, &job).await.map(|()| "gone"),
                Ok(true) => (went_wrong(db, &job, &wrong.why, wrong.again).await).map(|over| {
                    if over {
                        "failed"
                    } else {
                        "again"
                    }
                }),
                Err(e) => Err(e),
            };
            let why = &wrong.why;
            match &kept {
                Ok("failed") => {
                    tracing::error!(job = job.name, record = %job.target, "the job failed: {why}");
                    failed(state, &job).await;
                }
                Ok("gone") => {}
                Ok(_) => {
                    tracing::warn!(job = job.name, record = %job.target, "the job is tried again: {why}");
                }
                // Its claim ends, and it is taken again.
                Err(e) => tracing::error!(job = job.name, record = %job.target, "{why}; and {e}"),
            }
            kept.unwrap_or("again")
        }
    };
    metrics::record_job(&job.name, outcome);
}

async fn run(state: &AppState, app: &App, job: &Taken) -> Result<(), Wrong> {
    let of = app.job(&job.name).ok_or_else(|| Wrong {
        why: "proton.toml declares no such job".into(),
        again: false,
    })?;
    // Whoever had it before did not come back to say what went wrong.
    if job.attempts > atom_app::jobs::ATTEMPTS {
        return Err(Wrong {
            why: "Atom stopped each time it ran".into(),
            again: false,
        });
    }
    let (caller, input) = (account(&of.role), Map::new());
    let auth = AuthContext {
        entity_id: caller,
        tenant_id: None,
        session_id: None,
        credential_id: None,
        scoped: false,
        viewer: None,
        cache: state.cache.clone(),
    };
    callout(state, &auth, "appExecute", || {
        json!({"input": {"operation": of.run, "tenant_id": job.tenant, "id": job.target, "input": input}})
    })
    .await?;
    let call = Call {
        operation: &of.run,
        tenant: job.tenant,
        target: job.target,
        input: &input,
        retry_key: None,
        job: Some(job),
    };
    let who = Who {
        caller,
        token: None,
    };
    app::run(state, who, call).await??;
    Ok(())
}

/// Tell the history, and who listens to events, that nobody tries `job` again.
async fn failed(state: &AppState, job: &Taken) {
    let event = audit::AuditEvent {
        actor_entity_id: None,
        tenant_id: job.tenant,
        target_kind: Some("app_record"),
        target_id: Some(job.target),
        event: "app.job.fail",
        outcome: AuditOutcome::Error,
        details: json!({ "job": job.name, "started_by": job.actor, "attempts": job.attempts }),
    };
    audit::write(state.pool(), state.config.events.enabled(), event).await;
}

/// `GET /app/jobs`: the jobs that wait, run or failed, for who reads or
/// manages the platform. What went wrong is for who keeps the app.
pub async fn list(state: &AppState, auth: &AuthContext, of: Filter) -> Result<Value, AppError> {
    callout(state, auth, "appJobs", || json!({"input": &of})).await?;
    let may = |action| proton::allowed(state.pool(), auth, Check::platform(auth, action));
    if !may("read_platform").await? && !may("manage_platform").await? {
        return Err(AppError::Forbidden);
    }
    let items = project()?.shown(state.pool(), &of).await?;
    Ok(json!({ "items": items }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RetryRequest {
    job: String,
    /// The record it is on.
    id: Uuid,
}

/// `POST /app/jobs/retry`: have a job that failed run again, for who manages
/// the platform.
pub async fn retry(
    state: &AppState,
    auth: &AuthContext,
    req: RetryRequest,
) -> Result<(), AppError> {
    callout(state, auth, "appRetryJob", || json!({"input": &req})).await?;
    let db = state.pool();
    proton::require(db, auth, Check::platform(auth, "manage_platform")).await?;
    let app = project()?;
    if app.job(&req.job).is_none() {
        return Err(AppError::not_found(format!(
            "proton.toml declares no job `{}`",
            req.job
        )));
    }
    let mut tx = db.begin().await?;
    let tenant = app.run_again(&mut tx, &req.job, req.id).await?;
    let tenant = tenant.ok_or_else(|| AppError::not_found("no such job has failed"))?;
    let event = audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: tenant,
        target_kind: Some("app_record"),
        target_id: Some(req.id),
        event: "app.job.retry",
        outcome: AuditOutcome::Allow,
        details: json!({ "job": req.job }),
    };
    audit::commit_with_audit(db, tx, state.config.events.enabled(), &event).await?;
    state.jobs.notify_one();
    Ok(())
}

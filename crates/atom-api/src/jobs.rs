//! Runs the app's jobs, and shows who keeps Atom those that wait or failed.
//!
//! A job is a call of an operation as a service of Atom's own, on the same path
//! as a request: the callout on it is asked, the app's rules decide, and its
//! writes, events and history are those of any call. [`atom_app::jobs`] has
//! how one is started, taken and ended.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub use atom_app::jobs::Filter;
use atom_app::jobs::{
    drop_it, end, went_wrong, Asks, Claim, Does, Failed, Job, Outcome, Started, Taken, ATTEMPTS,
};
use atom_app::operations::{Call, Fault};
use atom_app::{App, ListError};
use futures_util::FutureExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::authz::proton::{self, Check};
use crate::operation::callout;
use crate::{
    app, audit, auth::AuthContext, error::AppError, functions, metrics,
    models::enums::AuditOutcome, state::AppState,
};

/// How many run at once in this process: of those that run an operation, which
/// keep the database busy, and of those that run a function, which mostly wait
/// for another service.
const AT_ONCE: [usize; 2] = [4, 16];
/// How long a server may wait for a job in one request. Less than what lies
/// between, such as a proxy, lets a request take.
const WAIT: Duration = Duration::from_secs(20);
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
    let mut woken = state.jobs.subscribe();
    Some(tasks.spawn(async move {
        let mut running = JoinSet::new();
        let mut busy = [0, 0];
        let mut tidied: Option<Instant> = None;
        while !stop.is_cancelled() {
            if tidied.is_none_or(|at| at.elapsed() > TIDY) {
                // What is left is for the next time around.
                let more = app.forget(state.pool()).await.unwrap_or_else(|e| {
                    tracing::warn!("old jobs stay: {e}");
                    false
                });
                tidied = (!more).then(Instant::now);
            }
            let room = [AT_ONCE[0] - busy[0], AT_ONCE[1] - busy[1]];
            let wait = match take(&state, app, room).await {
                Ok(taken) => {
                    for (lane, job) in taken {
                        let state = state.clone();
                        busy[lane] += 1;
                        running.spawn(async move {
                            let run = AssertUnwindSafe(one(&state, app, job)).catch_unwind();
                            (lane, run.await.is_ok())
                        });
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
                Some(Ok((lane, whole))) = running.join_next() => {
                    busy[lane] -= 1;
                    if !whole {
                        tracing::error!("a job stopped half way");
                    }
                }
                Ok(()) = woken.changed(), if busy != AT_ONCE => {}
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
    for (_, job) in taken {
        let state = state.clone();
        running.spawn(async move { one(&state, app, job).await });
    }
    while running.join_next().await.is_some() {}
    Ok(count)
}

/// The jobs to run now: up to `room` that run an operation, and up to as many
/// that run a function.
async fn take(
    state: &AppState,
    app: &App,
    room: [usize; 2],
) -> Result<Vec<(usize, Taken)>, sqlx::Error> {
    if app.tick(state.pool()).await? {
        // Servers of the app's own may wait for some of them.
        state.jobs.send_modify(|_| {});
    }
    let mut all = Vec::new();
    for (lane, room) in room.into_iter().enumerate() {
        let does = [Does::Operation, Does::Function][lane];
        let taken = app.take(state.pool(), does, room).await?;
        all.extend(taken.into_iter().map(|job| (lane, job)));
    }
    Ok(all)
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
    let Err(wrong) = run(state, app, &job).await else {
        return metrics::record_job(&job.name, "done");
    };
    match over(state, app, &job, &wrong, None).await {
        Ok(true) => {}
        // It was started again meanwhile.
        Ok(false) => metrics::record_job(&job.name, "again"),
        // Its claim ends, and it is taken again.
        Err(e) => {
            let why = &wrong.why;
            tracing::error!(job = job.name, record = %job.target, "{why}; and {e}");
            metrics::record_job(&job.name, "again");
        }
    }
}

async fn run(state: &AppState, app: &'static App, job: &Taken) -> Result<(), Wrong> {
    let of = app.job(&job.name);
    let (of, run) = (of.and_then(|of| Some((of, of.run.as_deref()?)))).ok_or_else(|| Wrong {
        why: "proton.toml declares no such job".into(),
        again: false,
    })?;
    // Whoever had it before did not come back to say what went wrong.
    if job.attempts > ATTEMPTS {
        return Err(Wrong {
            why: "Atom stopped each time it ran".into(),
            again: false,
        });
    }
    let (auth, input) = (functions::service(state, &of.role), Map::new());
    callout(state, &auth, "appExecute", || {
        json!({"input": {"operation": run, "tenant_id": job.tenant, "id": job.target, "input": input}})
    })
    .await?;
    let call = Call {
        operation: run,
        tenant: job.tenant,
        target: job.target,
        input: &input,
        retry_key: None,
        job: Some(job),
        ends: true,
        function: None,
    };
    let function = (app.operations().iter()).find(|o| o.name == run && o.outside.is_some());
    if let Some(function) = function {
        functions::call(state, &auth, function, call).await??;
        // What it did is done. One that started itself again keeps waiting.
        let ended = drop_it(state.pool(), job).await;
        return ended.map_err(|e| AppError::from(e).into());
    }
    app::run(state, app::who(&auth)?, call).await??;
    Ok(())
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
    state.jobs.send_modify(|_| {});
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TakeRequest {
    /// The names of the jobs that the server does.
    jobs: Vec<String>,
    /// Only in this tenant. Without it, in any.
    #[serde(default)]
    tenant_id: Option<Uuid>,
    /// How many seconds to wait for a job when there is none, 20 at most.
    /// Without it, none.
    #[serde(default)]
    wait: u64,
}

/// Those who wait for the same jobs, one behind the other. Only the first goes
/// on looking for one, however many they are.
type Lines = Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>;
static LINES: LazyLock<Lines> = LazyLock::new(Lines::default);

fn line(name: String) -> Arc<tokio::sync::Mutex<()>> {
    let mut all = LINES.lock().unwrap_or_else(PoisonError::into_inner);
    // Without those that nobody stands in any more.
    all.retain(|_, line| Arc::strong_count(line) > 1);
    all.entry(name).or_default().clone()
}

/// `POST /app/jobs/take`: give a server of the app's own a job to do, one that
/// is due, or wait a moment for it. Its claim ends by itself, and another gets
/// the job then.
pub async fn take_one(
    state: &AppState,
    auth: &AuthContext,
    req: TakeRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appTakeJob", || json!({"input": &req})).await?;
    let app = project()?;
    if let (Some(own), Some(named)) = (auth.tenant_id, req.tenant_id) {
        if own != named {
            return Err(AppError::Forbidden);
        }
    }
    let tenant = req.tenant_id.or(auth.tenant_id);
    if req.jobs.is_empty() {
        return Err(AppError::bad_request("jobs names those to take"));
    }
    let named = req.jobs.iter().map(|name| app.for_servers(name));
    // Which jobs there are is not for everybody either.
    let jobs: Vec<&Job> = named.collect::<Option<_>>().ok_or(AppError::Forbidden)?;
    let may = async || match app
        .may_take(state.pool(), app::who(auth)?, tenant, &jobs)
        .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(AppError::Forbidden),
        Err(e) => Err(app::list_error(e)),
    };
    may().await?;
    let until = tokio::time::Instant::now() + WAIT.min(Duration::from_secs(req.wait));
    let none = || Ok(json!({ "job": null }));
    let names: std::collections::BTreeSet<_> = req.jobs.iter().collect();
    let line = line(format!("{tenant:?} {names:?}"));
    let asks = Asks {
        who: auth.entity_id,
        jobs: &jobs,
        tenant,
    };
    let mut woken = state.jobs.subscribe();
    let mut first = None;
    loop {
        // Atom stops: what it gave now would be lost.
        if *woken.borrow_and_update() {
            return none();
        }
        if let Some((claim, job)) = next(state, app, &asks).await? {
            return Ok(json!({ "job": {
                "job": job.name, "id": job.target, "tenant_id": job.tenant, "run": job.run,
                "attempt": job.attempts, "started_by": job.actor,
                "claim": claim.to_string(), "expires_at": job.due_at,
            }}));
        }
        if until <= tokio::time::Instant::now() {
            return none();
        }
        if first.is_some() {
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(until) => return none(),
                _ = woken.changed() => {}
                _ = tokio::time::sleep(LOOK) => {}
            }
        } else {
            first = Some(match tokio::time::timeout_at(until, line.lock()).await {
                Ok(first) => first,
                Err(_) => return none(),
            });
        }
        // It may be allowed no more.
        may().await?;
    }
}

/// The next job that a server asked for and that there is still something to
/// do for.
async fn next(
    state: &AppState,
    app: &'static App,
    asks: &Asks<'_>,
) -> Result<Option<(Claim, Taken)>, AppError> {
    let db = state.pool();
    while let Some((claim, job)) = app.take_for(db, asks).await? {
        if ended(state, app, &job).await? {
            continue;
        }
        if job.attempts <= ATTEMPTS {
            return Ok(Some((claim, job)));
        }
        let wrong = Wrong {
            why: "no server said that it was done, each time it was taken".into(),
            again: false,
        };
        over(state, app, &job, &wrong, None).await?;
    }
    Ok(None)
}

/// A job went wrong. It waits for another attempt, or nobody tries it again,
/// which the history and who listens to events are told in the same
/// transaction. One whose record is gone ends. The server `by` says so, if one
/// had it. `false` when the job was not that one's any more.
async fn over(
    state: &AppState,
    app: &App,
    job: &Taken,
    wrong: &Wrong,
    by: Option<Uuid>,
) -> Result<bool, AppError> {
    let (db, why) = (state.pool(), &wrong.why);
    if ended(state, app, job).await? {
        return Ok(true);
    }
    let mut tx = db.begin().await?;
    match went_wrong(&mut tx, job, why, wrong.again).await? {
        Outcome::Lost => return Ok(false),
        Outcome::Again => {
            tx.commit().await?;
            tracing::warn!(job = job.name, record = %job.target, "the job is tried again: {why}");
            metrics::record_job(&job.name, "again");
        }
        Outcome::Failed(job) => {
            let event = failed(&job, by);
            audit::commit_with_audit(db, tx, state.config.events.enabled(), &event).await?;
            note(&job);
        }
    }
    Ok(true)
}

/// What the history says of a job that nobody tries again. The server `by` said
/// so, if one had it.
pub(crate) fn failed<'a>(job: &Failed, by: Option<Uuid>) -> audit::AuditEvent<'a> {
    audit::AuditEvent {
        actor_entity_id: by,
        tenant_id: job.tenant,
        target_kind: Some("app_record"),
        target_id: Some(job.target),
        event: "app.job.fail",
        outcome: AuditOutcome::Error,
        details: json!({ "job": job.name, "started_by": job.actor, "attempts": job.attempts }),
    }
}

/// The same for who watches Atom, once it is committed.
fn note(job: &Failed) {
    tracing::error!(job = job.name, record = %job.target, "the job failed: {}", job.why);
    metrics::record_job(&job.name, "failed");
}

/// What a write or an operation `started` is committed.
pub(crate) fn committed(state: &AppState, started: &Started) {
    if started.soon {
        state.jobs.send_modify(|_| {});
    }
    started.failed.iter().for_each(note);
}

/// Whether the record of `job` is gone. The job ends then.
async fn ended(state: &AppState, app: &App, job: &Taken) -> Result<bool, AppError> {
    let gone = app.gone(state.pool(), job).await?;
    if gone {
        drop_it(state.pool(), job).await?;
        metrics::record_job(&job.name, "gone");
    }
    Ok(gone)
}

/// The job that `auth` shows the live `claim` of, to go on with it: it has
/// ended when its record is gone.
pub(crate) async fn held(
    state: &AppState,
    auth: &AuthContext,
    claim: &str,
) -> Result<Taken, AppError> {
    let job = claimed(state, auth, claim).await?;
    match ended(state, project()?, &job).await? {
        true => Err(lost()),
        false => Ok(job),
    }
}

/// The job that `auth` shows the live `claim` of, if only to end it. Not one
/// that the app no longer has servers do: that waits for the app.
async fn claimed(state: &AppState, auth: &AuthContext, claim: &str) -> Result<Taken, AppError> {
    let claim: Claim = claim.parse().map_err(AppError::bad_request)?;
    let app = project()?;
    app.for_servers(&claim.job).ok_or_else(lost)?;
    let held = app.held(state.pool(), auth.entity_id, &claim).await?;
    held.ok_or_else(lost)
}

fn lost() -> AppError {
    AppError::conflict(ListError::Lost.to_string())
}

/// [`claimed`], by who may still take it.
async fn mine(state: &AppState, auth: &AuthContext, claim: &str) -> Result<Taken, AppError> {
    let job = claimed(state, auth, claim).await?;
    let app = project()?;
    let of = app.for_servers(&job.name).ok_or_else(lost)?;
    let who = app::who(auth)?;
    let may = app.may_take(state.pool(), who, job.tenant, &[of]).await;
    match may.map_err(app::list_error)? {
        true => Ok(job),
        false => Err(AppError::Forbidden),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRequest {
    /// The `claim` that came with the job.
    claim: String,
}

/// `POST /app/jobs/keep`: have the claim of a job last longer, for a server
/// that is not done yet.
pub async fn keep(
    state: &AppState,
    auth: &AuthContext,
    req: ClaimRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appKeepJob", || json!({"input": &req})).await?;
    let job = mine(state, auth, &req.claim).await?;
    if ended(state, project()?, &job).await? {
        return Err(lost());
    }
    let claim: Claim = req.claim.parse().map_err(AppError::bad_request)?;
    let until = project()?
        .keep(state.pool(), auth.entity_id, &claim)
        .await?;
    Ok(json!({ "expires_at": until.ok_or_else(lost)? }))
}

/// `POST /app/jobs/done`: a server has done a job. What it did may be to delete
/// the record.
pub async fn done(state: &AppState, auth: &AuthContext, req: ClaimRequest) -> Result<(), AppError> {
    callout(state, auth, "appDoneJob", || json!({"input": &req})).await?;
    let job = mine(state, auth, &req.claim).await?;
    let mut tx = state.pool().begin().await?;
    if !end(&mut tx, &job).await? {
        return Err(lost());
    }
    let event = audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: job.tenant,
        target_kind: Some("app_record"),
        target_id: Some(job.target),
        event: "app.job.done",
        outcome: AuditOutcome::Allow,
        details: json!({ "job": job.name, "started_by": job.actor, "attempts": job.attempts }),
    };
    audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &event).await?;
    metrics::record_job(&job.name, "done");
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FailRequest {
    /// The `claim` that came with the job.
    claim: String,
    /// What went wrong, for who keeps the app.
    error: String,
    /// `false` where another attempt is of no use: a person looks at it then.
    #[serde(default = "yes")]
    again: bool,
}

fn yes() -> bool {
    true
}

/// `POST /app/jobs/fail`: a server could not do a job. It is tried again after
/// a pause, as one that Atom runs.
pub async fn fail(state: &AppState, auth: &AuthContext, req: FailRequest) -> Result<(), AppError> {
    callout(state, auth, "appFailJob", || json!({"input": &req})).await?;
    let job = mine(state, auth, &req.claim).await?;
    let wrong = Wrong {
        why: req.error,
        again: req.again,
    };
    match over(state, project()?, &job, &wrong, Some(auth.entity_id)).await? {
        true => Ok(()),
        false => Err(lost()),
    }
}

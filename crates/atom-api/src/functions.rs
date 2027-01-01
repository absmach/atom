//! Runs the code of an app that calls other services: its functions, which are
//! called as operations are, and its hooks, which other services call.
//!
//! What such code reads and writes goes through [`crate::app`], as if its
//! caller had asked: with the same identity, token and tenant, the same rules,
//! callouts, events and history. It holds no connection to the database while
//! it waits for another service.
//!
//! What was sent to another service cannot be undone, so a call goes on to its
//! end when its caller has gone.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atom_app::functions::{Hook, Named, Outer, Outside, Request, Response, Run};
use atom_app::jobs::{account, Taken};
use atom_app::operations::{Call, Fault, Operation};
use atom_app::App;
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::app::{self, By};
use crate::{
    audit, auth::AuthContext, error::AppError, metrics, models::enums::AuditOutcome,
    state::AppState,
};

/// How many functions run at once in this process, and how many hooks. Each
/// waits for others most of its time, with an engine of its own. Those of jobs
/// are counted there.
static CALLS: Semaphore = Semaphore::const_new(64);
static HOOKS: Semaphore = Semaphore::const_new(16);
/// How long a call waits for its turn.
const TURN: Duration = Duration::from_secs(5);
/// What is left to the code once another service did not answer in time: to
/// write down that nobody knows.
const LEFT: Duration = Duration::from_secs(2);
/// The largest body a hook is sent.
pub const HEARD: usize = 1 << 20;

type Doing<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, Fault>> + Send + 'a>>;

/// One run of a function or a hook.
struct Work {
    name: String,
    handler: String,
    outside: &'static Outside,
    /// The record a function is called on, and its tenant. A hook has neither.
    on: Option<(Uuid, Option<Uuid>)>,
    given: Value,
    id: Uuid,
    job: Option<Taken>,
    time: Duration,
}

/// What the code reaches, for its caller.
struct Host {
    state: AppState,
    auth: AuthContext,
    app: &'static App,
    name: String,
    hosts: &'static [String],
    /// Its tenant. `None` for a hook, which is in that of each record.
    tenant: Option<Option<Uuid>>,
    job: Option<Taken>,
    until: Instant,
}

/// What is left of the time that a request of a client may take, which `began`
/// then, and a moment to answer in.
fn left(state: &AppState, began: Instant) -> Duration {
    let all = Duration::from_secs(state.config.http_server.request_timeout_secs);
    all.saturating_sub(began.elapsed() + Duration::from_secs(1))
}

/// Who a hook or a job runs as: the service that holds platform role `role`.
pub(crate) fn service(state: &AppState, role: &str) -> AuthContext {
    AuthContext {
        entity_id: account(role),
        cache: state.cache.clone(),
        ..AuthContext::default()
    }
}

async fn run(
    state: &AppState,
    auth: &AuthContext,
    app: &'static App,
    of: Work,
) -> Result<Value, Fault> {
    let code = state.operations.clone();
    let now = chrono::Utc::now().timestamp();
    let mut about = json!({
        "name": of.name, "caller": auth.entity_id, "id": of.id, "now": now,
        "attempt": of.job.as_ref().map_or(1, |job| job.attempts),
        "settings": (*code.all_settings()).clone(),
    });
    if let Some((target, tenant)) = of.on {
        about["target"] = json!(target);
        about["tenant"] = json!(tenant);
    }
    let name = of.name.clone();
    let host = Host {
        state: state.clone(),
        auth: auth.clone(),
        app,
        name: of.name,
        hosts: &of.outside.hosts,
        tenant: of.on.map(|(_, tenant)| tenant),
        job: of.job,
        until: Instant::now() + of.time,
    };
    let run = Run {
        about,
        given: of.given,
        secrets: code.secrets(of.outside),
        outer: Arc::new(host),
    };
    let (handler, time) = (of.handler, of.time);
    // On its own: who called may be gone before it is done.
    let work = state.background_tasks.spawn(async move {
        let done = tokio::time::timeout(time, code.call(&handler, run)).await;
        done.unwrap_or(Err(Fault::TimedOut))
    });
    let done = work.await;
    let done = done.unwrap_or_else(|e| Err(Fault::broken(format!("it stopped half way: {e}"))));
    metrics::record_function(
        &name,
        match &done {
            Ok(_) => "done",
            Err(e) if e.status() < 500 => "refused",
            Err(_) => "failed",
        },
    );
    done
}

/// What a caller, or the log, is told of a run that ended with `e`.
pub(crate) fn told(name: &str, e: Fault) -> AppError {
    match e {
        Fault::TimedOut => AppError::ServiceUnavailable(
            "the function took too long: what it has done until then stays".into(),
        ),
        Fault::Unreachable(why) => {
            tracing::warn!(function = name, "{why}");
            AppError::ServiceUnavailable("another service did not answer".into())
        }
        e => app::fault(name, e),
    }
}

/// Call the function `of`, for a caller or a job, and answer with the result
/// it declares, or with why it has none.
pub(crate) async fn call(
    state: &AppState,
    auth: &AuthContext,
    of: &'static Operation,
    call: Call<'_>,
) -> Result<Result<Value, Fault>, AppError> {
    let (app, began) = (app::app()?, Instant::now());
    let Some(outside) = &of.outside else {
        return Ok(Err(Fault::Unknown(of.name.clone())));
    };
    if let Err(why) = of.check(call.input) {
        return Ok(Err(Fault::Refused(why)));
    }
    let allowed = app.may(state.pool(), app::who(auth)?, of, &call).await;
    let event = |outcome, details| audit::AuditEvent {
        outcome,
        details,
        ..app::executed(auth.entity_id, &call, call.target, app::EXECUTE)
    };
    let (db, enabled) = (state.pool(), state.config.events.enabled());
    let allowed = match allowed {
        Ok(allowed) => allowed,
        Err(e) => return Ok(Err(Fault::App(e))),
    };
    if !allowed {
        let details = json!({ "operation": of.name });
        audit::write(db, enabled, event(AuditOutcome::Deny, details)).await;
        return Ok(Err(Fault::Forbidden));
    }
    let named = Named::of(auth.entity_id, &call);
    if let Some(named) = &named {
        if let Some(result) = named.answered(db).await.map_err(app::list_error)? {
            return Ok(Ok(result));
        }
    }
    // A server that calls it for its job is a caller as any other.
    let run_by = call.job.filter(|_| call.ends);
    let id = match (run_by, &named) {
        (Some(job), _) => job.id(),
        (None, Some(named)) => named.id(),
        (None, None) => Uuid::new_v4(),
    };
    // Before it starts, so that nothing is half done. Jobs have room of their own.
    let _turn = match run_by {
        Some(_) => None,
        None => Some(turn(&CALLS).await?),
    };
    let work = Work {
        name: of.name.clone(),
        handler: of.handler.to_string(),
        outside,
        on: Some((call.target, call.tenant)),
        given: Value::Object(call.input.clone()),
        id,
        job: call.job.cloned(),
        time: match run_by {
            Some(_) => atom_app::jobs::FUNCTION_TIME,
            None => left(state, began),
        },
    };
    let done = run(state, auth, app, work).await.and_then(|result| {
        let fits = atom_app::operations::fits(of, &result);
        fits.map(|()| result)
    });
    let mut details = json!({ "operation": of.name, "run": id });
    if let Some(job) = call.job {
        app::for_job(&mut details, job);
    }
    let outcome = match &done {
        Ok(_) => AuditOutcome::Allow,
        Err(_) => AuditOutcome::Error,
    };
    audit::write(db, enabled, event(outcome, details)).await;
    if let (Ok(result), Some(named)) = (&done, &named) {
        // It is done all the same: sent again, it is another try.
        if let Err(e) = named.answer(db, result).await {
            tracing::warn!(function = of.name, "its answer is not kept: {e}");
        }
    }
    Ok(done)
}

async fn turn(of: &'static Semaphore) -> Result<tokio::sync::SemaphorePermit<'static>, AppError> {
    match tokio::time::timeout(TURN, of.acquire()).await {
        Ok(Ok(turn)) => Ok(turn),
        Ok(Err(_)) | Err(_) => Err(AppError::ServiceUnavailable(
            "too much is under way: try again".into(),
        )),
    }
}

/// `POST /app/hooks/<name>`: what another service tells the app. Nobody is
/// signed in: the code of the hook checks who it is from, and until it has,
/// nothing is written down.
pub async fn heard(state: &AppState, name: &str, heard: Value) -> Result<Value, AppError> {
    app::unready(state).map_err(AppError::ServiceUnavailable)?;
    let (app, began) = (app::app()?, Instant::now());
    let of: &'static Hook = (app.hooks().iter().find(|of| of.name == name))
        .ok_or_else(|| AppError::not_found("no such hook"))?;
    let _turn = turn(&HOOKS).await?;
    let work = Work {
        name: of.name.clone(),
        handler: of.handler.to_string(),
        outside: &of.outside,
        on: None,
        given: heard,
        id: Uuid::new_v4(),
        job: None,
        time: left(state, began),
    };
    let done = run(state, &service(state, &of.role), app, work).await;
    done.map_err(|e| told(name, e))
}

impl Outer for Host {
    fn ask<'a>(&'a self, method: &'a str, args: Value) -> Doing<'a, Value> {
        Box::pin(self.asked(method, args))
    }

    fn fetch(&self, request: Request) -> Doing<'_, Response> {
        Box::pin(async move {
            let left = self.until.saturating_duration_since(Instant::now());
            let time = left.saturating_sub(LEFT);
            if time.is_zero() {
                return Err(Fault::TimedOut);
            }
            self.state.outbound.send(self.hosts, request, time).await
        })
    }
}

impl Host {
    /// The tenant to ask about record `id` of `model` in.
    async fn tenant(&self, model: &str, id: Uuid) -> Result<Option<Uuid>, Fault> {
        match self.tenant {
            Some(tenant) => Ok(tenant),
            None => {
                let home = self.app.home(self.state.pool(), model, id).await;
                home.map_err(|_| Fault::Database)?.ok_or(Fault::NotFound)
            }
        }
    }

    async fn asked(&self, method: &str, mut args: Value) -> Result<Value, Fault> {
        let (state, auth) = (&self.state, &self.auth);
        let model = args[0].as_str().unwrap_or_default().to_string();
        let id = |of: &Value| {
            let id = of.as_str().and_then(|id| id.parse::<Uuid>().ok());
            id.ok_or_else(|| Fault::Refused(format!("{method}: {of} is no id")))
        };
        // A query is one of the API, about this model in this tenant.
        let tenant = self.tenant.flatten();
        let query = |mut of: Value, more: Value| {
            let of = match of.as_object_mut() {
                Some(of) => of,
                None => return Err(Fault::Refused(format!("{method}: a query is an object"))),
            };
            of.extend([
                ("model".into(), json!(model)),
                ("tenant_id".into(), json!(tenant)),
            ]);
            if let Value::Object(more) = more {
                of.extend(more);
            }
            Ok(Value::Object(std::mem::take(of)))
        };
        let count = |found: &Value| found["items"][0]["count"].as_i64().unwrap_or(0);
        Ok(match method {
            "get" => {
                let id = id(&args[1])?;
                let tenant_id = self.tenant(&model, id).await?;
                let of = json!({ "model": model, "id": id, "tenant_id": tenant_id });
                app::get(state, auth, request(method, of)?)
                    .await
                    .map_err(said)?
            }
            "find" => {
                let (Some(field), Some(value)) = (args[1].as_str(), args[2].as_str()) else {
                    return Err(Fault::Refused("find: give a field and its text".into()));
                };
                match self.app.find(state.pool(), &model, field, value).await? {
                    None => Value::Null,
                    Some(id) => {
                        let args = json!([model, id]);
                        match Box::pin(self.asked("get", args)).await {
                            // Not the service's to read.
                            Err(Fault::NotFound) => Value::Null,
                            found => found?,
                        }
                    }
                }
            }
            "list" => {
                let of = query(args[1].take(), Value::Null)?;
                let mut found = app::list(state, auth, request(method, of)?)
                    .await
                    .map_err(said)?;
                found["items"].take()
            }
            "exists" => {
                let of = query(args[1].take(), json!({ "limit": 1, "fields": ["id"] }))?;
                let found = app::list(state, auth, request(method, of)?)
                    .await
                    .map_err(said)?;
                json!(found["items"].as_array().is_some_and(|all| !all.is_empty()))
            }
            "count" => {
                let of = query(args[1].take(), Value::Null)?;
                let found = app::summary(state, auth, request(method, of)?);
                json!(count(&found.await.map_err(said)?))
            }
            "summary" => {
                let of = query(args[1].take(), Value::Null)?;
                let found = app::summary(state, auth, request(method, of)?);
                found.await.map_err(said)?["items"].take()
            }
            "run" => {
                let id = id(&args[1])?;
                let of = model.split('.').next().unwrap_or_default();
                let of = json!({
                    "operation": model, "id": id, "input": args[2].take(),
                    "retry_key": args[3].take(), "tenant_id": self.tenant(of, id).await?,
                });
                let by = By {
                    job: self.job.as_ref(),
                    function: Some(&self.name),
                };
                let done = app::execute_for(state, auth, request(method, of)?, by);
                done.await.map_err(said)?["result"].take()
            }
            _ => return Err(Fault::broken(format!("there is no `{method}`"))),
        })
    }
}

/// `of` as a request of the API; why it is none, otherwise.
fn request<T: DeserializeOwned>(method: &str, of: Value) -> Result<T, Fault> {
    serde_json::from_value(of).map_err(|e| Fault::Refused(format!("{method}: {e}")))
}

/// What the code is told of `e`, as an operation is of the same.
fn said(e: AppError) -> Fault {
    match e {
        AppError::NotFound(_) => Fault::NotFound,
        AppError::BadRequest(m) | AppError::PayloadTooLarge(m) => Fault::Refused(m),
        AppError::Unauthorized(_) | AppError::Forbidden | AppError::Denied(_) => Fault::Forbidden,
        AppError::Conflict(m) | AppError::Moved { message: m, .. } => Fault::Conflict(m),
        AppError::ServiceUnavailable(m) | AppError::RateLimited { message: m, .. } => {
            Fault::Unreachable(m)
        }
        AppError::Database(_) => Fault::Database,
        AppError::Internal(e) => Fault::Broken(format!("{e:#}")),
    }
}

/// What a hook was sent, as its code reads it.
pub fn sent(
    body: &[u8],
    headers: &axum::http::HeaderMap,
    query: BTreeMap<String, String>,
) -> Result<Value, AppError> {
    let body = std::str::from_utf8(body);
    let body = body.map_err(|_| AppError::bad_request("the body is no text"))?;
    let mut all = Map::new();
    for name in headers.keys() {
        let values = headers.get_all(name).iter();
        let values: Vec<_> = (values.map(|v| String::from_utf8_lossy(v.as_bytes()))).collect();
        all.insert(name.to_string(), values.join(", ").into());
    }
    Ok(json!({ "body": body, "headers": all, "query": query }))
}

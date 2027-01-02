//! An app's own code: the operations its `proton.toml` declares, run by Atom.
//!
//! An operation is a function that gets a [`Context`] and its input, reads and
//! writes the app's records through that context, and answers with the result
//! that is declared. Atom calls it inside one transaction, as the caller, after the rules
//! allowed the call. Each read and write asks the rules again, which know what
//! runs as `context.operation`. All of it lasts, or none.
//!
//! [`Operations::operation`] is the one way in. A Rust program registers its
//! functions with it, and so does the engine that runs a project's scripts.

use std::collections::{BTreeMap, BTreeSet};
use std::env::VarError;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use atom_core::db::{Database, DbTransaction};
use atom_core::error::is_write_conflict;
use atom_core::metrics::AppTimer;
use futures_util::FutureExt as _;
use proton_core::contract::AccessContext;
use proton_core::list::{Summary, Value};
pub use proton_core::operations::Operation;
use proton_core::policy::{Target, FUNCTION, OPERATION};
use proton_core::settings::Setting;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value as Json};
use tokio::sync::{Mutex, Semaphore};
use uuid::Uuid;

use crate::functions;
use crate::jobs::{self, Cause, Job, Start, Started, Taken};
use crate::writes::{keys, retried, Made, Named, Write, MAX_WRITES};
use crate::{only, App, ListError, ListQuery, Who};

/// The most reads and writes one run makes.
pub const MAX_CALLS: usize = 1000;

/// The most a result has, as JSON: with a retry key it is kept for a day.
const MAX_RESULT: usize = 64 * 1024;

/// How long an operation may take, its waiting and its retries with it.
const TIME: Duration = Duration::from_secs(5);

/// How many operations run at once. More wait, before they take a connection.
const AT_ONCE: usize = 32;

/// Why an operation, or a read or write of one, was not done.
#[derive(Debug, thiserror::Error)]
pub enum Fault {
    /// The operation says no, in words for its caller: [`Fault::invalid`].
    #[error("{0}")]
    Invalid(String),
    /// A read or write asks for what cannot be, such as a field the model
    /// does not have or a value its checks refuse.
    #[error("{0}")]
    Refused(String),
    #[error("not allowed, or no such record")]
    Forbidden,
    #[error("no such record")]
    NotFound,
    /// Someone else came first.
    #[error("{0}")]
    Conflict(String),
    /// The database failed, or undid the run for another's.
    #[error("the database did not do it")]
    Database,
    #[error("there is no operation `{0}`")]
    Unknown(String),
    #[error("the operation took too long: nothing of it lasts")]
    TimedOut,
    /// Another service did not answer. It may have done what it was asked.
    #[error("{0}")]
    Unreachable(String),
    /// The code is wrong. Its caller is not told how.
    #[error("{0}")]
    Broken(String),
    /// What the app answered, as every other request has it.
    #[error(transparent)]
    App(#[from] ListError),
}

impl Fault {
    /// The operation says no: its caller reads `why`.
    pub fn invalid(why: impl Into<String>) -> Self {
        Self::Invalid(why.into())
    }

    pub fn broken(why: impl Into<String>) -> Self {
        Self::Broken(why.into())
    }

    /// The status that REST answers it with.
    pub fn status(&self) -> u16 {
        if let Self::App(ListError::UnknownCaller) = self {
            return 401;
        }
        match self.told() {
            Self::Invalid(_) | Self::Refused(_) => 400,
            Self::Forbidden => 403,
            Self::NotFound | Self::Unknown(_) => 404,
            Self::Conflict(_) => 409,
            Self::Unreachable(_) | Self::TimedOut => 503,
            Self::Broken(_) | Self::Database | Self::App(_) => 500,
        }
    }

    /// What the code of an operation is told of `self`.
    fn told(&self) -> Self {
        match self {
            Self::App(e) => match e {
                ListError::UnknownCaller | ListError::Inactive | ListError::Outsider => {
                    Self::Forbidden
                }
                ListError::Plan(_) | ListError::NotAnId(_) => Self::Refused(e.to_string()),
                ListError::Member
                | ListError::Moved(_)
                | ListError::Set(_)
                | ListError::Taken
                | ListError::KeyUsed
                | ListError::Lost => Self::Conflict(e.to_string()),
                ListError::Database(_) => Self::Database,
            },
            Self::Invalid(m) => Self::Invalid(m.clone()),
            Self::Refused(m) => Self::Refused(m.clone()),
            Self::Forbidden => Self::Forbidden,
            Self::NotFound => Self::NotFound,
            Self::Conflict(m) => Self::Conflict(m.clone()),
            Self::Database => Self::Database,
            Self::Unknown(m) => Self::Unknown(m.clone()),
            Self::TimedOut => Self::TimedOut,
            Self::Unreachable(m) => Self::Unreachable(m.clone()),
            Self::Broken(m) => Self::Broken(m.clone()),
        }
    }

    /// Whether another run may go through.
    fn undone(&self) -> bool {
        matches!(self, Self::App(ListError::Database(e)) if is_write_conflict(e))
    }
}

/// A record as the caller may read it: a hidden field is not there, or null.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub fields: Map<String, Json>,
    revision: Option<i64>,
}

impl Record {
    pub fn get(&self, field: &str) -> Option<&Json> {
        self.fields.get(field).filter(|v| !v.is_null())
    }

    fn typed<T>(&self, field: &str, of: impl Fn(&Json) -> Option<T>) -> Result<T, Fault> {
        let value = self.get(field).and_then(of);
        value.ok_or_else(|| {
            Fault::broken(format!(
                "`{field}` has no value of that type that the caller may read"
            ))
        })
    }

    pub fn id(&self) -> Result<Uuid, Fault> {
        self.reference("id")
    }

    /// The revision it was read at, for a model that keeps one, under
    /// whatever name the model gives its `@revision`.
    pub fn revision(&self) -> Option<i64> {
        self.revision
    }

    pub fn int(&self, field: &str) -> Result<i64, Fault> {
        self.typed(field, Json::as_i64)
    }

    pub fn text(&self, field: &str) -> Result<&str, Fault> {
        let value = self.get(field).and_then(Json::as_str);
        value
            .ok_or_else(|| Fault::broken(format!("`{field}` has no text that the caller may read")))
    }

    pub fn bool(&self, field: &str) -> Result<bool, Fault> {
        self.typed(field, Json::as_bool)
    }

    /// The id of the record that `field` refers to.
    pub fn reference(&self, field: &str) -> Result<Uuid, Fault> {
        self.typed(field, |v| v.as_str()?.parse().ok())
    }

    /// The record as a type of the operation's own.
    pub fn read<T: DeserializeOwned>(self) -> Result<T, Fault> {
        serde_json::from_value(Json::Object(self.fields)).map_err(|e| Fault::broken(e.to_string()))
    }
}

/// What a run of an operation has: its caller, its target, and the app's
/// records as the caller may read and write them. It is good for that run
/// alone; kept longer, it answers nothing.
#[derive(Clone)]
pub struct Context(Arc<Running>);

struct Running {
    app: &'static App,
    operation: String,
    target: Uuid,
    tenant: Option<Uuid>,
    caller: Uuid,
    now: i64,
    settings: Arc<Map<String, Json>>,
    /// The operation has answered, or was given up.
    over: AtomicBool,
    run: Mutex<Option<Run>>,
}

/// Ends a run, however that comes: with an answer, or given up half way. Code
/// that kept its context has nothing then, and holds no connection.
struct Ends<'a>(&'a Running);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Release);
        // Under way still: it ends the run when it is done.
        if let Ok(mut run) = self.0.run.try_lock() {
            run.take();
        }
    }
}

/// One transaction, and what was done in it.
struct Run {
    tx: DbTransaction<'static>,
    access: AccessContext,
    /// The first read or write that failed. Nothing lasts then, whatever the
    /// code makes of it.
    failed: Option<Fault>,
    /// The record it is called on, those read, and those written with how.
    seen: BTreeSet<(String, Uuid)>,
    writes: Vec<(Write, Uuid)>,
    /// The jobs its code starts, and on which records.
    starts: Vec<Start<'static>>,
    calls: usize,
}

impl Run {
    /// Whether the code read or wrote record `id` of `model`.
    fn knows(&self, model: &str, id: Uuid) -> bool {
        self.seen.contains(&(model.to_string(), id))
            || (self.writes.iter()).any(|(w, wrote)| *wrote == id && w.model() == model)
    }

    /// Refuse one write, or one job started, too many.
    fn may_write(&self) -> Result<(), Fault> {
        match self.writes.len() + self.starts.len() < MAX_WRITES {
            true => Ok(()),
            false => Err(Fault::broken(format!(
                "an operation makes at most {MAX_WRITES} writes, and a job it starts is one"
            ))),
        }
    }

    /// Refuse a `result` that `proton.toml` does not declare, or that names a
    /// record the code neither read nor wrote: its caller may not know of it.
    fn may_answer(&self, of: &Operation, result: &Json) -> Result<(), Fault> {
        fits(of, result)?;
        let wrong = |why: String| Fault::broken(format!("its result: {why}"));
        for (model, id) in of.result.records(result) {
            if !id.parse().is_ok_and(|id| self.knows(model, id)) {
                return Err(wrong(format!("{id} is no {model} it read or wrote")));
            }
        }
        Ok(())
    }
}

/// A read or write under way.
type Doing<'a, T> = Pin<Box<dyn Future<Output = Result<T, Fault>> + Send + 'a>>;

impl Context {
    /// The operation that runs: `Item.reserve`.
    pub fn operation(&self) -> &str {
        &self.0.operation
    }

    /// The record the operation was called on.
    pub fn target(&self) -> Uuid {
        self.0.target
    }

    pub fn tenant(&self) -> Option<Uuid> {
        self.0.tenant
    }

    /// Who called.
    pub fn caller(&self) -> Uuid {
        self.0.caller
    }

    /// The time of this run, in seconds since 1970: what the rules go by.
    pub fn now(&self) -> i64 {
        self.0.now
    }

    /// The settings that `proton.toml` declares, as a type of the operation's
    /// own: each is a field of its name.
    pub fn settings<T: DeserializeOwned>(&self) -> Result<T, Fault> {
        serde_json::from_value(Json::Object(Map::clone(&self.0.settings)))
            .map_err(|e| Fault::broken(format!("its type does not take the settings: {e}")))
    }

    /// Do `what` in the transaction, one at a time, and note if it fails.
    async fn in_run<T>(
        &self,
        what: impl for<'a> FnOnce(&'static App, &'a mut Run) -> Doing<'a, T>,
    ) -> Result<T, Fault> {
        let mut held = self.0.run.lock().await;
        let done = self.held(&mut held, what).await;
        if self.0.over.load(Ordering::Acquire) {
            held.take();
        }
        done
    }

    async fn held<T>(
        &self,
        held: &mut Option<Run>,
        what: impl for<'a> FnOnce(&'static App, &'a mut Run) -> Doing<'a, T>,
    ) -> Result<T, Fault> {
        if self.0.over.load(Ordering::Acquire) {
            held.take();
        }
        let run = held
            .as_mut()
            .ok_or_else(|| Fault::broken("the operation is over: its context answers nothing"))?;
        if let Some(e) = &run.failed {
            return Err(e.told());
        }
        run.calls += 1;
        let done = match run.calls > MAX_CALLS {
            true => Err(Fault::broken(format!(
                "an operation makes at most {MAX_CALLS} reads and writes"
            ))),
            false => {
                // Until it ends: code that drops it leaves half of it behind.
                let dropped = "a read or write was dropped before it ended";
                run.failed = Some(Fault::broken(dropped));
                let done = what(self.0.app, run).await;
                run.failed = None;
                done
            }
        };
        done.map_err(|e| {
            let told = e.told();
            // What is not there is an answer, not a failure.
            if !matches!(e, Fault::NotFound) {
                run.failed = Some(e);
            }
            told
        })
    }

    /// Record `id` of `model`. One the caller may not read is
    /// [`Fault::NotFound`], as one that is not there. Their own record they
    /// read as outside any tenant: most people belong to none.
    pub async fn get(&self, model: &str, id: Uuid) -> Result<Record, Fault> {
        let q = only(
            id,
            ListQuery {
                model: model.into(),
                ..ListQuery::default()
            },
        );
        let mut found = self.read(Ok(q.clone()), false).await?;
        if found.is_empty() && id == self.0.caller {
            found = self.read(Ok(q), true).await?;
        }
        found.pop().ok_or(Fault::NotFound)
    }

    /// The records of `model` the caller may read, as `/app/list` has them:
    /// `of` is its request, such as `json!({ "filters": [...], "limit": 50 })`.
    pub async fn list(&self, model: &str, of: impl Serialize) -> Result<Vec<Record>, Fault> {
        self.read(query("list", model, of), false).await
    }

    /// Whether the caller may read any record of `model` that matches `of`, its
    /// `filters` and `search`. It stops at the first. As for [`Context::count`],
    /// what the caller may not read is not seen.
    pub async fn exists(&self, model: &str, of: impl Serialize) -> Result<bool, Fault> {
        let q = matching("exists", model, of).map(|q| ListQuery {
            fields: vec!["id".into()],
            limit: Some(1),
            ..q
        });
        Ok(!self.read(q, false).await?.is_empty())
    }

    /// How many records of `model` the caller may read that match `of`, its
    /// `filters` and `search`, with what the operation wrote. Records that are
    /// hidden from the caller are not counted: for a limit over all of them,
    /// keep the number in a record that the operation writes.
    pub async fn count(&self, model: &str, of: impl Serialize) -> Result<i64, Fault> {
        let q = matching("count", model, of);
        self.in_run(|app, run| {
            Box::pin(async move { Ok(app.count_in(&mut run.tx, &q?, &run.access).await?) })
        })
        .await
    }

    /// The records of `model` the caller may read in groups, as `/app/summary`
    /// has them: `of` is its request, such as
    /// `json!({ "by": ["status"], "sum": ["total"] })`.
    pub async fn summary(&self, model: &str, of: impl Serialize) -> Result<Vec<Json>, Fault> {
        let of = query::<Summary>("summary", model, of);
        self.in_run(|app, run| {
            Box::pin(async move { Ok(app.summary_in(&mut run.tx, &of?, &run.access).await?) })
        })
        .await
    }

    /// `q`, or why there is none: that ends the run as a failed read does. What
    /// is `outside` is asked for in no tenant.
    async fn read(&self, q: Result<ListQuery, Fault>, outside: bool) -> Result<Vec<Record>, Fault> {
        self.in_run(|app, run| {
            Box::pin(async move {
                let q = q?;
                let mut access = run.access.clone();
                if outside {
                    (access.tenant, access.member) = (None, false);
                    access.roles.clear();
                }
                let beside = crate::Beside::default();
                let page = app.page_in(&mut run.tx, &access, &q, beside).await?;
                let items = page.items;
                let ids = items
                    .iter()
                    .filter_map(|r| r.get("id")?.as_str()?.parse().ok());
                run.seen.extend(ids.map(|id| (q.model.clone(), id)));
                let counted = app.schema().models.get(&q.model);
                let counted = counted.and_then(|m| m.revision()).map(|f| &f.name);
                let record = |fields: Map<String, Json>| Record {
                    revision: counted.and_then(|name| fields.get(name)?.as_i64()),
                    fields,
                };
                Ok(items.into_iter().map(record).collect())
            })
        })
        .await
    }

    /// Hold a record the caller may read, or is, until the operation ends. When two
    /// hold the same one at once, the second runs again after the first, on what
    /// that left: so a limit over several records holds, such as three loans for
    /// each member. It keeps out nobody who does not hold the record too, and
    /// changes nothing of it. One that is not there is [`Fault::NotFound`].
    pub async fn hold(&self, model: &str, id: Uuid) -> Result<(), Fault> {
        let model = model.to_string();
        self.in_run(|app, run| {
            Box::pin(async move {
                let held = app.hold_in(&mut run.tx, &run.access, &model, id).await?;
                held.then_some(()).ok_or(Fault::NotFound)
            })
        })
        .await
    }

    /// Create a record of `model`; its id.
    pub async fn create(&self, model: &str, values: impl Serialize) -> Result<Uuid, Fault> {
        let write = object(values).map(|values| Write::Create {
            model: model.into(),
            values,
        });
        self.write(write).await
    }

    /// Update a record. `revision` is the one it was read at, for a model that
    /// keeps one, or `None`. A value `{"add": -1}` adds to the number it holds.
    pub async fn update(
        &self,
        model: &str,
        id: Uuid,
        values: impl Serialize,
        revision: impl Into<Option<i64>>,
    ) -> Result<(), Fault> {
        let expected_revision = revision.into();
        let write = object(values).map(|values| Write::Update {
            model: model.into(),
            id: Named::Id(id),
            expected_revision,
            values,
        });
        self.write(write).await.map(drop)
    }

    pub async fn delete(
        &self,
        model: &str,
        id: Uuid,
        revision: impl Into<Option<i64>>,
    ) -> Result<(), Fault> {
        let write = Write::Delete {
            model: model.into(),
            id: Named::Id(id),
            expected_revision: revision.into(),
        };
        self.write(Ok(write)).await.map(drop)
    }

    /// Add `member` to the set `field` of a record, with its `revision` as for
    /// [`Context::update`].
    pub async fn add_member(
        &self,
        model: &str,
        id: Uuid,
        field: &str,
        member: Uuid,
        revision: impl Into<Option<i64>>,
    ) -> Result<(), Fault> {
        self.members(model, id, field, (member, false), revision.into())
            .await
    }

    /// Take `member` out of the set `field` of a record.
    pub async fn remove_member(
        &self,
        model: &str,
        id: Uuid,
        field: &str,
        member: Uuid,
        revision: impl Into<Option<i64>>,
    ) -> Result<(), Fault> {
        self.members(model, id, field, (member, true), revision.into())
            .await
    }

    async fn members(
        &self,
        model: &str,
        id: Uuid,
        field: &str,
        (member, remove): (Uuid, bool),
        expected_revision: Option<i64>,
    ) -> Result<(), Fault> {
        let write = Write::Members {
            model: model.into(),
            id: Named::Id(id),
            expected_revision,
            field: field.into(),
            member: Named::Id(member),
            remove,
        };
        self.write(Ok(write)).await.map(drop)
    }

    /// Start a job on the operation's own record, or on one that it read or
    /// wrote. It runs once the operation has ended, and not at all if nothing
    /// of that lasts. One that waits for the record already is moved.
    pub async fn enqueue(&self, job: &str, id: Uuid) -> Result<(), Fault> {
        self.start(job, id, None).await
    }

    /// [`Context::enqueue`], to run `at` that time, in seconds since 1970, or at
    /// once when it has passed.
    pub async fn schedule(&self, job: &str, id: Uuid, at: i64) -> Result<(), Fault> {
        self.start(job, id, Some(at)).await
    }

    async fn start(&self, job: &str, target: Uuid, at: Option<i64>) -> Result<(), Fault> {
        let job = job.to_string();
        let wait = at.map_or(0, |at| at.saturating_sub(self.now()));
        self.in_run(|app, run| {
            Box::pin(async move {
                let found: Option<&Job> = app.job(&job);
                let of = found.ok_or_else(|| {
                    Fault::broken(format!("proton.toml declares no job `{job}`"))
                })?;
                run.may_write()?;
                // A job may be allowed more than who starts it: not on any
                // record, then, but on one this caller has to do with.
                if !run.knows(&of.on, target) {
                    return Err(Fault::broken(format!(
                        "the job `{job}` starts on a {} that the operation is called on, read or wrote, and {target} is none",
                        of.on
                    )));
                }
                // Milliseconds, mostly. SQLite keeps times as text, where the
                // year 10000 comes before this one.
                if let Some(at) = at.filter(|at| *at > LAST) {
                    return Err(Fault::broken(format!(
                        "the job `{job}` at {at}: the time is in seconds since 1970"
                    )));
                }
                let job = of;
                run.starts.push(Start { job, target, wait });
                Ok(())
            })
        })
        .await
    }

    /// `write`, or why there is none: that ends the run as a refused one does.
    async fn write(&self, write: Result<Write, Fault>) -> Result<Uuid, Fault> {
        self.in_run(|app, run| {
            Box::pin(async move {
                let write = write?;
                run.may_write()?;
                let made = app
                    .one(&mut run.tx, &run.access, &Made::default(), &write)
                    .await?;
                let id = made.ok_or(Fault::Forbidden)?;
                run.writes.push((write, id));
                Ok(id)
            })
        })
        .await
    }
}

/// The request `of` a read, for `model`.
fn query<T: DeserializeOwned>(read: &str, model: &str, of: impl Serialize) -> Result<T, Fault> {
    let mut of = object(of)?;
    of.insert("model".into(), model.into());
    serde_json::from_value(Json::Object(of))
        .map_err(|e| Fault::broken(format!("the {read} of {model}: {e}")))
}

/// [`query`] for which records match, and nothing of how they come.
fn matching(read: &str, model: &str, of: impl Serialize) -> Result<ListQuery, Fault> {
    let of = object(of)?;
    match (of.keys()).find(|name| !["filters", "search"].contains(&name.as_str())) {
        Some(name) => Err(Fault::broken(format!(
            "the {read} of {model} takes `filters` and `search`, and no `{name}`"
        ))),
        None => query(read, model, of),
    }
}

/// `values` as a JSON object.
fn object(values: impl Serialize) -> Result<Map<String, Json>, Fault> {
    match serde_json::to_value(values) {
        Ok(Json::Object(values)) => Ok(values),
        Ok(Json::Null) => Ok(Map::new()),
        Ok(_) => Err(Fault::broken("give the values as an object")),
        Err(e) => Err(Fault::broken(e.to_string())),
    }
}

/// The input of a call, by name.
pub type Input = Map<String, Json>;

type Answer = Pin<Box<dyn Future<Output = Result<Json, Fault>> + Send>>;

/// The code of one operation, whatever it is written in.
struct Code {
    run: Box<dyn Fn(Context, Input) -> Answer + Send + Sync>,
    /// Whether its input type takes this input.
    takes: Box<dyn Fn(Input) -> Result<(), String> + Send + Sync>,
}

/// The code of the operations of an app, by what `handler` calls it.
pub struct Operations {
    code: BTreeMap<String, Code>,
    /// Registered more than once.
    twice: BTreeSet<String>,
    /// The code of its functions and hooks.
    pub(crate) functions: BTreeMap<String, functions::Code>,
    /// What the environment says of the settings the app declares.
    pub(crate) settings: Arc<Map<String, Json>>,
    /// And of the secrets that its functions and hooks name.
    pub(crate) secrets: Map<String, Json>,
    time: Duration,
    slots: Semaphore,
}

impl Default for Operations {
    fn default() -> Self {
        Self {
            code: BTreeMap::new(),
            twice: BTreeSet::new(),
            functions: BTreeMap::new(),
            settings: Arc::default(),
            secrets: Map::new(),
            time: TIME,
            slots: Semaphore::new(AT_ONCE),
        }
    }
}

impl std::fmt::Debug for Operations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.code.keys()).finish()
    }
}

/// `name` as `handler` in `proton.toml` has it: a function named
/// `Item.reserve` is `native:Item.reserve`, a script names itself.
fn handler(name: &str) -> String {
    match name.contains('#') {
        true => name.into(),
        false => format!("native:{name}"),
    }
}

impl Operations {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run `code` for the operation whose `handler` is `native:<name>`:
    ///
    /// ```ignore
    /// async fn reserve(ctx: Context, input: Reserve) -> Result<Uuid, Fault> { … }
    /// Operations::new().operation("Item.reserve", reserve)
    /// ```
    ///
    /// It answers with what `proton.toml` declares as the `result`: an id, a
    /// value, or a struct of them.
    ///
    /// Atom calls it again from its start when another's write came first, so
    /// it does nothing that a rollback does not undo.
    pub fn operation<I, O, F, Fut>(mut self, name: &str, code: F) -> Self
    where
        I: DeserializeOwned,
        O: Serialize,
        F: Fn(Context, I) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<O, Fault>> + Send + 'static,
    {
        let json = |result: O| {
            serde_json::to_value(result)
                .map_err(|e| Fault::broken(format!("its result is no JSON: {e}")))
        };
        let read = |input| serde_json::from_value::<I>(Json::Object(input));
        let code = Code {
            run: Box::new(move |ctx, input| match read(input) {
                Ok(input) => Box::pin(code(ctx, input).map(move |done| done.and_then(json))),
                Err(e) => {
                    let why = Fault::broken(format!("its input type does not take the input: {e}"));
                    Box::pin(std::future::ready(Err(why)))
                }
            }),
            takes: Box::new(move |input| read(input).map(drop).map_err(|e| e.to_string())),
        };
        let name = handler(name);
        if self.code.insert(name.clone(), code).is_some() {
            self.twice.insert(name);
        }
        self
    }

    /// How long one call may take, with its waiting and its retries.
    pub fn time_limit(mut self, time: Duration) -> Self {
        self.time = time;
        self
    }

    /// How many run at once.
    pub fn at_once(mut self, count: usize) -> Self {
        self.slots = Semaphore::new(count.max(1));
        self
    }

    /// Give the code the settings and secrets that `app` declares, from the
    /// environment: `env` is `std::env::var`. All that is wrong with them, if anything is.
    pub fn settings(
        mut self,
        app: &App,
        env: impl Fn(&str) -> Result<String, VarError>,
    ) -> Result<Self, String> {
        let (mut all, mut wrong) = (Map::new(), Vec::new());
        for of in &app.settings {
            let read = match env(&of.name) {
                Ok(text) => of.read(Some(&text)),
                Err(VarError::NotPresent) => of.read(None),
                Err(VarError::NotUnicode(_)) => Err(format!("{} is not text", of.name)),
            };
            match read {
                Ok(value) => drop(all.insert(of.name.clone(), value)),
                Err(why) => wrong.push(why),
            }
        }
        for (of, outside) in app.outside() {
            for name in &outside.secrets {
                match env(name) {
                    Ok(text) if !text.is_empty() => {
                        self.secrets.insert(name.clone(), text.into());
                    }
                    Ok(_) | Err(_) => wrong.push(format!("the secret {name} of `{of}` is not set")),
                }
            }
        }
        if !wrong.is_empty() {
            return Err(wrong.join("; "));
        }
        self.settings = Arc::new(all);
        Ok(self)
    }

    /// Why these are not the operations `app` declares, if they are not. Atom
    /// asks before it serves.
    pub fn check(&self, app: &App) -> Result<(), String> {
        if let Some(name) = self.twice.first() {
            return Err(format!("`{name}` is registered twice"));
        }
        let unrun =
            |of: &str, name: &str| format!("`{of}` runs {name}, and this Atom runs no scripts");
        let functions = (app.operations.iter())
            .filter(|of| of.outside.is_some())
            .map(|of| (&of.name, &of.handler));
        for (of, handler) in functions.chain(app.hooks().iter().map(|of| (&of.name, &of.handler))) {
            let name = handler.to_string();
            if !self.functions.contains_key(&name) {
                return Err(unrun(of, &name));
            }
        }
        for of in app.operations.iter().filter(|of| of.outside.is_none()) {
            let name = of.handler.to_string();
            let Some(code) = self.code.get(&name) else {
                return Err(match name.contains('#') {
                    true => unrun(&of.name, &name),
                    false => format!(
                        "`{}` runs `{name}`, which this program does not register: \
                         .operation({:?}, …)",
                        of.name,
                        name.trim_start_matches("native:")
                    ),
                });
            };
            for all in [false, true] {
                if let Err(e) = (code.takes)(of.sample(all)) {
                    // Of the type; what it says of a value is the sample's.
                    let wrong = ["missing field", "unknown field", "invalid type"];
                    if wrong.iter().any(|w| e.starts_with(w)) {
                        return Err(format!(
                            "the code of `{}` does not take the input proton.toml declares: {e}",
                            of.name
                        ));
                    }
                }
            }
        }
        let used =
            |name: &String| (app.operations.iter()).any(|of| of.handler.to_string() == *name);
        if let Some(name) = self.code.keys().find(|name| !used(name)) {
            return Err(format!(
                "`{name}` is registered, but no operation in proton.toml has it as its handler"
            ));
        }
        let unread = |of: &&Setting| !self.settings.contains_key(&of.name);
        match app.settings.iter().find(unread) {
            Some(of) => Err(format!("the setting {} was not read", of.name)),
            None => Ok(()),
        }
    }
}

/// A call of an operation, as a client sends it.
pub struct Call<'a> {
    pub operation: &'a str,
    pub tenant: Option<Uuid>,
    /// The record it is called on.
    pub target: Uuid,
    pub input: &'a Map<String, Json>,
    /// The caller's own name for the call. Sent again under it, it is not run
    /// again.
    pub retry_key: Option<&'a str>,
    /// The job that the call is made for, by Atom or by a server.
    pub job: Option<&'a Taken>,
    /// The job ends with what the call does: it runs this operation.
    pub ends: bool,
    /// The function or hook whose code makes the call.
    pub function: Option<&'a str>,
}

/// Why `result` is not what `of` declares, or is too large to be one.
pub fn fits(of: &Operation, result: &Json) -> Result<(), Fault> {
    let wrong = |why: String| Fault::broken(format!("its result: {why}"));
    of.result.check(result).map_err(wrong)?;
    match result.to_string().len() {
        size if size > MAX_RESULT => Err(wrong(format!("it has more than {MAX_RESULT} bytes"))),
        _ => Ok(()),
    }
}

/// The last second of the year 9999.
const LAST: i64 = 253_402_300_799;

/// What a call did: the result it declares, and the writes it made with the
/// transaction they are in, for the caller to commit. No transaction when it
/// ran before, under its key.
pub struct Executed {
    pub result: Json,
    pub writes: Vec<(Write, Uuid)>,
    /// The jobs that it started.
    pub started: Started,
    pub tx: Option<DbTransaction<'static>>,
}

/// The digest of a call, however its fields are ordered. What runs it is no
/// part of it: a call is the same after its code moved to another language.
/// The function that makes it is: the rules may allow the call to that alone,
/// and its answer is not for who makes the same call without it. So is what the
/// caller's token is for: the code may have read more with another. A job is
/// done by servers with tokens of their own, and its claim stands for them.
pub(crate) fn digest(call: &Call<'_>, access: &AccessContext) -> String {
    let mut asked = vec![
        serde_json::json!("operation"),
        serde_json::json!(call.operation),
        serde_json::json!(call.tenant),
        serde_json::json!(call.target),
        serde_json::json!(call.input),
    ];
    asked.extend(call.function.map(Json::from));
    if let (None, Some(scopes)) = (call.job, &access.scopes) {
        let records = access.scoped_records.iter();
        let records: BTreeSet<String> = records
            .map(|of| serde_json::json!(of).to_string())
            .collect();
        asked.push(serde_json::json!([scopes, records]));
    }
    keys::digest(asked.into())
}

/// The answer of `code`. A panic of it is a fault of its own, and not the end
/// of the connection its caller waits on: what it held is only this run's.
async fn unpanicked(code: &Code, ctx: Context, input: Input) -> Result<Json, Fault> {
    let run = AssertUnwindSafe(async { (code.run)(ctx, input).await });
    run.catch_unwind().await.unwrap_or_else(|panic| {
        let says = (panic.downcast_ref::<&str>().copied())
            .or_else(|| panic.downcast_ref::<String>().map(String::as_str));
        let says = says.unwrap_or("without a message");
        Err(Fault::broken(format!("it panicked: {says}")))
    })
}

impl App {
    /// The operations the project declares.
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }

    /// Run the operation `call` names, as `caller`. When others changed the
    /// same records first, it runs again.
    pub async fn execute(
        &'static self,
        db: &Database,
        code: &Operations,
        caller: impl Into<Who>,
        call: &Call<'_>,
    ) -> Result<Executed, Fault> {
        let of = (self.operations.iter())
            .find(|of| of.name == call.operation)
            .filter(|of| of.outside.is_none())
            .ok_or_else(|| Fault::Unknown(call.operation.into()))?;
        of.check(call.input).map_err(Fault::Invalid)?;
        let caller = caller.into();
        let all = async {
            // Before a connection: who waits for a turn holds none.
            let waits = AppTimer::start(db.kind(), "operation_wait");
            let _slot = waits.finish(code.slots.acquire().await);
            let one = || async {
                match self.run(db, of, code, caller, call).await {
                    Err(Fault::App(e @ ListError::Database(_))) => Err(e),
                    done => Ok(done),
                }
            };
            retried(one).await?
        };
        let done = tokio::time::timeout(code.time, all).await;
        done.unwrap_or(Err(Fault::TimedOut))
    }

    /// One run, in a transaction of its own.
    async fn run(
        &'static self,
        db: &Database,
        of: &Operation,
        all: &Operations,
        caller: Who,
        call: &Call<'_>,
    ) -> Result<Executed, Fault> {
        let code = all.code.get(&of.handler.to_string());
        let code = code.ok_or_else(|| Fault::broken(format!("no code for `{}`", of.handler)))?;
        let target = Target::Custom(of.action.clone());
        let mut tx = db.write_snapshot().await.map_err(ListError::from)?;
        let mut access = crate::context(&mut tx, self.schema(), caller, call.tenant).await?;
        let owner = keys::owner(caller.caller, call.job);
        if let Some(key) = call.retry_key {
            let request = digest(call, &access);
            if let Some(results) = keys::begin(&mut tx, owner, key, &request).await? {
                // As for a write asked again: the state it changed is not
                // asked about, the tenant and the token are.
                let on = Value::Text(call.target.to_string());
                let may = self.admit(&access, &of.model).is_ok()
                    && access.covers(&of.model, &target, &on);
                return match results.into_iter().next() {
                    Some(result) if may => Ok(Executed {
                        result,
                        writes: Vec::new(),
                        started: Started::default(),
                        tx: None,
                    }),
                    _ => Err(Fault::Forbidden),
                };
            }
        }
        if let Some(function) = call.function {
            access.context.insert(FUNCTION.into(), function.into());
        }
        if !(self.holds(&mut tx, &access, &of.model, call.target, &target)).await? {
            return Err(Fault::Forbidden);
        }
        // From here on the rules know what runs.
        (access.context).insert(OPERATION.into(), of.name.clone());
        let ctx = Context(Arc::new(Running {
            app: self,
            operation: of.name.clone(),
            target: call.target,
            tenant: call.tenant,
            caller: caller.caller,
            now: access.now,
            settings: all.settings.clone(),
            over: AtomicBool::new(false),
            run: Mutex::new(Some(Run {
                tx,
                access,
                failed: None,
                // The rules let the caller do this with its own record.
                seen: BTreeSet::from([(of.model.clone(), call.target)]),
                writes: Vec::new(),
                starts: Vec::new(),
                calls: 0,
            })),
        }));
        let _ends = Ends(&ctx.0);
        let timer = AppTimer::start(db.kind(), "operation_code");
        let answer = timer.finish(unpanicked(code, ctx.clone(), call.input.clone()).await);
        // Taken back: whoever still has the context has nothing.
        let left = ctx.0.run.try_lock().ok().and_then(|mut held| held.take());
        let Some(mut run) = left else {
            return Err(Fault::broken(
                "it answered while a read or write was still under way: wait for each",
            ));
        };
        let result = match (answer, run.failed.take()) {
            (Ok(result), None) => result,
            // Its own words stand, but not over a run that can be made again.
            (Err(e @ (Fault::Invalid(_) | Fault::Broken(_))), Some(failed)) if !failed.undone() => {
                return Err(e)
            }
            (_, Some(failed)) => return Err(failed),
            (Err(e), None) => return Err(e),
        };
        run.may_answer(of, &result)?;
        if let Some(key) = call.retry_key {
            let result = std::slice::from_ref(&result);
            keys::keep(&mut run.tx, owner, key, result).await?;
        }
        if let Some(job) = call.job {
            let mine = match call.ends {
                true => jobs::end(&mut run.tx, job).await,
                false => jobs::holds(&mut run.tx, job).await,
            };
            if !mine.map_err(ListError::from)? {
                return Err(ListError::Lost.into());
            }
        }
        let started = self.start_after(of, call, caller.caller, &mut run, &result);
        let started = started.await.map_err(ListError::from)?;
        Ok(Executed {
            result,
            writes: run.writes,
            started,
            tx: Some(run.tx),
        })
    }

    /// Start the jobs that follow what `run` created, then those that follow
    /// its operation, then those its code asked for, which so have the last
    /// word.
    async fn start_after(
        &'static self,
        of: &Operation,
        call: &Call<'_>,
        caller: Uuid,
        run: &mut Run,
        result: &Json,
    ) -> Result<Started, sqlx::Error> {
        if self.jobs().is_empty() {
            return Ok(Started::default());
        }
        let cause = Cause {
            tenant: call.tenant,
            caller,
            job: call.job,
            wrote: !run.writes.is_empty(),
        };
        let created = (run.writes.iter())
            .filter(|(write, _)| write.is_create())
            .map(|(write, id)| (format!("{}.create", write.model()), *id));
        let answered = (of.result.records(result).into_iter())
            .filter_map(|(_, id)| Some((of.name.clone(), id.parse().ok()?)));
        let mut starts = self.following(created.chain(answered));
        starts.append(&mut run.starts);
        self.start(&mut run.tx, &cause, starts).await
    }
}

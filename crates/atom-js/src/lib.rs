//! The scripts of an app's own code, run by QuickJS.
//!
//! This registers each operation with [`Operations::operation`], as a program
//! registers its functions of Rust: Atom knows no difference. A script gets
//! what its [`Context`] offers and nothing else: no files, no network, no
//! packages, and of the environment only the settings the project declares.
//! The functions and hooks get what their [`Run`] offers, which has requests
//! to other services.
//!
//! Every call has an engine of its own, so nothing of one is left to the next.
//! It runs on a thread of its own, not on one that serves requests, and stops
//! when Atom gives the call up. The engine is started before there is a call
//! for it: the transaction, and SQLite's one writer, do not wait for that.
//!
//! The engine shares the process with Atom and its keys. It keeps an app's own
//! code to the rules; it is no wall between people who do not trust each other.

mod convert;
mod function;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};

use atom_app::functions::Run;
use atom_app::operations::{Context, Fault, Input, Operations};
use atom_app::App;
use proton_script::engine::{self, Files};
use rquickjs::function::{Async, Func};
use rquickjs::{
    AsyncContext, AsyncRuntime, CatchResultExt, Ctx, Error, Function, Module, Object, Promise,
    Value,
};
use serde_json::{json, Value as Json};
use tokio::sync::oneshot;
use tracing::Instrument as _;
use uuid::Uuid;

use convert::{from_js, Js};

/// What runs before the scripts, by names that none of them can have.
const PRELUDES: [(&str, &str); 3] = [
    ("atom:base", include_str!("base.js")),
    (OPERATION, include_str!("operation.js")),
    (FUNCTION, include_str!("function.js")),
];
const OPERATION: &str = "atom:operation";
const FUNCTION: &str = "atom:function";
/// The engines kept ready, for calls at the same time.
const READY: usize = 8;

/// `operations`, with the scripts of `app` that its `proton.toml` names. One
/// that cannot run stops Atom from starting.
pub async fn with_scripts(app: &App, operations: Operations) -> Result<Operations, String> {
    let Some(dir) = app.dir() else {
        return Ok(operations);
    };
    let scripts = proton_script::prepare(dir, app.operations(), app.hooks()).map_err(|all| {
        let all: Vec<String> = all.iter().map(ToString::to_string).collect();
        all.join("\n")
    })?;
    if scripts.is_empty() {
        return Ok(operations);
    }
    let models: Vec<Json> = app.models().into_iter().map(|m| m.name.into()).collect();
    let own = BTreeMap::from(PRELUDES);
    let code = Arc::new(Code {
        scripts: engine::Code::new(scripts, own)?,
        models: models.into(),
    });
    let engines = Arc::new(Engines::default());
    let mut out = operations;
    // Two operations may run one export; it is registered once.
    let mut named = std::collections::BTreeSet::new();
    let operations = (app.operations().iter()).map(|of| (&of.handler, of.outside.is_some()));
    let hooks = app.hooks().iter().map(|of| (&of.handler, true));
    for (handler, function) in operations.chain(hooks) {
        let name = handler.to_string();
        let Some((file, export)) = name.split_once('#') else {
            continue;
        };
        if !named.insert((name.clone(), function)) {
            continue;
        }
        let entry = Arc::new((file.to_string(), export.to_string()));
        let (code, engines) = (code.clone(), engines.clone());
        let call = move |of: Of| engines.clone().call(code.clone(), entry.clone(), of);
        out = match function {
            true => out.function(
                &name,
                Box::new(move |run| Box::pin(call(Of::Function(run)))),
            ),
            false => out.operation(&name, move |ctx: Context, input: Input| {
                call(Of::Operation(ctx, input))
            }),
        };
    }
    Ok(out)
}

/// The scripts of a project, and the models they may use.
struct Code {
    scripts: Arc<engine::Code>,
    models: Json,
}

/// The file and the export of a handler.
type Entry = Arc<(String, String)>;

/// Tells the engine of a call that nobody waits for it any more.
#[derive(Clone, Default)]
struct Stop(Arc<(AtomicBool, tokio::sync::Notify)>);

impl Stop {
    fn now(&self) {
        self.0 .0.store(true, Ordering::Release);
        self.0 .1.notify_one();
    }

    fn is_set(&self) -> bool {
        self.0 .0.load(Ordering::Acquire)
    }
}

/// Stops the engine when the call is dropped.
struct Until(Stop);

impl Drop for Until {
    fn drop(&mut self) {
        self.0.now();
    }
}

/// The threads with an engine that waits for its call.
#[derive(Default)]
struct Engines(Mutex<Vec<mpsc::Sender<Job>>>);

/// What a script runs as, and with.
enum Of {
    Operation(Context, Input),
    Function(Run),
}

/// One call of a script, for the thread that runs it.
struct Job {
    entry: Entry,
    of: Of,
    stop: Stop,
    span: tracing::Span,
    answer: oneshot::Sender<Result<Json, Fault>>,
}

impl Engines {
    async fn call(self: Arc<Self>, code: Arc<Code>, entry: Entry, of: Of) -> Result<Json, Fault> {
        let stop = Stop::default();
        let _until = Until(stop.clone());
        let (answer, done) = oneshot::channel();
        let job = Job {
            entry,
            of,
            stop,
            span: tracing::Span::current(),
            answer,
        };
        let ready = self.ready().pop();
        let thread = match ready {
            Some(thread) => thread,
            None => self.start(code)?,
        };
        let stopped = || Fault::broken("its engine stopped");
        thread.send(job).map_err(|_| stopped())?;
        done.await.unwrap_or_else(|_| Err(stopped()))
    }

    fn ready(&self) -> MutexGuard<'_, Vec<mpsc::Sender<Job>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `thread`, with an engine ready, is to wait for a call.
    fn keep(&self, thread: mpsc::Sender<Job>) -> bool {
        let mut ready = self.ready();
        let few = ready.len() < READY;
        if few {
            ready.push(thread);
        }
        few
    }

    /// A thread that runs one call after another, each in a new engine, until
    /// there are enough others or Atom is done with the project.
    fn start(self: &Arc<Self>, code: Arc<Code>) -> Result<mpsc::Sender<Job>, Fault> {
        let (thread, mut jobs) = mpsc::channel::<Job>();
        let all = Arc::downgrade(self);
        let here = tokio::runtime::Handle::current();
        let run = move || {
            let mut engine = here.block_on(code.engine());
            while let Ok(job) = jobs.recv() {
                here.block_on(code.answer(engine, job));
                engine = here.block_on(code.engine());
                let (thread, next) = mpsc::channel();
                match all.upgrade() {
                    Some(all) if all.keep(thread) => jobs = next,
                    Some(_) | None => return,
                }
            }
        };
        let named = std::thread::Builder::new().name("operation".into());
        let started = named.spawn(run);
        started.map_err(|e| Fault::broken(format!("its engine did not start: {e}")))?;
        Ok(thread)
    }
}

impl Code {
    /// An engine with the project's scripts to import.
    async fn engine(self: &Arc<Self>) -> Result<AsyncContext, Error> {
        let runtime = AsyncRuntime::new()?;
        runtime.set_memory_limit(engine::MEMORY).await;
        runtime.set_max_stack_size(engine::STACK).await;
        let files = || Files(self.scripts.clone());
        runtime.set_loader(files(), files()).await;
        AsyncContext::full(&runtime).await
    }

    async fn answer(self: &Arc<Self>, engine: Result<AsyncContext, Error>, job: Job) {
        let done = match engine {
            Ok(engine) => {
                let run = self.run(engine, &job.entry, job.of, &job.stop);
                run.instrument(job.span).await
            }
            Err(e) => Err(Fault::broken(format!("its engine did not start: {e}"))),
        };
        // Nobody waits for the answer of a call that was given up.
        let _ = job.answer.send(done);
    }

    async fn run(
        self: &Arc<Self>,
        context: AsyncContext,
        entry: &Entry,
        of: Of,
        stop: &Stop,
    ) -> Result<Json, Fault> {
        until(&context, stop).await;
        let work = context.async_with(async |ctx| {
            let done = match of {
                Of::Operation(app, input) => outcome(&ctx, entry, app, input, &self.models).await,
                Of::Function(run) => function::outcome(&ctx, entry, run, &self.models).await,
            };
            done.catch(&ctx).map_err(|e| e.to_string())
        });
        let done = tokio::select! {
            done = work => done.unwrap_or_else(|e| Err(e.to_string())),
            // A call under way is let go of: what it holds, it frees.
            _ = stop.0 .1.notified() => return Err(Fault::TimedOut),
        };
        let mut done = done.map_err(|e| Fault::broken(self.scripts.placed(&e)))?;
        if let Some(result) = done.get_mut("result") {
            return Ok(result.take());
        }
        let text = |name: &str| done[name].as_str().map(str::to_string);
        if let Some(why) = text("refused") {
            return Err(Fault::Invalid(why));
        }
        let message = text("message").unwrap_or_default();
        Err(match text("code").as_deref() {
            Some("not_found") => Fault::NotFound,
            Some("forbidden") => Fault::Forbidden,
            Some("conflict") => Fault::Conflict(message),
            Some("invalid") => Fault::Refused(message),
            Some("database") => Fault::Database,
            Some("unreachable") => Fault::Unreachable(message),
            Some(_) => Fault::broken(message),
            None => Fault::broken(self.scripts.placed(&text("broken").unwrap_or_default())),
        })
    }
}

/// Have the engine of `context` end with `stop`, whatever it does.
async fn until(context: &AsyncContext, stop: &Stop) {
    let stop = stop.clone();
    let ended = Box::new(move || stop.is_set());
    context.runtime().set_interrupt_handler(Some(ended)).await;
}

/// The function `entry` names, once its file and those it imports have run.
async fn handler<'js>(ctx: &Ctx<'js>, entry: &Entry) -> Result<Function<'js>, Error> {
    let (file, export) = (&entry.0, &entry.1);
    let module: Object = Module::import(ctx, file.as_str())?.into_future().await?;
    let value: Value = module.get(export.as_str())?;
    value
        .into_function()
        .ok_or_else(|| rquickjs::Exception::throw_type(ctx, &format!("`{export}` is no function")))
}

/// How a call went, as the prelude says it.
async fn outcome<'js>(
    ctx: &Ctx<'js>,
    entry: &Entry,
    app: Context,
    input: Input,
    models: &Json,
) -> Result<Json, Error> {
    let about = json!({
        "models": models, "operation": app.operation(), "target": app.target(),
        "caller": app.caller(), "tenant": app.tenant(), "now": app.now(),
        "settings": app.settings::<Json>().unwrap_or_default(),
    });
    let operation = app.operation().to_string();
    let log = Func::from(move |error: bool, text: String| match error {
        true => tracing::error!(operation, "{text}"),
        false => tracing::info!(operation, "{text}"),
    });
    let call = Func::from(Async(move |method: String, args: Value<'js>| {
        let (app, args) = (app.clone(), from_js(&args));
        async move {
            Js(match host(&app, &method, args).await {
                Ok(value) => json!([value]),
                Err(e) => json!([null, code(&e), e.to_string()]),
            })
        }
    }));
    let given = Object::new(ctx.clone())?;
    given.set("call", call)?;
    given.set("log", log)?;
    given.set("about", Js(about))?;
    given.set("given", Js(Json::Object(input)))?;
    ran(ctx, entry, OPERATION, given).await
}

/// How the function `entry` names went, when `prelude` ran it with what it is
/// `given`.
async fn ran<'js>(
    ctx: &Ctx<'js>,
    entry: &Entry,
    prelude: &str,
    given: Object<'js>,
) -> Result<Json, Error> {
    let handler = handler(ctx, entry).await?;
    let prelude: Object = Module::import(ctx, prelude)?.into_future().await?;
    let prelude: Function = prelude.get("default")?;
    let run: Function = prelude.call((given,))?;
    let done: Promise = run.call((handler,))?;
    let done: Value = done.into_future().await?;
    Ok(from_js(&done))
}

/// What a script reads as the `code` of an error.
fn code(e: &Fault) -> &'static str {
    match e {
        Fault::Invalid(_) | Fault::Refused(_) => "invalid",
        Fault::Forbidden => "forbidden",
        Fault::NotFound => "not_found",
        Fault::Conflict(_) => "conflict",
        Fault::Database => "database",
        Fault::Unreachable(_) => "unreachable",
        Fault::Unknown(_) | Fault::TimedOut | Fault::Broken(_) | Fault::App(_) => "broken",
    }
}

/// One read or write of a script.
async fn host(app: &Context, method: &str, args: Json) -> Result<Json, Fault> {
    let text = |n: usize, what: &str| {
        let value = args[n].as_str();
        value.ok_or_else(|| Fault::broken(format!("{method}: give {what} as text")))
    };
    let id = |n: usize| -> Result<Uuid, Fault> {
        let id = text(n, "an id")?;
        id.parse()
            .map_err(|_| Fault::broken(format!("{method}: {id:?} is no id")))
    };
    let revision = |n: usize| match &args[n] {
        Json::Null => Ok(None),
        value => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| Fault::broken(format!("{method}: the revision is a number"))),
    };
    let model = text(0, "a name")?;
    Ok(match method {
        "enqueue" => {
            app.enqueue(model, id(1)?).await?;
            Json::Null
        }
        "schedule" => {
            let at = args[2].as_i64();
            let at =
                at.ok_or_else(|| Fault::broken("schedule: the time is a number of seconds"))?;
            app.schedule(model, id(1)?, at).await?;
            Json::Null
        }
        "get" => Json::Object(app.get(model, id(1)?).await?.fields),
        "list" => {
            let all = app.list(model, &args[1]).await?;
            all.into_iter().map(|r| Json::Object(r.fields)).collect()
        }
        "exists" => json!(app.exists(model, &args[1]).await?),
        "count" => json!(app.count(model, &args[1]).await?),
        "summary" => app.summary(model, &args[1]).await?.into(),
        "hold" => {
            app.hold(model, id(1)?).await?;
            Json::Null
        }
        "create" => json!(app.create(model, &args[1]).await?),
        "update" => {
            app.update(model, id(1)?, &args[2], revision(3)?).await?;
            Json::Null
        }
        "delete" => {
            app.delete(model, id(1)?, revision(2)?).await?;
            Json::Null
        }
        "addMember" => {
            app.add_member(model, id(1)?, text(2, "a field")?, id(3)?, revision(4)?)
                .await?;
            Json::Null
        }
        "removeMember" => {
            app.remove_member(model, id(1)?, text(2, "a field")?, id(3)?, revision(4)?)
                .await?;
            Json::Null
        }
        _ => return Err(Fault::broken(format!("there is no `{method}`"))),
    })
}

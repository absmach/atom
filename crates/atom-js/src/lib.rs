//! The scripts of an app's operations, run by QuickJS.
//!
//! This registers each script with [`Operations::operation`], as a program
//! registers its functions of Rust: Atom knows no difference. A script gets
//! what its [`Context`] offers and nothing else: no files, no network, no
//! packages, no environment.
//!
//! Every call has an engine of its own, so nothing of one is left to the next.
//! It runs on a thread of its own, not on one that serves requests, and stops
//! when Atom gives the call up. The engine is started before there is a call
//! for it: the transaction, and SQLite's one writer, do not wait for that.
//!
//! The engine shares the process with Atom and its keys. It keeps an app's own
//! code to the rules; it is no wall between people who do not trust each other.

mod convert;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use atom_app::operations::{Context, Fault, Input, Operations};
use atom_app::App;
use proton_script::{Module as Script, Scripts};
use rquickjs::function::{Async, Func};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::module::WriteOptions;
use rquickjs::{
    AsyncContext, AsyncRuntime, CatchResultExt, Ctx, Error, Function, Module, Promise, Runtime,
    Value,
};
use serde_json::{json, Value as Json};
use tokio::sync::oneshot;
use tracing::Instrument as _;
use uuid::Uuid;

use convert::{from_js, Js};

/// The memory one call may take.
const MEMORY: usize = 64 << 20;
/// The stack of the engine, within that of its thread.
const STACK: usize = 512 << 10;
/// How long the scripts of a project may take to load, all of them.
const LOADING: Duration = Duration::from_secs(5);

const PRELUDE: &str = include_str!("prelude.js");
/// Its name among the scripts, which none of them can have.
const PRELUDE_NAME: &str = "atom:prelude";
/// The engines kept ready, for calls at the same time.
const READY: usize = 8;

/// `operations`, with the scripts of `app` that its `proton.toml` names. Each
/// is loaded once here, so that one that cannot run stops Atom from starting.
pub async fn with_scripts(app: &App, operations: Operations) -> Result<Operations, String> {
    let Some(dir) = app.dir() else {
        return Ok(operations);
    };
    let scripts = proton_script::prepare(dir, app.operations()).map_err(|all| {
        let all: Vec<String> = all.iter().map(ToString::to_string).collect();
        all.join("\n")
    })?;
    if scripts.is_empty() {
        return Ok(operations);
    }
    let models: Vec<Json> = app.models().into_iter().map(|m| m.name.into()).collect();
    let compiled = compile(scripts.clone())?;
    let code = Arc::new(Code {
        scripts,
        compiled,
        models: models.into(),
    });
    let engines = Arc::new(Engines::default());
    let mut out = operations;
    // Two operations may run one export; it is registered once.
    let mut named = std::collections::BTreeSet::new();
    for of in app.operations() {
        let name = of.handler.to_string();
        let Some((file, export)) = name.split_once('#') else {
            continue;
        };
        if !named.insert(name.clone()) {
            continue;
        }
        let entry = Arc::new((file.to_string(), export.to_string()));
        code.clone().check(entry.clone()).await?;
        let (code, engines) = (code.clone(), engines.clone());
        out = out.operation(&name, move |ctx: Context, input: Input| {
            engines
                .clone()
                .call(code.clone(), entry.clone(), ctx, input)
        });
    }
    Ok(out)
}

/// The scripts of a project, ready to run.
struct Code {
    scripts: Scripts,
    /// Each of them, and [`PRELUDE`], as QuickJS runs it.
    compiled: BTreeMap<String, Vec<u8>>,
    models: Json,
}

/// The scripts and the prelude as bytecode, so that no call reads them anew.
fn compile(scripts: Scripts) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let start = |e: Error| e.to_string();
    let names: Vec<String> = scripts.keys().cloned().collect();
    let runtime = Runtime::new().map_err(start)?;
    let sources = Arc::new(Code {
        scripts,
        compiled: BTreeMap::new(),
        models: Json::Null,
    });
    // An import is looked for as soon as a file is read.
    runtime.set_loader(Files(sources.clone()), Files(sources.clone()));
    let context = rquickjs::Context::full(&runtime).map_err(start)?;
    let mut all = BTreeMap::new();
    for name in names.iter().map(String::as_str).chain([PRELUDE_NAME]) {
        let compiled = context.with(|ctx| {
            let module = sources.module(&ctx, name);
            let bytes = module.and_then(|m| m.write(WriteOptions::default()));
            bytes.catch(&ctx).map_err(|e| format!("{name}: {e}"))
        })?;
        all.insert(name.to_string(), compiled);
    }
    Ok(all)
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

/// One call of an operation, for the thread that runs it.
struct Job {
    entry: Entry,
    app: Context,
    input: Input,
    stop: Stop,
    span: tracing::Span,
    answer: oneshot::Sender<Result<Uuid, Fault>>,
}

impl Engines {
    async fn call(
        self: Arc<Self>,
        code: Arc<Code>,
        entry: Entry,
        app: Context,
        input: Input,
    ) -> Result<Uuid, Fault> {
        let stop = Stop::default();
        let _until = Until(stop.clone());
        let (answer, done) = oneshot::channel();
        let job = Job {
            entry,
            app,
            input,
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
    /// Load the script of `entry` alone: does it run, and export a function?
    async fn check(self: Arc<Self>, entry: Entry) -> Result<(), String> {
        let stop = Stop::default();
        let _until = Until(stop.clone());
        let here = tokio::runtime::Handle::current();
        let loaded = tokio::task::spawn_blocking(move || here.block_on(self.load(&entry, &stop)));
        match tokio::time::timeout(LOADING, loaded).await {
            Ok(done) => done.map_err(|e| format!("its engine stopped: {e}"))?,
            Err(_) => Err("a script did not load in time: only functions belong at its top".into()),
        }
    }

    /// The script `name`, or the prelude: compiled, once it is.
    fn module<'js>(&self, ctx: &Ctx<'js>, name: &str) -> Result<Module<'js, Declared>, Error> {
        if let Some(compiled) = self.compiled.get(name) {
            // SAFETY: `compile` wrote these bytes in this process, with the
            // same QuickJS, and nothing has changed them since.
            return unsafe { Module::load(ctx.clone(), compiled) };
        }
        let source = match self.scripts.get(name) {
            Some(script) => script.code.as_str(),
            None if name == PRELUDE_NAME => PRELUDE,
            None => return Err(Error::new_loading(name)),
        };
        Module::declare(ctx.clone(), name, source)
    }

    /// An engine with the project's scripts to import.
    async fn engine(self: &Arc<Self>) -> Result<AsyncContext, Error> {
        let runtime = AsyncRuntime::new()?;
        runtime.set_memory_limit(MEMORY).await;
        runtime.set_max_stack_size(STACK).await;
        runtime
            .set_loader(Files(self.clone()), Files(self.clone()))
            .await;
        AsyncContext::full(&runtime).await
    }

    async fn load(self: &Arc<Self>, entry: &Entry, stop: &Stop) -> Result<(), String> {
        let context = self.engine().await.map_err(|e| e.to_string())?;
        until(&context, stop).await;
        let named = |e: String| self.placed(&format!("{}#{}: {e}", entry.0, entry.1));
        let loaded = context
            .async_with(async |ctx| {
                let handler = handler(&ctx, entry).await.catch(&ctx);
                handler.map(drop).map_err(|e| e.to_string())
            })
            .await;
        loaded.unwrap_or_else(|e| Err(e.to_string())).map_err(named)
    }

    async fn answer(self: &Arc<Self>, engine: Result<AsyncContext, Error>, job: Job) {
        let done = match engine {
            Ok(engine) => {
                let run = self.run(engine, &job.entry, job.app, job.input, &job.stop);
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
        app: Context,
        input: Input,
        stop: &Stop,
    ) -> Result<Uuid, Fault> {
        until(&context, stop).await;
        let work = context.async_with(async |ctx| {
            let done = outcome(&ctx, entry, app, input, &self.models).await;
            done.catch(&ctx).map_err(|e| e.to_string())
        });
        let done = tokio::select! {
            done = work => done.unwrap_or_else(|e| Err(e.to_string())),
            // A call under way is let go of: what it holds, it frees.
            _ = stop.0 .1.notified() => return Err(Fault::TimedOut),
        };
        let done = done.map_err(|e| Fault::broken(self.placed(&e)))?;
        let text = |name: &str| done[name].as_str().map(str::to_string);
        if let Some(id) = text("id") {
            return id
                .parse()
                .map_err(|_| Fault::broken(format!("it answered with {id:?}, which is no id")));
        }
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
            Some(_) => Fault::broken(message),
            None => Fault::broken(self.placed(&text("broken").unwrap_or_default())),
        })
    }

    /// `text`, a message with a stack, with the places it names in what runs
    /// as places in the project's files.
    fn placed(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for line in text.trim_end().lines() {
            if !out.is_empty() {
                out.push('\n');
            }
            // Of what Atom itself runs, the reader has nothing.
            if line.trim_start().starts_with("at") && line.contains("(atom:prelude") {
                out.pop();
                continue;
            }
            out.push_str(&self.placed_line(line).unwrap_or_else(|| line.into()));
        }
        out
    }

    fn placed_line(&self, line: &str) -> Option<String> {
        let (file, script): (&String, &Script) =
            (self.scripts.iter()).find(|(file, _)| line.contains(&format!("{file}:")))?;
        let (before, after) = line.split_once(&format!("{file}:"))?;
        let mut numbers = after.split(|c: char| !c.is_ascii_digit());
        let row: u32 = numbers.next()?.parse().ok()?;
        let column: Option<u32> = numbers.next().and_then(|n| n.parse().ok());
        let mut used = row.to_string().len();
        if let Some(column) = column {
            used += 1 + column.to_string().len();
        }
        let (row, column) = script.original(row, column.unwrap_or(1));
        Some(format!("{before}{file}:{row}:{column}{}", &after[used..]))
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
    let module: rquickjs::Object = Module::import(ctx, file.as_str())?.into_future().await?;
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
    let handler = handler(ctx, entry).await?;
    let prelude: rquickjs::Object = Module::import(ctx, PRELUDE_NAME)?.into_future().await?;
    let prelude: Function = prelude.get("default")?;
    let run: Function = prelude.call((call, log, Js(about), Js(Json::Object(input))))?;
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
    let model = text(0, "a model")?;
    Ok(match method {
        "get" => Json::Object(app.get(model, id(1)?).await?.fields),
        "list" => {
            let all = app.list(model, &args[1]).await?;
            all.into_iter().map(|r| Json::Object(r.fields)).collect()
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

/// The project's scripts, as what an `import` finds.
struct Files(Arc<Code>);

impl Resolver for Files {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> Result<String, Error> {
        // Atom's own import of a handler names the file.
        if name == PRELUDE_NAME || self.0.scripts.contains_key(name) {
            return Ok(name.into());
        }
        let from = self.0.scripts.get(base).and_then(|s| s.imports.get(name));
        from.cloned()
            .ok_or_else(|| Error::new_resolving(base, name))
    }
}

impl Loader for Files {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> Result<Module<'js, Declared>, Error> {
        self.0.module(ctx, name)
    }
}

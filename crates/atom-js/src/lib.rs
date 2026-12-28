//! The scripts of an app's operations, run by QuickJS.
//!
//! This registers each script with [`Operations::operation`], as a program
//! registers its functions of Rust: Atom knows no difference. A script gets
//! what its [`Context`] offers and nothing else: no files, no network, no
//! packages, no environment.
//!
//! Every call has an engine of its own, so nothing of one is left to the next.
//! It runs on a thread for blocking work, not on one that serves requests, and
//! stops when Atom gives the call up.
//!
//! The engine shares the process with Atom and its keys. It keeps an app's own
//! code to the rules; it is no wall between people who do not trust each other.

mod convert;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use atom_app::operations::{Context, Fault, Input, Operations};
use atom_app::App;
use proton_script::{Module as Script, Scripts};
use rquickjs::function::{Async, Func};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{
    AsyncContext, AsyncRuntime, CatchResultExt, Ctx, Error, Function, Module, Promise, Value,
};
use serde_json::{json, Value as Json};
use uuid::Uuid;

use convert::{from_js, Js};

/// The memory one call may take.
const MEMORY: usize = 64 << 20;
/// The stack of the engine, within that of its thread.
const STACK: usize = 512 << 10;
/// How long the scripts of a project may take to load, all of them.
const LOADING: Duration = Duration::from_secs(5);

const PRELUDE: &str = include_str!("prelude.js");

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
    let engine = Arc::new(Engine {
        scripts,
        models: models.into(),
    });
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
        engine.check(entry.clone()).await?;
        let engine = engine.clone();
        out = out.operation(&name, move |ctx: Context, input: Input| {
            let (engine, entry) = (engine.clone(), entry.clone());
            async move { engine.call(entry, ctx, input).await }
        });
    }
    Ok(out)
}

/// The scripts of a project, ready to run.
struct Engine {
    scripts: Scripts,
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

impl Engine {
    async fn call(
        self: Arc<Self>,
        entry: Entry,
        ctx: Context,
        input: Input,
    ) -> Result<Uuid, Fault> {
        let stop = Stop::default();
        let _until = Until(stop.clone());
        self.on_a_thread(stop, move |engine, stop| async move {
            engine.run(&entry, ctx, input, &stop).await
        })
        .await
        .unwrap_or_else(|e| Err(Fault::broken(e)))
    }

    /// Load the script of `entry` alone: does it run, and export a function?
    async fn check(self: &Arc<Self>, entry: Entry) -> Result<(), String> {
        let stop = Stop::default();
        let _until = Until(stop.clone());
        let loaded = self
            .clone()
            .on_a_thread(stop, move |engine, stop| async move {
                engine.load(&entry, &stop).await
            });
        match tokio::time::timeout(LOADING, loaded).await {
            Ok(done) => done?,
            Err(_) => Err("a script did not load in time: only functions belong at its top".into()),
        }
    }

    /// Do `what` on a thread of its own, which may block.
    async fn on_a_thread<T, Fut>(
        self: Arc<Self>,
        stop: Stop,
        what: impl FnOnce(Arc<Self>, Stop) -> Fut + Send + 'static,
    ) -> Result<T, String>
    where
        T: Send + 'static,
        Fut: std::future::Future<Output = T>,
    {
        let here = tokio::runtime::Handle::current();
        let span = tracing::Span::current();
        tokio::task::spawn_blocking(move || {
            let _in = span.entered();
            here.block_on(what(self, stop))
        })
        .await
        .map_err(|e| format!("its engine stopped: {e}"))
    }

    /// An engine with the project's scripts to import, that ends with `stop`.
    async fn engine(self: &Arc<Self>, stop: &Stop) -> Result<AsyncContext, Error> {
        let runtime = AsyncRuntime::new()?;
        runtime.set_memory_limit(MEMORY).await;
        runtime.set_max_stack_size(STACK).await;
        let stop = stop.clone();
        let ended = Box::new(move || stop.is_set());
        runtime.set_interrupt_handler(Some(ended)).await;
        runtime
            .set_loader(Files(self.clone()), Files(self.clone()))
            .await;
        AsyncContext::full(&runtime).await
    }

    async fn load(self: &Arc<Self>, entry: &Entry, stop: &Stop) -> Result<(), String> {
        let context = self.engine(stop).await.map_err(|e| e.to_string())?;
        let named = |e: String| self.placed(&format!("{}#{}: {e}", entry.0, entry.1));
        let loaded = context
            .async_with(async |ctx| {
                let handler = handler(&ctx, entry).await.catch(&ctx);
                handler.map(drop).map_err(|e| e.to_string())
            })
            .await;
        loaded.unwrap_or_else(|e| Err(e.to_string())).map_err(named)
    }

    async fn run(
        self: &Arc<Self>,
        entry: &Entry,
        app: Context,
        input: Input,
        stop: &Stop,
    ) -> Result<Uuid, Fault> {
        let broken = |e: Error| Fault::broken(format!("its engine did not start: {e}"));
        let context = self.engine(stop).await.map_err(broken)?;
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
            if line.trim_start().starts_with("at") && line.contains("(eval_script") {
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
    let prelude: Function = ctx.eval(PRELUDE)?;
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
        "get" => Json::Object(app.get(model, id(1)?).await?.0),
        "list" => {
            let all = app.list(model, &args[1]).await?;
            all.into_iter().map(|r| Json::Object(r.0)).collect()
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
            app.add_member(model, id(1)?, text(2, "a field")?, id(3)?)
                .await?;
            Json::Null
        }
        "removeMember" => {
            app.remove_member(model, id(1)?, text(2, "a field")?, id(3)?)
                .await?;
            Json::Null
        }
        _ => return Err(Fault::broken(format!("there is no `{method}`"))),
    })
}

/// The project's scripts, as what an `import` finds.
struct Files(Arc<Engine>);

impl Resolver for Files {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> Result<String, Error> {
        // Atom's own import of a handler names the file.
        if self.0.scripts.contains_key(name) {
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
        let script = self.0.scripts.get(name);
        let script = script.ok_or_else(|| Error::new_loading(name))?;
        Module::declare(ctx.clone(), name, script.code.as_str())
    }
}

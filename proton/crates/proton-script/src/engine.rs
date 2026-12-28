//! The scripts in QuickJS, under the limits that Atom runs them with.
//!
//! What can run is what loads here: [`Code::load`] is asked by `proton check`,
//! by a release and by Atom as it starts, so none of them finds a script fine
//! that another refuses. A script has no files and no network, and of
//! the environment only what the project declares.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rquickjs::function::This;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::{Declared, WriteOptions};
use rquickjs::{
    CatchResultExt, Context, Ctx, Error, Function, Module, Object, Runtime, Type, Value,
};

use crate::Scripts;

/// The memory one engine may take.
pub const MEMORY: usize = 64 << 20;
/// The stack of an engine, within that of its thread.
pub const STACK: usize = 512 << 10;
/// How long a script may take to load, with those it imports.
const LOADING: Duration = Duration::from_secs(5);

/// The scripts of a project, ready to run.
pub struct Code {
    scripts: Scripts,
    /// Those of the program itself, by names that no script can have.
    own: BTreeMap<&'static str, &'static str>,
    /// Each of them all, as QuickJS runs it.
    compiled: BTreeMap<String, Vec<u8>>,
}

/// Why a script cannot run an operation.
#[derive(Debug, PartialEq)]
pub enum Wrong {
    /// It does not load: why, with the places in the project's files.
    Fails(String),
    /// It exports no such name, but these.
    Lacks(Vec<String>),
    /// It exports this under the name, and no function.
    Is(&'static str),
}

impl Code {
    /// `scripts` and `own` as bytecode, so that no engine reads them anew.
    pub fn new(
        scripts: Scripts,
        own: BTreeMap<&'static str, &'static str>,
    ) -> Result<Arc<Self>, String> {
        let start = |e: Error| e.to_string();
        let runtime = Runtime::new().map_err(start)?;
        let sources = Arc::new(Self {
            scripts,
            own,
            compiled: BTreeMap::new(),
        });
        // An import is looked for as soon as a file is read.
        runtime.set_loader(Files(sources.clone()), Files(sources.clone()));
        let context = Context::full(&runtime).map_err(start)?;
        let mut compiled = BTreeMap::new();
        let own = sources.own.keys().copied();
        for name in sources.scripts.keys().map(String::as_str).chain(own) {
            let bytes = context.with(|ctx| {
                let module = sources.module(&ctx, name);
                let bytes = module.and_then(|m| m.write(WriteOptions::default()));
                (bytes.catch(&ctx)).map_err(|e| sources.placed(&format!("{name}: {e}")))
            })?;
            compiled.insert(name.to_string(), bytes);
        }
        Ok(Arc::new(Self {
            scripts: sources.scripts.clone(),
            own: sources.own.clone(),
            compiled,
        }))
    }

    /// Run the top of `file` in an engine of its own: does it load, and export
    /// a function as `export`?
    pub fn load(self: &Arc<Self>, file: &str, export: &str) -> Result<(), Wrong> {
        let fails = |e: Error| Wrong::Fails(e.to_string());
        let runtime = Runtime::new().map_err(fails)?;
        runtime.set_memory_limit(MEMORY);
        runtime.set_max_stack_size(STACK);
        let until = Instant::now() + LOADING;
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > until)));
        runtime.set_loader(Files(self.clone()), Files(self.clone()));
        let context = Context::full(&runtime).map_err(fails)?;
        context.with(|ctx| {
            let module = Module::import(&ctx, file).and_then(|m| m.finish::<Object>());
            let module = module.catch(&ctx).map_err(|e| {
                Wrong::Fails(match Instant::now() > until {
                    true => "it did not load in time: only functions belong at its top".into(),
                    false => self.placed(&e.to_string()),
                })
            })?;
            let names = module.keys::<String>().collect::<Result<Vec<_>, _>>();
            let names = names.map_err(fails)?;
            if !names.iter().any(|name| name == export) {
                return Err(Wrong::Lacks(names));
            }
            let value: Value = module.get(export).map_err(fails)?;
            let Some(function) = value.as_function() else {
                return Err(Wrong::Is(what(&value)));
            };
            let text = function.get::<_, Function>("toString");
            let text = text.and_then(|f| f.call::<_, String>((This(function.clone()),)));
            match text.is_ok_and(|t| t.starts_with("class")) {
                true => Err(Wrong::Is("a class")),
                false => Ok(()),
            }
        })
    }

    /// The script `name`: compiled, once it is.
    fn module<'js>(&self, ctx: &Ctx<'js>, name: &str) -> Result<Module<'js, Declared>, Error> {
        if let Some(compiled) = self.compiled.get(name) {
            // SAFETY: `new` wrote these bytes in this process, with the same
            // QuickJS, and nothing has changed them since.
            return unsafe { Module::load(ctx.clone(), compiled) };
        }
        let script = self.scripts.get(name).map(|script| script.code.as_str());
        let source = script.or_else(|| self.own.get(name).copied());
        Module::declare(ctx.clone(), name, source.ok_or(Error::new_loading(name))?)
    }

    /// `text`, a message with a stack, with the places it names in what runs
    /// as places in the project's files.
    pub fn placed(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for line in text.trim_end().lines() {
            if !out.is_empty() {
                out.push('\n');
            }
            // Of what the program itself runs, the reader has nothing.
            let own = |name: &&str| line.contains(&format!("({name}"));
            if line.trim_start().starts_with("at") && self.own.keys().any(own) {
                out.pop();
                continue;
            }
            out.push_str(&self.placed_line(line).unwrap_or_else(|| line.into()));
        }
        out
    }

    fn placed_line(&self, line: &str) -> Option<String> {
        let (file, script) =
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

/// What `value` is, that is no function.
fn what(value: &Value) -> &'static str {
    match value.type_of() {
        Type::Int | Type::Float | Type::BigInt => "a number",
        Type::String => "text",
        Type::Bool => "a boolean",
        Type::Array => "an array",
        Type::Promise => "a promise",
        Type::Null => "null",
        Type::Undefined | Type::Uninitialized => "undefined",
        _ => "an object",
    }
}

/// The scripts, as what an `import` finds.
pub struct Files(pub Arc<Code>);

impl Resolver for Files {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> Result<String, Error> {
        let code = &self.0;
        let from = code.scripts.get(base).and_then(|s| s.imports.get(name));
        if let Some(file) = from {
            return Ok(file.clone());
        }
        // The import of a handler, which no script makes, names the file.
        match code.own.contains_key(name) || code.scripts.contains_key(name) {
            true => Ok(name.into()),
            false => Err(Error::new_resolving(base, name)),
        }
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

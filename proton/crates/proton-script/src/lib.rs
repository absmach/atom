//! The scripts of an app's own code (`operations/*.ts`), made ready to run: its
//! operations, its functions and its hooks.
//!
//! [`prepare`] reads each script a handler names, with the project's own files
//! it imports, takes the types off, loads it as Atom does ([`engine`]), and says
//! what is wrong. [`types`] writes the types they are written against.

use std::collections::BTreeMap;
use std::path::Path;

use oxc::allocator::Allocator;
use oxc::ast::ast::Statement;
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{GetSpan, SourceType, Span};
use oxc::transformer::{TransformOptions, Transformer};
use proton_core::functions::Hook;
use proton_core::operations::{Handler, Operation};
use proton_core::Diagnostic;

pub mod engine;
mod types;

use engine::Wrong;
pub use types::{types, TYPES_FILE};

/// One script, as JavaScript.
#[derive(Clone, Debug)]
pub struct Module {
    pub code: String,
    /// The file each of its imports names.
    pub imports: BTreeMap<String, String>,
    /// Where a line and column of `code` came from: both from 0, in order.
    places: Vec<((u32, u32), (u32, u32))>,
}

impl Module {
    /// The line and column in the project's file of a place in `code`; both
    /// from 1.
    pub fn original(&self, line: u32, column: u32) -> (u32, u32) {
        let at = (line.saturating_sub(1), column.saturating_sub(1));
        let next = self.places.partition_point(|(made, _)| *made <= at);
        match next.checked_sub(1).and_then(|n| self.places.get(n)) {
            Some((_, (line, column))) => (line + 1, column + 1),
            None => (line, column),
        }
    }
}

/// The scripts of a project by file, `operations/reserve.ts`.
pub type Scripts = BTreeMap<String, Module>;

/// The text that runs for `file`: its own and that of the files it imports.
pub fn text(scripts: &Scripts, file: &str) -> String {
    let (mut next, mut seen) = (vec![file], BTreeMap::new());
    while let Some(file) = next.pop() {
        if let (false, Some(script)) = (seen.contains_key(file), scripts.get(file)) {
            seen.insert(file, script.code.as_str());
            next.extend(script.imports.values().map(String::as_str));
        }
    }
    let texts = seen
        .into_iter()
        .map(|(file, code)| format!("// {file}\n{code}"));
    texts.collect()
}

/// One export that Atom calls.
struct Entry<'a> {
    name: &'a str,
    file: &'a str,
    export: &'a str,
    /// Its type: `Operation<"Item.reserve">`.
    ty: String,
    /// What it mostly takes from its context.
    takes: &'static str,
}

impl Entry<'_> {
    fn written(&self) -> String {
        let (export, ty, takes) = (self.export, &self.ty, self.takes);
        format!("export const {export}: {ty} = async ({{ {takes} }}, input) => {{ … }}")
    }
}

fn entries<'a>(operations: &'a [Operation], hooks: &'a [Hook]) -> Vec<Entry<'a>> {
    let entry = |name: &'a str, handler: &'a Handler, ty: &str, takes| match handler {
        Handler::Script { file, export } => Some(Entry {
            name,
            file,
            export,
            ty: format!("{ty}<{name:?}>"),
            takes,
        }),
        Handler::Native(_) => None,
    };
    let operations = operations.iter().filter_map(|of| match of.outside {
        None => entry(
            &of.name,
            &of.handler,
            "Operation",
            "db, target, caller, fail",
        ),
        Some(_) => entry(
            &of.name,
            &of.handler,
            "AppFunction",
            "db, target, run, fetch, secrets",
        ),
    });
    let hooks = (hooks.iter()).filter_map(|of| {
        entry(
            &of.name,
            &of.handler,
            "Hook",
            "run, fetch, secrets, crypto, fail",
        )
    });
    operations.chain(hooks).collect()
}

/// Make the scripts of `operations` and `hooks` ready, from the project in
/// `dir`.
pub fn prepare(
    dir: &Path,
    operations: &[Operation],
    hooks: &[Hook],
) -> Result<Scripts, Vec<Diagnostic>> {
    let entries = entries(operations, hooks);
    let mut out = Scripts::new();
    let mut diags = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut next: Vec<(String, String)> = (entries.iter())
        .map(|of| (of.file.to_string(), format!("proton.toml, {:?}", of.name)))
        .collect();
    while let Some((file, from)) = next.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let text = match std::fs::read_to_string(dir.join(&file)) {
            Ok(text) => text,
            Err(e) => {
                let says = format!("{from} names {file}, which cannot be read: {e}");
                let mut d = Diagnostic::new("P0194", says).in_file(&file);
                let named: Vec<String> = (entries.iter())
                    .filter(|of| of.file == file)
                    .map(Entry::written)
                    .collect();
                if !named.is_empty() {
                    d = d.help(format!(
                        "write it, against the types in {TYPES_FILE}: {}",
                        named.join(", and ")
                    ));
                }
                diags.push(d);
                continue;
            }
        };
        match module(dir, &file, &text) {
            Ok(module) => {
                let imports = module.imports.values();
                next.extend(imports.map(|to| (to.clone(), file.clone())));
                out.insert(file, module);
            }
            Err(d) => diags.extend(d),
        }
    }
    if !diags.is_empty() {
        return Err(diags);
    }
    if out.is_empty() {
        return Ok(out);
    }
    let code = match engine::Code::new(out.clone(), BTreeMap::new()) {
        Ok(code) => code,
        Err(e) => return Err(vec![Diagnostic::new("P0194", e)]),
    };
    for of in &entries {
        let (file, export) = (of.file, of.export);
        let Err(wrong) = code.load(file, export) else {
            continue;
        };
        let write = of.written();
        let (code, says, help) = match wrong {
            Wrong::Fails(why) => ("P0194", format!("{file} does not load: {why}"), None),
            Wrong::Is(what) => {
                let says = format!("`{export}` is {what} and no function");
                ("P0195", says, Some(write))
            }
            Wrong::Lacks(known) => {
                let help = match known.is_empty() {
                    true => write,
                    false => format!("it exports {}", known.join(", ")),
                };
                ("P0195", format!("{file} exports no `{export}`"), Some(help))
            }
        };
        let mut d = Diagnostic::new(code, format!("`{}`: {says}", of.name)).in_file(file);
        if let Some(help) = help {
            d = d.help(help);
        }
        diags.push(d);
    }
    match diags.is_empty() {
        true => Ok(out),
        false => Err(diags),
    }
}

/// The line and column of byte `at` of `text`, both from 1.
fn place(text: &str, at: u32) -> (usize, usize) {
    let before = text.get(..at as usize).unwrap_or(text);
    let start = before.rfind('\n').map_or(0, |n| n + 1);
    (
        before.matches('\n').count() + 1,
        before[start..].chars().count() + 1,
    )
}

fn module(dir: &Path, file: &str, text: &str) -> Result<Module, Vec<Diagnostic>> {
    let at = |span: Span| {
        let (line, column) = place(text, span.start);
        format!("line {line}, column {column}")
    };
    let wrong = |errors: Vec<OxcDiagnostic>| -> Vec<Diagnostic> {
        (errors.into_iter())
            .map(|e| {
                let mut d = Diagnostic::new("P0194", e.message.to_string()).in_file(file);
                if let Some(label) = e.labels.as_ref().and_then(|l| l.first()) {
                    d = d.at(at(Span::empty(label.offset() as u32)));
                }
                match &e.help {
                    Some(help) => d.help(help.to_string()),
                    None => d,
                }
            })
            .collect()
    };
    let source = SourceType::from_path(file)
        .unwrap_or_default()
        .with_module(true);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, source).parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return Err(wrong(parsed.errors));
    }
    let mut program = parsed.program;
    let checked = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_excess_capacity(2.0)
        .build(&program);
    if !checked.errors.is_empty() {
        return Err(wrong(checked.errors));
    }
    let scoping = checked.semantic.into_scoping();
    let options = TransformOptions::default();
    let made = Transformer::new(&allocator, Path::new(file), &options)
        .build_with_scoping(scoping, &mut program);
    if !made.errors.is_empty() {
        return Err(wrong(made.errors));
    }

    // The imports left are of values: those of types went with the types.
    let mut diags = Vec::new();
    let mut imports = BTreeMap::new();
    for of in &program.body {
        let name = match of {
            Statement::ImportDeclaration(i) => Some(&i.source),
            Statement::ExportNamedDeclaration(e) => e.source.as_ref(),
            Statement::ExportAllDeclaration(e) => Some(&e.source),
            _ => None,
        };
        let Some(name) = name else { continue };
        match resolve(dir, file, &name.value) {
            Ok(to) => {
                imports.insert(name.value.to_string(), to);
            }
            Err((says, help)) => diags.push(
                Diagnostic::new("P0196", says)
                    .in_file(file)
                    .at(at(name.span()))
                    .help(help),
            ),
        }
    }
    if let Some(import) = parsed.module_record.dynamic_imports.first() {
        diags.push(
            Diagnostic::new("P0196", "an operation imports at the top of its file")
                .in_file(file)
                .at(at(import.span))
                .help("import { … } from \"./other\""),
        );
    }
    if !diags.is_empty() {
        return Err(diags);
    }
    let options = CodegenOptions {
        source_map_path: Some(file.into()),
        ..CodegenOptions::default()
    };
    let code = Codegen::new().with_options(options).build(&program);
    let places = code.map.map_or(Vec::new(), |map| {
        (map.get_tokens())
            .map(|t| {
                (
                    (t.get_dst_line(), t.get_dst_col()),
                    (t.get_src_line(), t.get_src_col()),
                )
            })
            .collect()
    });
    Ok(Module {
        code: code.code,
        imports,
        places,
    })
}

/// The file `name`, imported in `from`, is: one of the project's operations.
fn resolve(dir: &Path, from: &str, name: &str) -> Result<String, (String, String)> {
    if !name.starts_with("./") && !name.starts_with("../") {
        return Err((
            format!("`{name}` is not a file of the project"),
            "an operation runs without packages: import files of operations/, as in \"./price\""
                .into(),
        ));
    }
    let mut path: Vec<&str> = from.split('/').collect();
    path.pop();
    for part in name.split('/') {
        match part {
            "." => {}
            ".." => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    let path = path.join("/");
    if path.starts_with("operations/") {
        let as_ts = path.strip_suffix(".js").map(|p| format!("{p}.ts"));
        let named = [
            Some(path.clone()),
            as_ts,
            Some(format!("{path}.ts")),
            Some(format!("{path}.js")),
        ];
        let script = |p: &String| p.ends_with(".ts") || p.ends_with(".js");
        let found = (named.into_iter().flatten()).find(|p| script(p) && dir.join(p).is_file());
        if let Some(found) = found {
            return Ok(found);
        }
    }
    Err((
        format!("`{name}` names no file in operations/"),
        "a file of operations/ ends in .ts or .js".into(),
    ))
}

#[cfg(test)]
mod tests;

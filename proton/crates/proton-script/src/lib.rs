//! The scripts of an app's operations (`operations/*.ts`), made ready to run.
//!
//! [`prepare`] reads each script a handler names, with the project's own files
//! it imports, takes the types off and says what is wrong with them. Nothing of
//! them runs here. [`types`] writes the types they are written against.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc::allocator::Allocator;
use oxc::ast::ast::{BindingPatternKind, Declaration, Expression, Program, Statement};
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{GetSpan, SourceType, Span};
use oxc::syntax::module_record::{ExportExportName, ExportLocalName};
use oxc::transformer::{TransformOptions, Transformer};
use proton_core::operations::{Handler, Operation};
use proton_core::Diagnostic;

mod types;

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

/// Make the scripts of `operations` ready, from the project in `dir`.
pub fn prepare(dir: &Path, operations: &[Operation]) -> Result<Scripts, Vec<Diagnostic>> {
    let mut out = Scripts::new();
    let mut diags = Vec::new();
    let mut exports: BTreeMap<String, Option<Exports>> = BTreeMap::new();
    let mut next: Vec<(String, String)> = operations
        .iter()
        .filter_map(|of| match &of.handler {
            Handler::Script { file, .. } => {
                Some((file.clone(), format!("proton.toml, {:?}", of.name)))
            }
            Handler::Native(_) => None,
        })
        .collect();
    while let Some((file, from)) = next.pop() {
        if exports.contains_key(&file) {
            continue;
        }
        let text = match std::fs::read_to_string(dir.join(&file)) {
            Ok(text) => text,
            Err(e) => {
                let says = format!("{from} names {file}, which cannot be read: {e}");
                let mut d = Diagnostic::new("P0194", says).in_file(&file);
                let named: Vec<String> = (operations.iter())
                    .filter_map(|of| match &of.handler {
                        Handler::Script { file: f, export } if *f == file => {
                            Some(format!("export const {export}: Operation<{:?}>", of.name))
                        }
                        Handler::Script { .. } | Handler::Native(_) => None,
                    })
                    .collect();
                if !named.is_empty() {
                    d = d.help(format!(
                        "write it, against the types in {TYPES_FILE}: {} = async ({{ db, target, caller, fail }}, input) => {{ … }}",
                        named.join(", and ")
                    ));
                }
                diags.push(d);
                exports.insert(file, None);
                continue;
            }
        };
        match module(dir, &file, &text) {
            Ok((module, exported)) => {
                let imports = module.imports.values();
                next.extend(imports.map(|to| (to.clone(), file.clone())));
                exports.insert(file.clone(), Some(exported));
                out.insert(file, module);
            }
            Err(d) => {
                diags.extend(d);
                exports.insert(file, None);
            }
        }
    }
    for of in operations {
        let Handler::Script { file, export } = &of.handler else {
            continue;
        };
        let write = format!(
            "export const {export}: Operation<{:?}> = async (…) => …",
            of.name
        );
        let (says, at, help) = match find(&exports, file, export) {
            // What is wrong with the file is said already.
            Found::Unread | Found::There(_, None) => continue,
            Found::There(from, Some((what, at))) => {
                let says = format!("`{}`: `{export}` is {what} and no function", of.name);
                (says, Some((from, at)), write)
            }
            Found::Not(known) => {
                let says = format!("`{}`: {file} exports no `{export}`", of.name);
                let help = match known.is_empty() {
                    true => write,
                    false => format!("it exports {}", known.join(", ")),
                };
                (says, None, help)
            }
        };
        let d = Diagnostic::new("P0195", says).help(help);
        diags.push(match at {
            Some((from, at)) => d.in_file(from).at(at.clone()),
            None => d.in_file(file),
        });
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

/// What clearly is no function: what it is, and where.
type NoFunction = (&'static str, String);

/// What a script exports.
struct Exports {
    /// By name. What only running it tells is left to the engine.
    own: BTreeMap<String, Option<NoFunction>>,
    /// The files whose exports are its own too: `export * from "./other"`.
    all_of: Vec<String>,
}

enum Found<'a> {
    /// In this file.
    There(&'a str, Option<&'a NoFunction>),
    /// These are.
    Not(Vec<&'a str>),
    /// One of the files that may have it could not be read.
    Unread,
}

/// `name` among the exports of `file`: its own first, as the engine takes them.
fn find<'a>(
    exports: &'a BTreeMap<String, Option<Exports>>,
    file: &'a str,
    name: &str,
) -> Found<'a> {
    let (mut next, mut seen) = (vec![file], BTreeSet::new());
    let (mut known, mut unread) = (Vec::new(), false);
    while let Some(file) = next.pop() {
        if !seen.insert(file) {
            continue;
        }
        let Some(Some(of)) = exports.get(file) else {
            unread = true;
            continue;
        };
        if let Some(is) = of.own.get(name) {
            return Found::There(file, is.as_ref());
        }
        known.extend(of.own.keys().map(String::as_str));
        // The default of another file is not among them.
        if name != "default" {
            next.extend(of.all_of.iter().map(String::as_str));
        }
    }
    match unread {
        true => Found::Unread,
        false => Found::Not(known),
    }
}

/// A script as JavaScript, and what it exports.
type Made = (Module, Exports);

/// What `e` is, when that is no function to call.
fn no_function(e: &Expression) -> Option<&'static str> {
    Some(match e.without_parentheses() {
        Expression::BooleanLiteral(_) => "a boolean",
        Expression::NullLiteral(_) => "null",
        Expression::NumericLiteral(_) | Expression::BigIntLiteral(_) => "a number",
        Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => "text",
        Expression::RegExpLiteral(_) => "a pattern",
        Expression::ObjectExpression(_) => "an object",
        Expression::ArrayExpression(_) => "an array",
        Expression::ClassExpression(_) => "a class",
        _ => return None,
    })
}

/// The names at the top of `program` that are no function, and never become
/// one: its classes and constants.
fn no_functions<'a>(program: &'a Program) -> BTreeMap<&'a str, (&'static str, Span)> {
    let mut out = BTreeMap::new();
    for of in &program.body {
        let (constants, class) = match of {
            Statement::VariableDeclaration(v) => (Some(v), None),
            Statement::ClassDeclaration(c) => (None, Some(c)),
            Statement::ExportNamedDeclaration(e) => match &e.declaration {
                Some(Declaration::VariableDeclaration(v)) => (Some(v), None),
                Some(Declaration::ClassDeclaration(c)) => (None, Some(c)),
                _ => continue,
            },
            _ => continue,
        };
        if let Some(name) = class.and_then(|c| c.id.as_ref()) {
            out.insert(name.name.as_str(), ("a class", name.span));
        }
        for d in constants.iter().filter(|v| v.kind.is_const()) {
            for d in &d.declarations {
                let what = d.init.as_ref().and_then(no_function);
                if let (BindingPatternKind::BindingIdentifier(name), Some(what)) =
                    (&d.id.kind, what)
                {
                    out.insert(name.name.as_str(), (what, name.span));
                }
            }
        }
    }
    out
}

fn module(dir: &Path, file: &str, text: &str) -> Result<Made, Vec<Diagnostic>> {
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
    let mut all_of = Vec::new();
    for of in &program.body {
        let (name, all) = match of {
            Statement::ImportDeclaration(i) => (Some(&i.source), false),
            Statement::ExportNamedDeclaration(e) => (e.source.as_ref(), false),
            Statement::ExportAllDeclaration(e) => (Some(&e.source), e.exported.is_none()),
            _ => (None, false),
        };
        let Some(name) = name else { continue };
        match resolve(dir, file, &name.value) {
            Ok(to) => {
                if all {
                    all_of.push(to.clone());
                }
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
    let record = parsed.module_record;
    if let Some(import) = record.dynamic_imports.first() {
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
    let names = record.exported_bindings.keys();
    let mut own: BTreeMap<_, _> = names.map(|name| (name.to_string(), None)).collect();
    let values = no_functions(&program);
    for e in &record.local_export_entries {
        if let (ExportExportName::Name(name), ExportLocalName::Name(of)) =
            (&e.export_name, &e.local_name)
        {
            if let Some((what, span)) = values.get(of.name.as_str()) {
                own.insert(name.name.to_string(), Some((*what, at(*span))));
            }
        }
    }
    let exports = Exports { own, all_of };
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
    let module = Module {
        code: code.code,
        imports,
        places,
    };
    Ok((module, exports))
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

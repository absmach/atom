//! The client in TypeScript: the app's models as types, then [`RUNTIME`]. The
//! types are in two interfaces, so that no model can take a name the rest of
//! the file, or the language, has a use for.

use proton_core::api::{Kind, Shape, Value};
use proton_core::jobs::Job;
use proton_core::operations::{Answer, Input, InputType, Operation};
use proton_core::policy::Action;
use std::collections::BTreeMap;
use std::fmt::Write;

const RUNTIME: &str = include_str!("runtime.ts");
const HEAD: &str = r#"// The client of this app's API, from its models: change those.
//
//   const atom = connect({ url: "http://localhost:8080", token })
//   const { items, next } = await atom.list("Model", { where: { field: "value" } })
/* eslint-disable */

/** The app's models: what a record holds, and what changes one takes. */
export interface Models {
"#;

pub fn text(shapes: &[Shape], operations: &[Operation], jobs: &[&Job]) -> String {
    let mut out = String::from(HEAD);
    for s in shapes {
        model(&mut out, s, shapes);
    }
    out.push_str(
        "}\n\n/** The app's own operations, for `execute`. */\nexport interface Operations {\n",
    );
    for of in operations {
        let _ = writeln!(out, "  {:?}: {{\n    input: {}", of.name, taken(&of.input));
        let result = match &of.result {
            Answer::One(ty) => value(ty),
            Answer::Fields(fields) => taken(fields),
        };
        let _ = writeln!(out, "    result: {result}\n  }}");
    }
    out.push_str(
        "}\n\n/** The jobs that the app leaves to a server of its own, for `work`, each with \
         the model of its records. */\nexport interface Jobs {\n",
    );
    for of in jobs {
        let _ = writeln!(out, "  {}: {:?}", of.name, of.on);
    }
    out.push_str("}\n");
    out + RUNTIME
}

/// What an operation takes, or answers with, by name.
fn taken(all: &BTreeMap<String, Input>) -> String {
    let mut out = String::from("{\n");
    for (name, of) in all {
        let ty = value(&of.ty);
        let _ = match of.optional {
            true => writeln!(out, "      {name}?: {ty} | null"),
            false => writeln!(out, "      {name}: {ty}"),
        };
    }
    out + "    }"
}

fn value(ty: &InputType) -> String {
    match ty {
        InputType::Long => "Long".into(),
        InputType::String => "string".into(),
        InputType::Bool => "boolean".into(),
        InputType::Enum { values, .. } => one_of(values),
        InputType::Record { .. } => "Id".into(),
    }
}

fn model(out: &mut String, s: &Shape, all: &[Shape]) {
    let m = s.model;
    let known = |name: &str| all.iter().any(|s| s.model.name == name);
    let _ = writeln!(out, "  {}: {{", m.name);
    let _ = writeln!(out, "    record: {{\n      id: Id");
    values(out, &s.record);
    out.push_str("    }\n");
    let create = s.create.as_ref().filter(|_| s.allows(Action::Create));
    let update = s.allows(Action::Update).then_some(&s.update);
    for (name, takes) in [("create", create), ("update", update)] {
        match takes {
            Some(takes) => {
                let _ = writeln!(out, "    {name}: {{");
                values(out, takes);
                out.push_str("    }\n");
            }
            // No rule lets anyone do it.
            None => {
                let _ = writeln!(out, "    {name}: never");
            }
        }
    }
    // What a query may ask of which fields: see `May` in the runtime.
    let fields = |of: fn(&Value) -> bool| {
        let fields = s.record.iter().filter(|v| of(v));
        one_of(&fields.map(|v| v.name.clone()).collect::<Vec<_>>())
    };
    let _ = writeln!(
        out,
        "    holds: {{ sums: {}; times: {}; json: {}; kinds: {} }}",
        fields(|v| v.kind.sums()),
        fields(|v| v.kind.ranks() && !v.kind.sums()),
        fields(|v| !v.kind.compares()),
        fields(|v| v.of.is_some()),
    );
    let refs = s.record.iter().filter_map(|v| match v.kind {
        Kind::Id(Some(target)) if known(target) => Some((v.name.as_str(), target)),
        _ => None,
    });
    named(out, "refs", refs);
    named(out, "sets", s.sets.iter().copied());
    let lists = m.reverses.iter();
    named(
        out,
        "lists",
        lists.map(|(f, r)| (f.as_str(), r.target.as_str())),
    );
    let revision = m.revision().map(|f| vec![f.name.clone()]);
    for (name, values) in [
        ("revision", &revision.unwrap_or_default()),
        ("actions", &m.actions),
        ("shares", &s.shares),
    ] {
        let _ = writeln!(out, "    {name}: {}", one_of(values));
    }
    out.push_str("  }\n");
}

fn named<'a>(out: &mut String, name: &str, all: impl Iterator<Item = (&'a str, &'a str)>) {
    let all: Vec<String> = all.map(|(f, target)| format!("{f}: {target:?}")).collect();
    let _ = match all.is_empty() {
        true => writeln!(out, "    {name}: {{}}"),
        false => writeln!(out, "    {name}: {{ {} }}", all.join("; ")),
    };
}

fn one_of(values: &[String]) -> String {
    let values: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
    match values.is_empty() {
        true => "never".into(),
        false => values.join(" | "),
    }
}

fn values(out: &mut String, values: &[Value]) {
    for v in values {
        let ty = match v.kind {
            Kind::Text | Kind::Caller => "string".into(),
            Kind::Number { .. } | Kind::Time => {
                let number = match v.kind {
                    Kind::Number { large: true } => "Long",
                    _ => "number",
                };
                match v.adds {
                    true => format!("Amount<{number}>"),
                    false => number.into(),
                }
            }
            Kind::Bool => "boolean".into(),
            Kind::OneOf(_, values) => one_of(values),
            Kind::Id(_) => "Id".into(),
            Kind::Json => "unknown".into(),
            Kind::Roles => "string[]".into(),
        };
        let left_out = if v.optional { "?" } else { "" };
        let null = if v.null { " | null" } else { "" };
        let _ = writeln!(out, "      {}{left_out}: {ty}{null}", v.name);
    }
}

//! The client in Go: a struct for each model, then [`RUNTIME`]. A package has
//! one space for all names, so each is taken once ([`Names`]).

use proton_core::api::{Kind, Shape, Value};
use proton_core::jobs::Job;
use proton_core::operations::{Answer, Input, InputType, Operation};
use proton_core::policy::Action;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;

const RUNTIME: &str = include_str!("runtime.go");
const IMPORTS: &str = r#"
import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"iter"
	"log/slog"
	"maps"
	mathrand "math/rand/v2"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
)
"#;

/// What the records of every model can do: an operation takes another name.
const METHODS: [&str; 15] = [
    "All", "Check", "CheckFor", "Create", "Creating", "Delete", "Deleting", "Get", "List", "Share",
    "Shares", "Summary", "Unshare", "Update", "Updating",
];

/// The name of the package a file is in: that of the files beside it, else of
/// its folder.
pub fn package(at: &Path) -> String {
    let folder = at.parent().unwrap_or(Path::new("."));
    let beside = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut beside: Vec<_> = (beside.map(|e| e.path()))
        .filter(|p| p != at && p.extension().is_some_and(|e| e == "go"))
        .filter(|p| !p.to_string_lossy().ends_with("_test.go"))
        .collect();
    beside.sort();
    let named = beside.first().and_then(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        let line = text.lines().find_map(|l| l.strip_prefix("package "))?;
        Some(line.split_whitespace().next()?.to_string())
    });
    named.unwrap_or_else(|| {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let name: String = (name.chars())
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_lowercase();
        let name = name.trim_start_matches(|c: char| c.is_ascii_digit());
        match name {
            "" => "atom".into(),
            name => name.into(),
        }
    })
}

/// Names that are taken.
struct Names(BTreeSet<String>);

impl Names {
    fn of<'a>(taken: impl IntoIterator<Item = &'a str>) -> Self {
        Self(taken.into_iter().map(String::from).collect())
    }

    /// `name`, or with `or` after it as often as it takes.
    fn take(&mut self, name: String, or: &str) -> String {
        let mut name = name;
        while !self.0.insert(name.clone()) {
            name += or;
        }
        name
    }
}

/// The exported names of [`RUNTIME`], and what else `Atom` has.
fn reserved() -> Names {
    let named = RUNTIME.lines().filter_map(|l| {
        let l = l
            .strip_prefix("type ")
            .or_else(|| l.strip_prefix("func (a *Atom) "))
            .or_else(|| l.strip_prefix("func "))?;
        let end = l.find(|c: char| !c.is_alphanumeric())?;
        (end > 0).then(|| &l[..end])
    });
    Names::of(named.chain(["Atom", "JobHandlers"]))
}

/// `serial_number` and `serialNumber` as `SerialNumber`, `id` as `ID`.
fn exported(name: &str) -> String {
    let parts = name.split(|c: char| !c.is_ascii_alphanumeric());
    let parts = parts.filter(|p| !p.is_empty()).map(|p| match p {
        "id" => "ID".to_string(),
        _ => p[..1].to_uppercase() + &p[1..],
    });
    let name: String = parts.collect();
    match name.starts_with(|c: char| c.is_ascii_uppercase()) {
        true => name,
        // A digit first, or nothing that Go lets a name have.
        false => format!("X{name}"),
    }
}

/// Lines in columns, as gofmt lays them out.
fn columns(out: &mut String, lines: &[Vec<String>]) {
    let most = lines.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..most)
        .map(|i| {
            lines
                .iter()
                .filter_map(|l| Some(l.get(i)?.chars().count()))
                .max()
        })
        .map(Option::unwrap_or_default)
        .collect();
    for line in lines {
        let last = line.len() - 1;
        out.push('\t');
        for (i, cell) in line.iter().enumerate() {
            match i == last {
                true => out.push_str(cell),
                false => {
                    let _ = write!(out, "{cell:<width$} ", width = widths[i]);
                }
            }
        }
        out.push('\n');
    }
}

struct Go {
    names: Names,
    /// The types of the enums written so far, by name.
    enums: Vec<(String, String)>,
    enum_types: String,
}

impl Go {
    /// The Go type of a value of a field named `field` of `owner`.
    fn ty(&mut self, kind: Kind, owner: &str, field: &str) -> String {
        match kind {
            Kind::Text | Kind::Caller => "string".into(),
            Kind::Number { .. } => "int64".into(),
            Kind::Time => "Time".into(),
            Kind::Bool => "bool".into(),
            Kind::OneOf(name, values) => self.one_of(name, values, owner, field),
            Kind::Id(_) => "ID".into(),
            Kind::Json => "json.RawMessage".into(),
            Kind::Roles => "[]string".into(),
        }
    }

    fn one_of(
        &mut self,
        name: Option<&str>,
        values: &[String],
        owner: &str,
        field: &str,
    ) -> String {
        let key = match name {
            Some(name) => name.to_string(),
            None => format!("{owner}.{field}"),
        };
        if let Some((_, ty)) = self.enums.iter().find(|(k, _)| *k == key) {
            return ty.clone();
        }
        let ty = match name {
            Some(name) => exported(name),
            None => format!("{owner}{}", exported(field)),
        };
        let ty = self.names.take(ty, "Value");
        let _ = writeln!(
            self.enum_types,
            "\n// {ty} is one of these.\ntype {ty} string\n\nconst ("
        );
        let lines: Vec<Vec<String>> = (values.iter())
            .map(|v| {
                let name = self.names.take(format!("{ty}{}", exported(v)), "Value");
                vec![name, ty.clone(), format!("= {v:?}")]
            })
            .collect();
        columns(&mut self.enum_types, &lines);
        self.enum_types.push_str(")\n");
        self.enums.push((key, ty.clone()));
        ty
    }

    /// A struct of `values`, with `first` before them and the members of `sets`
    /// after them. Answers with the name of each field.
    fn values(
        &mut self,
        out: &mut String,
        (name, says): (&str, &str),
        owner: &str,
        first: &[&str],
        values: &[Value],
        sets: &[(&str, &str)],
    ) -> Vec<String> {
        let mut names = Names::of(["ID"]);
        let mut fields = Vec::new();
        let mut lines = Vec::new();
        for v in values {
            let field = names.take(exported(&v.name), "Field");
            let ty = self.ty(v.kind, owner, &v.name);
            let (ty, tag) = match (v.optional, v.null) {
                (true, _) if v.adds => ("Amount".into(), ",omitzero"),
                (true, true) => (format!("MaybeOf[{ty}]"), ",omitzero"),
                (true, false) => (format!("ChangeOf[{ty}]"), ",omitzero"),
                (false, true) if !ty.starts_with(['[', 'j']) => (format!("*{ty}"), ""),
                (false, _) => (ty, ""),
            };
            lines.push(vec![
                field.clone(),
                ty,
                format!("`json:\"{}{tag}\"`", v.name),
            ]);
            fields.push(field);
        }
        for (set, _) in sets {
            let field = names.take(exported(set), "Set");
            let tag = format!("`json:\"{set}\"`");
            lines.push(vec![field.clone(), "[]ID".into(), tag]);
            fields.push(field);
        }
        let _ = writeln!(out, "\n// {name} {says}\ntype {name} struct {{");
        // What is embedded parts the columns.
        match first {
            [id] => lines.insert(0, id.split(' ').map(String::from).collect()),
            _ => first.iter().for_each(|line| {
                let _ = writeln!(out, "\t{line}");
            }),
        }
        columns(out, &lines);
        out.push_str("}\n");
        fields
    }
}

pub fn text(shapes: &[Shape], operations: &[Operation], jobs: &[&Job], package: &str) -> String {
    let mut go = Go {
        names: reserved(),
        enums: Vec::new(),
        enum_types: String::new(),
    };
    // The models first: they are what people read, and keep their names.
    let types: Vec<String> = (shapes.iter())
        .map(|s| go.names.take(exported(&s.model.name), "Record"))
        .collect();
    let mut out = String::new();
    for (s, ty) in shapes.iter().zip(&types) {
        model(&mut go, &mut out, s, ty, (shapes, &types), operations);
    }
    let head = format!(
        "\n//go:build go1.24\n\n// Package {package} is the client of this app's API, from its models: change those.\n\
         //\n//\tclient := {package}.New({package}.Config{{URL: \"http://localhost:8080\", Token: token}})\n\
         package {package}\n{IMPORTS}"
    );
    let mut atom =
        String::from("\n// Atom is the app's API, for one caller.\ntype Atom struct {\n");
    let mut lines = vec![vec!["conn".to_string(), "*conn".into()]];
    lines.extend(types.iter().map(|ty| vec![ty.clone(), unexported(ty)]));
    columns(&mut atom, &lines);
    atom.push_str("}\n\nfunc over(c *conn) *Atom {\n\treturn &Atom{\n");
    let mut lines = vec![vec!["\tconn:".to_string(), "c,".into()]];
    lines.extend(shapes.iter().zip(&types).map(|(s, ty)| {
        let of = unexported(ty);
        vec![
            format!("\t{ty}:"),
            format!("{of}Over(records{{c, {:?}}}),", s.model.name),
        ]
    }));
    columns(&mut atom, &lines);
    atom.push_str("\t}\n}\n");
    head + &atom + &go.enum_types + &out + &handlers(jobs) + RUNTIME
}

/// The jobs that a server of the app's own does, for `Atom.Work`.
fn handlers(jobs: &[&Job]) -> String {
    let mut names = Names::of([]);
    let named: Vec<(String, &&Job)> = (jobs.iter())
        .map(|job| (names.take(exported(&job.name), "Job"), job))
        .collect();
    let mut out = String::from(
        "\n// JobHandlers is the jobs that the app leaves to a server of its own, each with\n\
         // what does it. One without is for another server.\ntype JobHandlers struct {\n",
    );
    for (name, job) in &named {
        let _ = writeln!(
            out,
            "\t// On a {}.\n\t{name} func(ctx context.Context, job *TakenJob) error",
            job.on
        );
    }
    out.push_str(
        "}\n\nfunc (h JobHandlers) all() map[string]func(context.Context, *TakenJob) error {\n\
         \tall := map[string]func(context.Context, *TakenJob) error{}\n",
    );
    for (name, job) in &named {
        let _ = writeln!(
            out,
            "\tif h.{name} != nil {{\n\t\tall[{:?}] = h.{name}\n\t}}",
            job.name
        );
    }
    out + "\treturn all\n}\n"
}

/// What an operation takes, which may be `left_out`, or answers with.
fn passed(all: &BTreeMap<String, Input>, left_out: bool) -> Vec<Value<'_>> {
    (all.iter())
        .map(|(name, of)| Value {
            name: name.clone(),
            kind: kind(&of.ty),
            null: of.optional,
            optional: of.optional && left_out,
            adds: false,
            of: None,
        })
        .collect()
}

fn kind(ty: &InputType) -> Kind<'_> {
    match ty {
        InputType::Long => Kind::Number { large: true },
        InputType::String => Kind::Text,
        InputType::Bool => Kind::Bool,
        InputType::Enum { name, values } => Kind::OneOf(Some(name), values),
        InputType::Record { model } => Kind::Id(Some(model)),
    }
}

/// The type of what is done with the records of `ty`.
fn unexported(ty: &str) -> String {
    let first = ty
        .chars()
        .take_while(char::is_ascii_uppercase)
        .count()
        .max(1);
    // `HTTPRoute` as `httpRoute`, and `Item` as `item`.
    let end = if first > 1 && first < ty.len() {
        first - 1
    } else {
        first
    };
    ty[..end].to_lowercase() + &ty[end..] + "Records"
}

fn model(
    go: &mut Go,
    out: &mut String,
    s: &Shape,
    ty: &str,
    (shapes, types): (&[Shape], &[String]),
    operations: &[Operation],
) {
    let name = &s.model.name;
    let of = unexported(ty);
    let target = |model: &str| {
        let at = shapes.iter().position(|s| s.model.name == model)?;
        Some(types[at].as_str())
    };
    // What it is read as, with the records its references name.
    let refs: Vec<(&Value, &str)> = (s.record.iter())
        .filter_map(|v| match v.kind {
            Kind::Id(Some(model)) => Some((v, target(model)?)),
            _ => None,
        })
        .collect();
    let mut first = vec!["ID ID `json:\"id\"`"];
    if !refs.is_empty() {
        first.push("rows");
    }
    let says = match s.sets.is_empty() {
        true => format!("is a record of {name}. What the caller may not read is nil."),
        false => format!(
            "is a record of {name}. What the caller may not read is nil, and so is a\n// set that the query does not ask for."
        ),
    };
    let fields = go.values(out, (ty, &says), ty, &first, &s.record, &s.sets);
    let mut taken = Names::of(fields.iter().map(String::as_str));
    for (v, target) in &refs {
        let method = taken.take(exported(&v.name) + "Record", "Joined");
        let _ = writeln!(
            out,
            "\n// {method} is the record that {field} names, if the query joins it and the caller\n\
             // may read it.\nfunc (r {ty}) {method}() *{target} {{\n\treturn joined[{target}](r.rows, {field:?})\n}}",
            field = v.name
        );
    }
    // Its fields, for queries: each by what may be asked of it.
    let mut lines = Vec::new();
    let mut values = Vec::new();
    let mut names = Names(BTreeSet::new());
    let mut field = |name: &str, is: String, with: String| {
        let of = names.take(exported(name), "Field");
        lines.push(vec![of.clone(), is]);
        values.push(vec![format!("\t{of}:"), with + ","]);
    };
    let named = |name: &str, ty: String| {
        let made = format!("field[{ty}]({name:?})");
        (format!("FieldOf[{ty}]"), made)
    };
    let (is, with) = named("id", format!("{ty}, ID"));
    field("id", is, with);
    for v in &s.record {
        let name = v.name.as_str();
        let (is, with) = match v.kind {
            _ if v.of.is_some() => (format!("KindOf[{ty}]"), format!("KindOf[{ty}]{{{name:?}}}")),
            kind if !kind.compares() => {
                let made = format!("DataOf[{ty}]{{part[{ty}]{{{name:?}}}}}");
                (format!("DataOf[{ty}]"), made)
            }
            Kind::Id(Some(model)) if target(model).is_some() => {
                let of = format!("{ty}, {}", target(model).unwrap_or_default());
                (format!("RefOf[{of}]"), format!("ref[{of}]({name:?})"))
            }
            kind => named(name, format!("{ty}, {}", go.ty(kind, ty, name))),
        };
        field(name, is, with);
    }
    let members = |name: &str| format!("MembersOf[{ty}]{{part[{ty}]{{{name:?}}}}}");
    for (name, _) in &s.sets {
        let made = format!("OwnSetOf[{ty}]{{{}}}", members(name));
        field(name, format!("OwnSetOf[{ty}]"), made);
    }
    for name in s.model.reverses.keys() {
        field(name, format!("MembersOf[{ty}]"), members(name));
    }
    let var = go.names.take(format!("{ty}Fields"), "Named");
    let _ = writeln!(
        out,
        "\n// {var} names the fields of {name}, for a Query.\nvar {var} = struct {{"
    );
    columns(out, &lines);
    out.push_str("}{\n");
    for line in &mut values {
        line[0].remove(0);
    }
    columns(out, &values);
    out.push_str("}\n");

    let mut parts = vec![format!("reads[{ty}]")];
    if let Some(create) = s.create.as_ref().filter(|_| s.allows(Action::Create)) {
        let new = go.names.take(format!("{ty}Create"), "Values");
        go.values(
            out,
            (&new, "is what a new one takes."),
            ty,
            &[],
            create,
            &[],
        );
        parts.push(format!("creates[{new}]"));
    }
    let counted = s.model.revision().is_some();
    if s.allows(Action::Update) {
        let new = go.names.take(format!("{ty}Update"), "Values");
        let says = "is what a change of one takes: what is left out stays as it is.";
        go.values(out, (&new, says), ty, &[], &s.update, &[]);
        let kind = if counted { "countedUpdates" } else { "updates" };
        parts.push(format!("{kind}[{new}]"));
    }
    // Atom's own API deletes those it makes.
    if s.create.is_some() && s.allows(Action::Delete) {
        parts.push(if counted { "countedDeletes" } else { "deletes" }.into());
    }
    if !s.shares.is_empty() {
        parts.push("shares".into());
    }
    let mut methods = Names::of(METHODS);
    let sets: Vec<(String, &str)> = (s.sets.iter())
        .map(|(f, _)| (methods.take(exported(f), "Set"), *f))
        .collect();
    let _ = writeln!(out, "\ntype {of} struct {{");
    for part in &parts {
        let _ = writeln!(out, "\t{part}");
    }
    let lines: Vec<_> = sets
        .iter()
        .map(|(f, _)| vec![f.clone(), "SetOf".into()])
        .collect();
    columns(out, &lines);
    let _ = writeln!(out, "}}\n\nfunc {of}Over(r records) {of} {{");
    let mut each: Vec<String> = parts.iter().map(|p| format!("{p}{{r}}")).collect();
    each.extend(sets.iter().map(|(_, f)| format!("SetOf{{r, {f:?}}}")));
    let _ = writeln!(out, "\treturn {of}{{{}}}\n}}", each.join(", "));

    for op in operations.iter().filter(|o| o.model == *name) {
        let method = methods.take(exported(&op.action), "Operation");
        let input = passed(&op.input, true);
        let (takes, sends) = match input.is_empty() {
            true => (String::new(), "struct{}{}"),
            false => {
                let takes = go
                    .names
                    .take(format!("{ty}{}", exported(&op.action)), "Input");
                go.values(
                    out,
                    (&takes, &format!("is what {} takes.", op.name)),
                    ty,
                    &[],
                    &input,
                    &[],
                );
                (format!(", input {takes}"), "input")
            }
        };
        let (gives, what) = match &op.result {
            Answer::One(one) => {
                let gives = go.ty(kind(one), ty, &op.action);
                let what = match one.model() {
                    Some(model) => format!("the id of a {model}"),
                    None => gives.clone(),
                };
                (gives, what)
            }
            Answer::Fields(fields) => {
                let result = format!("{ty}{}Result", exported(&op.action));
                let result = go.names.take(result, "Of");
                let says = format!("is what {} answers with.", op.name);
                go.values(out, (&result, &says), ty, &[], &passed(fields, false), &[]);
                (result.clone(), result)
            }
        };
        let _ = writeln!(
            out,
            "\n// {method} is the operation {}, on the {name} with this id. It answers with\n\
             // {what}.\nfunc (r {of}) {method}(ctx context.Context, id ID{takes}, options ...WriteOption) ({gives}, error) {{\n\
             \treturn execute[{gives}](ctx, r.reads.of.conn, {:?}, id, {sends}, options)\n}}",
            op.name, op.name
        );
    }
}

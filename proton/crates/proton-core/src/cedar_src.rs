//! Cedar as Proton's source format.
//!
//! - `schema/*.cedarschema`: entity types are models. Storage details are
//!   annotations: `@length("1,120")`, `@default("draft")`, `@unique`,
//!   `@search`, `@column("...")`, `@through("ProjectMember")`, `@type("money")`, and on
//!   an entity `@table("...")`, `@indexes("status; workspace, status")`,
//!   `@skip_<property>("reason")`. The entity marked `@tenant` is the tenant
//!   boundary; its attributes of type `Role` are the roles, and
//!   `@includes("editor")` on one makes it include another. Enumerated entity
//!   types (`entity Status enum [...]`) are enums. Declaring a built-in model
//!   (User, Device, Product, Membership) adds fields to it.
//! - `schema/*.cedar`: policies; each names its model with `resource is M`.
//!
//! Both are read into the resolver's internal model table, so resolution,
//! the prelude and every backend are shared with the rest of the compiler.

use crate::diag::Diagnostic;
use crate::policy::{is_atoms, RawRule};
use cedar_policy as cp;
use serde_json::Value as J;
use std::str::FromStr;
use toml::{Table, Value};

/// Built-in models a schema can use or extend: Proton's, and Atom's.
pub(crate) const BUILTINS: [&str; 4] = ["User", "Device", "Product", "Membership"];
pub(crate) const ATOM_BUILTINS: [&str; 7] = [
    "Human",
    "Device",
    "ServiceAccount",
    "Workload",
    "Application",
    "Agent",
    "Membership",
];
const ROLE: &str = crate::cedar::ROLE;

/// The line a Cedar error points at, for diagnostics.
pub(crate) fn error_line(text: &str, e: &dyn miette::Diagnostic) -> Option<String> {
    let label = e.labels()?.next()?;
    let line = text[..label.offset().min(text.len())].matches('\n').count() + 1;
    Some(format!("line {line}"))
}

/// The names given twice in one `{ … }` of a Cedar schema, with the line of
/// the second: attributes, or the keys of an action's `appliesTo`.
fn named_twice(text: &str) -> Vec<(String, usize)> {
    let b = text.as_bytes();
    let (mut i, mut line) = (0, 1);
    // The names of each open block, innermost last.
    let mut open: Vec<Vec<String>> = Vec::new();
    let mut last: Option<String> = None;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            b'\n' => line += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'"' => {
                let start = i + 1;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                last = text.get(start..i.min(b.len())).map(str::to_string);
            }
            b'{' => {
                open.push(Vec::new());
                last = None;
            }
            b'}' => {
                open.pop();
                last = None;
            }
            b':' if b.get(i + 1) == Some(&b':') => i += 1,
            b':' => {
                if let (Some(names), Some(name)) = (open.last_mut(), last.take()) {
                    if names.contains(&name) {
                        out.push((name, line));
                    } else {
                        names.push(name);
                    }
                }
            }
            b'?' => {}
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                last = Some(text[start..i].to_string());
                continue;
            }
            c if c.is_ascii_whitespace() => {}
            _ => last = None,
        }
        i += 1;
    }
    out
}

fn fail(
    file: &str,
    at: impl Into<String>,
    code: &'static str,
    msg: impl Into<String>,
) -> Diagnostic {
    Diagnostic::new(code, msg).in_file(file).at(at)
}

fn split(s: &str, sep: char) -> Vec<String> {
    s.split(sep)
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

fn annotations(j: &J) -> Vec<(String, String)> {
    j.get("annotations")
        .and_then(J::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// The name of a type reference in Cedar's JSON schema format.
fn type_name(t: &J) -> Option<&str> {
    match t["type"].as_str()? {
        "EntityOrCommon" | "Entity" => t["name"].as_str(),
        "Extension" => t["name"].as_str(),
        "Boolean" => Some("Bool"),
        other => Some(other),
    }
}

/// Read one `.cedarschema` file into the resolver's model table.
/// `builtins` are the names that extend a built-in model rather than declare
/// one.
pub(crate) fn schema_table(
    file: &str,
    text: &str,
    builtins: &[&str],
) -> Result<Table, Vec<Diagnostic>> {
    // Cedar keeps one of two attributes of one name, without a word.
    let twice = named_twice(text);
    if !twice.is_empty() {
        return Err(twice
            .into_iter()
            .map(|(name, line)| {
                fail(
                    file,
                    format!("line {line}"),
                    "P0180",
                    format!("`{name}` is named twice"),
                )
            })
            .collect());
    }
    let frag = match cp::SchemaFragment::from_cedarschema_str(text) {
        Ok((f, _)) => f,
        Err(e) => {
            let at = error_line(text, &e).unwrap_or_default();
            return Err(vec![fail(file, at, "P0001", format!("Cedar schema: {e}"))]);
        }
    };
    let json = frag
        .to_json_value()
        .map_err(|e| vec![fail(file, "", "P0001", format!("Cedar schema: {e}"))])?;
    let mut diags = Vec::new();
    let mut out = Table::new();
    let Some(namespaces) = json.as_object() else {
        return Ok(out);
    };
    for (ns_name, ns) in namespaces {
        if !ns_name.is_empty() {
            diags.push(fail(
                file,
                format!("namespace {ns_name}"),
                "P0102",
                "namespaces are not supported yet",
            ));
            continue;
        }
        if ns
            .get("commonTypes")
            .and_then(J::as_object)
            .is_some_and(|o| !o.is_empty())
        {
            diags.push(fail(
                file,
                "type",
                "P0103",
                "common types are not supported yet",
            ));
        }
        // Actions of the app's own (`publish` on a Channel): read, create,
        // update, delete and the field actions are generated.
        let mut custom: std::collections::BTreeMap<String, Vec<Value>> =
            std::collections::BTreeMap::new();
        let mut context = Table::new();
        for (name, a) in ns
            .get("actions")
            .and_then(J::as_object)
            .into_iter()
            .flatten()
        {
            if crate::policy::Action::parse(name).is_some() || name.contains('.') {
                diags.push(
                    fail(file, format!("action {name}"), "P0108", format!("`{name}` is generated by Proton"))
                        .help("every model gets read, create, update and delete, and field policies add actions such as `read.budget`; declare only actions of your own, such as `publish`"),
                );
                continue;
            }
            for m in a["appliesTo"]["resourceTypes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(J::as_str)
            {
                custom
                    .entry(m.to_string())
                    .or_default()
                    .push(Value::String(name.clone()));
            }
            // Its request attributes: strings the runtime supplies, such as a
            // topic's `subtopic` on `publish`.
            let mut attrs = Vec::new();
            for (attr, ty) in a["appliesTo"]["context"]["attributes"]
                .as_object()
                .into_iter()
                .flatten()
            {
                let at = format!("action {name}.context.{attr}");
                if matches!(attr.as_str(), "now" | "platform_roles")
                    || is_atoms(attr)
                    || crate::clock::Part::named(attr).is_some()
                {
                    diags.push(fail(
                        file,
                        at,
                        "P0119",
                        format!("`context.{attr}` is the runtime's"),
                    ));
                } else if type_name(ty) != Some("String") {
                    diags.push(fail(file, at, "P0119", "request attributes are strings"));
                } else {
                    attrs.push(Value::String(attr.clone()));
                }
            }
            if !attrs.is_empty() {
                context.insert(name.clone(), Value::Array(attrs));
            }
        }
        let Some(types) = ns.get("entityTypes").and_then(J::as_object) else {
            continue;
        };
        let enums: Vec<(&String, Vec<String>)> = types
            .iter()
            .filter_map(|(n, e)| {
                let vals = e.get("enum")?.as_array()?;
                Some((
                    n,
                    vals.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect(),
                ))
            })
            .collect();
        let tenants: Vec<&String> = types
            .iter()
            .filter(|(_, e)| annotations(e).iter().any(|(k, _)| k == "tenant"))
            .map(|(n, _)| n)
            .collect();
        if tenants.len() > 1 {
            diags.push(fail(
                file,
                tenants[1].clone(),
                "P0104",
                "only one entity can be `@tenant`",
            ));
        }
        if let Some(t) = tenants.first() {
            out.insert("tenant".into(), Value::String((*t).clone()));
        }
        let tenant = tenants.first().map(|t| t.as_str()).unwrap_or("");
        let mut models = Table::new();
        let mut extends = Table::new();
        let mut uses = Vec::new();
        let mut roles = Vec::new();
        let mut includes = Table::new();
        let (mut creators, mut kept) = (Vec::new(), Vec::new());
        for (name, e) in types {
            if e.get("enum").is_some() || name == ROLE {
                continue;
            }
            let builtin = builtins.contains(&name.as_str());
            let mut body = Table::new();
            let mut skip = Table::new();
            for (k, v) in annotations(e) {
                match k.as_str() {
                    "tenant" | "doc" => {}
                    "table" if !builtin => {
                        body.insert("table".into(), Value::String(v));
                    }
                    k @ ("indexes" | "unique") if !builtin => {
                        let ix: Vec<Value> = v
                            .split(';')
                            .map(|i| {
                                Value::Array(split(i, ',').into_iter().map(Value::String).collect())
                            })
                            .filter(|a| a.as_array().is_some_and(|a| !a.is_empty()))
                            .collect();
                        let key = if k == "unique" { "uniques" } else { "indexes" };
                        body.insert(key.into(), Value::Array(ix));
                    }
                    k @ ("check" | "no_overlap") if !builtin => {
                        body.insert(k.into(), Value::String(v));
                    }
                    "search" if !builtin => {
                        let paths = split(&v, ',').into_iter().map(Value::String).collect();
                        body.insert("searches".into(), Value::Array(paths));
                    }
                    "materialize" if !builtin => {
                        body.insert("materialize".into(), Value::Boolean(true));
                    }
                    "principal" if !builtin => {
                        let kind = crate::schema::snake(name);
                        body.insert("principal".into(), Value::String(kind));
                    }
                    "login" if !builtin => {
                        let ways = split(&v, ',').into_iter().map(Value::String).collect();
                        body.insert("logins".into(), Value::Array(ways));
                    }
                    "global" if !builtin => {
                        body.insert("global".into(), Value::Boolean(true));
                    }
                    "external" if !builtin => {
                        body.insert("external".into(), Value::Boolean(true));
                    }
                    "soft_delete" if !builtin => {
                        body.insert("soft_delete".into(), Value::String(v));
                    }
                    k if k.starts_with("skip_") => {
                        skip.insert(k["skip_".len()..].to_string(), Value::String(v));
                    }
                    other => diags.push(
                        fail(
                            file,
                            name.clone(),
                            "P0109",
                            format!("unknown annotation `@{other}` on an entity"),
                        )
                        .help("entities take @tenant, @table, @indexes, @unique, @check, @no_overlap, @materialize, @principal, @login, @global, @external, @soft_delete, @skip_<property> and @doc"),
                    ),
                }
            }
            let parents: Vec<&str> = e["memberOfTypes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(J::as_str)
                .collect();
            if !builtin && !tenant.is_empty() && parents.contains(&tenant) {
                body.insert("scoped".into(), Value::Boolean(true));
            }
            // Other parents (groups the record is in) are held by fields.
            let groups: Vec<Value> = parents
                .iter()
                .filter(|p| **p != tenant && **p != ROLE)
                .map(|p| Value::String(p.to_string()))
                .collect();
            if !groups.is_empty() {
                body.insert("parents".into(), Value::Array(groups));
            }
            if let Some(actions) = custom.remove(name.as_str()) {
                body.insert("actions".into(), Value::Array(actions));
            }
            let mut fields = Table::new();
            let mut reverses = Table::new();
            let attrs = e["shape"]["attributes"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for (aname, a) in &attrs {
                let at = format!("{name}.{aname}");
                if name == tenant && type_name(a) == Some(ROLE) {
                    roles.push(Value::String(aname.clone()));
                    for (k, v) in annotations(a) {
                        match k.as_str() {
                            "includes" => {
                                includes.insert(
                                    aname.clone(),
                                    Value::Array(
                                        split(&v, ',').into_iter().map(Value::String).collect(),
                                    ),
                                );
                            }
                            "creator" => creators.push(Value::String(aname.clone())),
                            "keep_one" => kept.push(Value::String(aname.clone())),
                            "doc" => {}
                            other => diags.push(
                                fail(
                                    file,
                                    at.clone(),
                                    "P0109",
                                    format!("unknown annotation `@{other}` on a role"),
                                )
                                .help("roles take @includes(\"other, roles\"), @creator, @keep_one and @doc"),
                            ),
                        }
                    }
                    continue;
                }
                // `@skip_no_self_grant("why")` on an attribute skips that
                // property for this field only.
                for (k, v) in annotations(a) {
                    if let Some(p) = k.strip_prefix("skip_") {
                        skip.insert(format!("{p}.{aname}"), Value::String(v));
                    }
                }
                // `@reverse("note") tags: Set<NoteTag>`: the records whose
                // `note` is this one. No column; lists follow it.
                if let Some((_, by)) = annotations(a).into_iter().find(|(k, _)| k == "reverse") {
                    match (a["type"] == "Set", type_name(&a["element"])) {
                        (true, Some(el)) if !builtin => {
                            let mut r = Table::new();
                            r.insert("target".into(), Value::String(el.to_string()));
                            r.insert("field".into(), Value::String(by));
                            reverses.insert(aname.clone(), Value::Table(r));
                        }
                        _ => diags.push(fail(
                            file,
                            at,
                            "P0178",
                            "`@reverse` is on a set of the records that reference this one, in a model of the app's own",
                        )),
                    }
                    continue;
                }
                match field(a, &enums) {
                    Ok(f) => {
                        fields.insert(aname.clone(), f);
                    }
                    Err((msg, help)) => {
                        let mut d = fail(file, at, "P0121", msg);
                        if let Some(h) = help {
                            d = d.help(h);
                        }
                        diags.push(d);
                    }
                }
            }
            if !fields.is_empty() {
                body.insert("fields".into(), Value::Table(fields));
            }
            if !reverses.is_empty() {
                body.insert(
                    "reverses".into(),
                    Value::Table(std::mem::take(&mut reverses)),
                );
            }
            if !skip.is_empty() {
                let mut v = Table::new();
                v.insert("skip".into(), Value::Table(skip));
                body.insert("verify".into(), Value::Table(v));
            }
            if builtin {
                if body.is_empty() {
                    uses.push(Value::String(name.clone()));
                } else {
                    extends.insert(name.clone(), Value::Table(body));
                }
            } else {
                models.insert(name.clone(), Value::Table(body));
            }
        }
        // Actions on a built-in the file does not declare (`manage_credentials`
        // on Atom's `Human`) extend it; those on any other model are for the
        // file that declares it.
        let mut elsewhere = Table::new();
        for (name, actions) in std::mem::take(&mut custom) {
            if builtins.contains(&name.as_str()) {
                let mut body = Table::new();
                body.insert("actions".into(), Value::Array(actions));
                extends.insert(name, Value::Table(body));
            } else {
                elsewhere.insert(name, Value::Array(actions));
            }
        }
        if !elsewhere.is_empty() {
            out.insert("actions".into(), Value::Table(elsewhere));
        }
        if !roles.is_empty() {
            out.insert("roles".into(), Value::Array(roles));
        }
        if !includes.is_empty() {
            out.insert("role_includes".into(), Value::Table(includes));
        }
        for (key, roles) in [("creator", creators), ("keep_one", kept)] {
            if !roles.is_empty() {
                out.insert(key.into(), Value::Array(roles));
            }
        }
        if !uses.is_empty() {
            out.insert("use".into(), Value::Array(uses));
        }
        if !extends.is_empty() {
            out.insert("extend".into(), Value::Table(extends));
        }
        if !context.is_empty() {
            out.insert("context".into(), Value::Table(context));
        }
        if !models.is_empty() {
            out.insert("model".into(), Value::Table(models));
        }
    }
    if diags.is_empty() {
        Ok(out)
    } else {
        Err(diags)
    }
}

type FieldError = (String, Option<String>);

/// One attribute as a field of the resolver's model table.
fn field(a: &J, enums: &[(&String, Vec<String>)]) -> Result<Value, FieldError> {
    let optional = a.get("required").and_then(J::as_bool) == Some(false);
    let q = if optional { "?" } else { "" };
    let ann = annotations(a);
    let refine = ann
        .iter()
        .find(|(k, _)| k == "type")
        .map(|(_, v)| v.as_str());
    let mut t = Table::new();
    let base = if a["type"] == "Set" {
        let el = type_name(&a["element"]).unwrap_or_default();
        if enums.iter().any(|(n, _)| *n == el) || ["String", "Long", "Bool"].contains(&el) {
            return Err((
                "a set of values is not supported".into(),
                Some("use a set of entities, stored through a join model".into()),
            ));
        }
        t.insert("type".into(), Value::String(format!("{el}[]")));
        "Set"
    } else if a["type"] == "Record" {
        return Err((
            "records are not supported as attributes".into(),
            Some("model the record as its own entity".into()),
        ));
    } else {
        let name = type_name(a).ok_or_else(|| {
            (
                "records are not supported as attributes".to_string(),
                Some("model the record as its own entity".into()),
            )
        })?;
        match name {
            "String" => {
                let s = match refine {
                    None | Some("text") => "text",
                    Some(r @ ("uuid" | "json")) => r,
                    Some(other) => {
                        return Err((
                            format!("`@type(\"{other}\")` does not apply to String"),
                            Some("String takes text, uuid or json".into()),
                        ))
                    }
                };
                t.insert("type".into(), Value::String(format!("{s}{q}")));
            }
            "Long" => {
                let s = match refine {
                    None => "int",
                    Some(r @ ("int" | "bigint" | "money" | "timestamp" | "date" | "duration")) => r,
                    Some(other) => {
                        return Err((
                            format!("`@type(\"{other}\")` does not apply to Long"),
                            Some(
                                "Long takes int, bigint, money, timestamp, date or duration".into(),
                            ),
                        ))
                    }
                };
                t.insert("type".into(), Value::String(format!("{s}{q}")));
            }
            "Bool" => {
                t.insert("type".into(), Value::String(format!("bool{q}")));
            }
            "decimal" | "datetime" | "duration" | "ipaddr" => return Err((
                format!("the `{name}` extension type is not in the verified fragment yet"),
                Some(
                    "use Long with @type(\"money\"), @type(\"timestamp\") or @type(\"duration\")"
                        .into(),
                ),
            )),
            ROLE => {
                return Err((
                    "`Role` attributes belong to the @tenant entity".into(),
                    None,
                ))
            }
            other => match enums.iter().find(|(n, _)| *n == other) {
                Some((n, vals)) => {
                    t.insert(
                        "enum".into(),
                        Value::Array(vals.iter().cloned().map(Value::String).collect()),
                    );
                    t.insert("enum_type".into(), Value::String((*n).clone()));
                    if optional {
                        t.insert("optional".into(), Value::Boolean(true));
                    }
                }
                None => {
                    t.insert("type".into(), Value::String(format!("{other}{q}")));
                }
            },
        }
        name
    };
    if refine.is_some() && !["String", "Long"].contains(&base) {
        return Err(("`@type` refines String or Long attributes".into(), None));
    }
    for (k, v) in ann {
        match k.as_str() {
            "type" | "doc" => {}
            "length" => match split(&v, ',')
                .iter()
                .map(|x| x.parse::<i64>())
                .collect::<Result<Vec<_>, _>>()
            {
                Ok(n) if n.len() == 2 => {
                    t.insert(
                        "length".into(),
                        Value::Array(n.into_iter().map(Value::Integer).collect()),
                    );
                }
                _ => {
                    return Err((
                        "`@length` is \"min,max\"".into(),
                        Some("for example @length(\"1,120\")".into()),
                    ))
                }
            },
            "default" => {
                let d = match base {
                    "Long" => v
                        .parse::<i64>()
                        .map(Value::Integer)
                        .map_err(|_| ("`@default` of a Long is a number".to_string(), None))?,
                    "Bool" => v
                        .parse::<bool>()
                        .map(Value::Boolean)
                        .map_err(|_| ("`@default` of a Bool is true or false".to_string(), None))?,
                    _ => Value::String(v),
                };
                t.insert("default".into(), d);
            }
            "unique" => {
                t.insert("unique".into(), Value::Boolean(v != "false"));
            }
            "created" | "updated" | "revision" | "once" => {
                t.insert(k.clone(), Value::Boolean(true));
            }
            "column" | "through" | "pattern" | "search" | "on_delete" => {
                t.insert(k.clone(), Value::String(v));
            }
            // Read by the model: a built-in property skipped for this field.
            k if k.starts_with("skip_") => {}
            other => return Err((
                format!("unknown annotation `@{other}` on an attribute"),
                Some(
                    "attributes take @type, @length, @pattern, @search, @default, @unique, @column, @through, @on_delete, @created, @updated, @revision, @once, @skip_<property> and @doc"
                        .into(),
                ),
            )),
        }
    }
    Ok(Value::Table(t))
}

/// The policies in one `.cedar` file, each with the model it is about.
pub(crate) fn policies(file: &str, text: &str) -> Result<Vec<(String, RawRule)>, Vec<Diagnostic>> {
    let ps = cp::PolicySet::from_str(text).map_err(|e| {
        let at = error_line(text, &e).unwrap_or_default();
        vec![fail(file, at, "P0211", format!("Cedar: {e}"))]
    })?;
    let mut list: Vec<&cp::Policy> = ps.policies().collect();
    list.sort_by_key(|p| {
        p.id()
            .to_string()
            .trim_start_matches("policy")
            .parse::<usize>()
            .unwrap_or(usize::MAX)
    });
    let mut out = Vec::new();
    let mut diags = Vec::new();
    for (i, p) in list.into_iter().enumerate() {
        let label = match p.annotation("id") {
            Some(id) => format!("{file} @id(\"{id}\")"),
            None => format!("{file} policy {}", i + 1),
        };
        let j = match p.to_json() {
            Ok(j) => j,
            Err(e) => {
                diags.push(fail(file, label, "P0211", format!("Cedar: {e}")));
                continue;
            }
        };
        match (j["resource"]["op"].as_str(), j["resource"]["entity_type"].as_str()) {
            (Some("is"), Some(m)) if j["resource"].get("in").is_none() => out.push((
                m.to_string(),
                RawRule {
                    path: label,
                    source: p.to_string(),
                    grant: None,
                },
            )),
            _ => diags.push(
                fail(file, label, "P0214", "a policy names its model with `resource is <Model>`")
                    .help("for example: permit (principal, action == Action::\"read\", resource is Project) when { ... };"),
            ),
        }
    }
    // Templates are what grants mean: each grant fills ?principal and
    // ?resource with a caller and a record (or a parent of records).
    for (i, t) in ps.templates().enumerate() {
        let label = match t.annotation("id") {
            Some(id) => format!("{file} @id(\"{id}\")"),
            None => format!("{file} template {}", i + 1),
        };
        let bad = |msg: &str| {
            fail(file, label.clone(), "P0217", msg.to_string()).help(
                "for example: @grant(\"viewer\") permit (principal in ?principal, action == Action::\"read\", resource is Device in ?resource);",
            )
        };
        let Some(grant) = t.annotation("grant") else {
            diags.push(bad("a policy with ?principal or ?resource is a grant template: name it with @grant(\"name\")"));
            continue;
        };
        let j = match t.to_json() {
            Ok(j) => j,
            Err(e) => {
                diags.push(fail(file, label, "P0211", format!("Cedar: {e}")));
                continue;
            }
        };
        if j["effect"] != "permit" {
            diags.push(bad(
                "a grant template permits; a denial is an ordinary policy",
            ));
            continue;
        }
        let p = &j["principal"];
        // `in`, so a grant may name a caller or a group of callers.
        if p["op"] != "in" || p["slot"] != "?principal" {
            diags.push(bad("a grant template scopes `principal in ?principal`"));
            continue;
        }
        let r = &j["resource"];
        match (r["op"].as_str(), r["entity_type"].as_str()) {
            (Some("is"), Some(m)) if r["in"]["slot"] == "?resource" => out.push((
                m.to_string(),
                RawRule {
                    path: label,
                    source: t.to_string(),
                    grant: Some(grant.to_string()),
                },
            )),
            _ => diags.push(bad(
                "a grant template scopes `resource is <Model> in ?resource`",
            )),
        }
    }
    if diags.is_empty() {
        Ok(out)
    } else {
        Err(diags)
    }
}

/// Rewrite an internal table path (`model.Project.fields.name`) as the
/// Cedar name a user wrote (`Project.name`).
pub(crate) fn user_path(path: &str) -> String {
    let p = path
        .strip_prefix("model.")
        .or_else(|| path.strip_prefix("extend."))
        .unwrap_or(path);
    p.replace(".fields.", ".")
}

//! Concrete test cases (`access.tests.toml`): fixtures and expected
//! decisions.

use crate::cedar::{asked_by, CedarDecision, Engine};
use crate::diag::Diagnostic;
use crate::eval::{parse_principal, Decision, Ent, Evaluator, Grant, Record, Request, Val, World};
use crate::list::{list_as, ListQuery, ListSql, MAX_LIMIT};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Schema, Scope};
use crate::sql::Dialect;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use toml::Value;

#[derive(Clone, Debug, Serialize)]
pub struct Case {
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub id: i64,
    pub action: Action,
    pub field: Option<String>,
    /// An action of the app's own (`publish`), in place of `action`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    pub expect: bool,
    pub why: Option<String>,
    /// Platform roles the caller holds, outside any tenant (on Atom).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub platform_roles: Vec<String>,
    /// The request's attributes (`context = { subtopic = "telemetry" }`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub context: BTreeMap<String, String>,
}

/// A list to check (`[[list]]`): the records `caller` finds listing
/// `model`, searching for `search` when it is given.
#[derive(Clone, Debug, Serialize)]
pub struct ListCase {
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// As a list query takes them: `{ field = "status", op = "eq", value = "active" }`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<crate::list::Filter>,
    /// The ids found, in any order.
    pub expect: Vec<i64>,
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub platform_roles: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ListResult {
    pub case: ListCase,
    /// What the evaluator finds, in order of id.
    pub found: Vec<i64>,
    pub passed: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Suite {
    pub now: i64,
    pub world: World,
    pub cases: Vec<Case>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<ListCase>,
    /// The `[[call]]`s, for Atom to run ([`crate::calls`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<crate::calls::Call>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CaseResult {
    pub case: Case,
    /// The policy IR's decision, with a trace: what the proofs are about.
    pub decision: Decision,
    /// Cedar's decision: what the policies mean.
    pub cedar: CedarDecision,
    /// Both agree with `expect`.
    pub passed: bool,
}

/// Parse `access.tests.toml`.
/// A tests file with `seeds = true` takes the fixtures and grants of the
/// seed files (`seeds`, by name) before its own; an id two of them give one
/// model is a problem. Without it, the text as it is.
pub fn with_seeds(text: &str, seeds: &[(String, String)]) -> (String, Vec<Diagnostic>) {
    let Ok(mut t) = text.parse::<toml::Table>() else {
        return (text.to_string(), Vec::new());
    };
    if t.remove("seeds").and_then(|v| v.as_bool()) != Some(true) {
        return (text.to_string(), Vec::new());
    }
    let mut diags = Vec::new();
    let mut fixtures = toml::Table::new();
    let mut grants = Vec::new();
    // Where each model's ids come from.
    let mut seen: BTreeMap<(String, i64), String> = BTreeMap::new();
    let mine = ("access.tests.toml".to_string(), t.clone());
    let theirs = seeds
        .iter()
        .filter_map(|(name, text)| match text.parse::<toml::Table>() {
            Ok(s) => Some((name.clone(), s)),
            Err(e) => {
                diags.push(
                    Diagnostic::new("P0401", format!("invalid TOML: {}", e.message()))
                        .in_file(name),
                );
                None
            }
        });
    for (name, file) in theirs.collect::<Vec<_>>().into_iter().chain([mine]) {
        for (model, rows) in file
            .get("fixtures")
            .and_then(Value::as_table)
            .into_iter()
            .flatten()
        {
            for row in rows.as_array().into_iter().flatten() {
                if let Some(id) = row.get("id").and_then(Value::as_integer) {
                    if let Some(first) = seen.insert((model.clone(), id), name.clone()) {
                        diags.push(
                            Diagnostic::new(
                                "P0410",
                                format!("{model}#{id} is in {first} and in {name}"),
                            )
                            .in_file("access.tests.toml")
                            .at(format!("fixtures.{model}")),
                        );
                    }
                }
                let all = fixtures
                    .entry(model.clone())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(a) = all {
                    a.push(row.clone());
                }
            }
        }
        if let Some(Value::Array(gs)) = file.get("grant") {
            grants.extend(gs.iter().cloned());
        }
    }
    t.insert("fixtures".into(), Value::Table(fixtures));
    if !grants.is_empty() {
        t.insert("grant".into(), Value::Array(grants));
    }
    (t.to_string(), diags)
}

pub fn parse(schema: &Schema, file: &str, text: &str) -> Result<Suite, Vec<Diagnostic>> {
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        vec![Diagnostic::new("P0401", format!("invalid TOML: {}", e.message())).in_file(file)]
    })?;
    let mut diags = Vec::new();
    let mut suite = Suite {
        now: t.get("now").and_then(Value::as_integer).unwrap_or(0),
        ..Suite::default()
    };
    if let Some(fx) = t.get("fixtures").and_then(Value::as_table) {
        for (model, rows) in fx {
            let Some(m) = schema.models.get(model) else {
                diags.push(
                    Diagnostic::new("P0402", format!("unknown model `{model}`"))
                        .in_file(file)
                        .at(format!("fixtures.{model}")),
                );
                continue;
            };
            for (i, row) in rows.as_array().into_iter().flatten().enumerate() {
                let path = format!("fixtures.{model}[{i}]");
                let Some(row) = row.as_table() else { continue };
                let Some(id) = row.get("id").and_then(Value::as_integer) else {
                    diags.push(
                        Diagnostic::new("P0403", "every fixture needs an integer id")
                            .in_file(file)
                            .at(path),
                    );
                    continue;
                };
                let mut rec = Record::new();
                for (k, v) in row {
                    if k == "id" {
                        continue;
                    }
                    let Some(f) = m.fields.get(k) else {
                        diags.push(
                            Diagnostic::new("P0404", format!("`{model}` has no field `{k}`"))
                                .in_file(file)
                                .at(format!("{path}.{k}")),
                        );
                        continue;
                    };
                    match value(schema, &f.ty, v) {
                        Some(val) => {
                            rec.insert(k.clone(), val);
                        }
                        None => diags.push(
                            Diagnostic::new("P0405", format!("bad value for `{k}`"))
                                .in_file(file)
                                .at(format!("{path}.{k}")),
                        ),
                    }
                }
                // As the tables have it.
                for f in m.fields.values() {
                    if let (Some(default), false) = (&f.default, row.contains_key(&f.name)) {
                        rec.insert(f.name.clone(), default.into());
                    }
                }
                // Any other missing value is filled in for the tables, except
                // a reference: no placeholder points at a real record.
                for f in m
                    .fields
                    .values()
                    .filter(|f| !f.optional && !f.implicit && !rec.contains_key(&f.name))
                {
                    if matches!(f.ty, FieldType::Ref { .. } | FieldType::PrincipalRef) {
                        diags.push(
                            Diagnostic::new("P0407", format!("{model}#{id} leaves out `{}`, a required reference", f.name))
                                .in_file(file)
                                .at(path.clone())
                                .help(format!("give it the id of a record, or make `{}` optional with `?` in the schema", f.name)),
                        );
                    }
                }
                if schema.tenant.as_deref() == Some(model.as_str()) {
                    if let Some(Val::Str(z)) = rec.get(crate::schema::TIME_ZONE) {
                        if !crate::clock::known(z) {
                            diags.push(
                                Diagnostic::new("P0411", format!("{model}#{id}: no time zone is called {z:?}"))
                                    .in_file(file)
                                    .at(path.clone())
                                    .help("name one as the time zone database does, such as \"Europe/Belgrade\""),
                            );
                        }
                    }
                }
                suite.world.insert(model, id, rec);
            }
        }
    }
    // Grants: `[[grant]] grant = "viewer", principal = "human:7",
    // resource = "Rack:3"`, optionally `expires = <seconds>`; `role = <id>`
    // in place of `grant` gives every template of a GrantRole fixture.
    for (i, g) in t
        .get("grant")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let path = format!("grant[{i}]");
        let get = |k: &str| g.get(k).and_then(Value::as_str);
        let record = |r: &str| {
            let (model, id) = r.split_once(':')?;
            schema.models.contains_key(model).then_some(())?;
            Some(Ent {
                model: model.to_string(),
                id: id.parse().ok()?,
            })
        };
        let resource = get("resource").and_then(record);
        // A caller ("user:7"), or a group callers are in ("Team:5").
        let groups = schema
            .models
            .get(crate::schema::GRANT)
            .and_then(|m| m.fields.get("group_type"))
            .map(|f| &f.ty);
        let principal = get("principal").and_then(|p| {
            parse_principal(schema, p).or_else(|| {
                let e = record(p)?;
                matches!(groups, Some(FieldType::Enum { values, .. }) if values.contains(&e.model))
                    .then_some(e)
            })
        });
        let role = g.get("role").and_then(Value::as_integer);
        match (get("grant").map(str::to_string), principal, resource) {
            (grant, Some(principal), Some(resource)) if grant.is_some() != role.is_some() => suite.world.grants.push(Grant {
                grant,
                role,
                principal,
                resource,
                expires: g.get("expires").and_then(Value::as_integer),
            }),
            _ => diags.push(
                Diagnostic::new("P0408", "a grant needs grant (or role), principal (\"human:7\") and resource (\"Rack:3\")")
                    .in_file(file)
                    .at(path),
            ),
        }
    }
    for (i, c) in t
        .get("case")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let path = format!("case[{i}]");
        let get = |k: &str| c.get(k);
        let named = get("action").and_then(Value::as_str);
        // One of the model's own actions, or a record action.
        let custom = named.filter(|a| {
            get("model")
                .and_then(Value::as_str)
                .and_then(|m| schema.models.get(m))
                .is_some_and(|m| m.actions.iter().any(|x| x == *a))
        });
        let action = if custom.is_some() {
            Some(Action::Read)
        } else {
            named.and_then(Action::parse)
        };
        let (Some(caller), Some(model), Some(id), Some(action), Some(expect)) = (
            get("caller").and_then(Value::as_str),
            get("model").and_then(Value::as_str),
            get("id").and_then(Value::as_integer),
            action,
            get("expect").and_then(Value::as_bool),
        ) else {
            let mut d =
                Diagnostic::new("P0406", "a case needs caller, model, id, action and expect")
                    .in_file(file)
                    .at(path);
            if let (Some(named), None) = (named, action) {
                d.message = format!("`{named}` is no action of the model of this case");
                d = match named.split_once('.') {
                    Some((of, field)) => {
                        d.help(format!("for one field: action = {of:?}, field = {field:?}"))
                    }
                    None => {
                        d.help("read, create, update, delete, or an action of the app's own on it")
                    }
                };
            }
            diags.push(d);
            continue;
        };
        if !schema.models.contains_key(model) {
            diags.push(
                Diagnostic::new("P0402", format!("unknown model `{model}`"))
                    .in_file(file)
                    .at(path),
            );
            continue;
        }
        if let Some(f) = get("field").and_then(Value::as_str) {
            if !schema.models[model].fields.contains_key(f) {
                diags.push(
                    Diagnostic::new("P0404", format!("`{model}` has no field `{f}`"))
                        .in_file(file)
                        .at(path),
                );
                continue;
            }
        }
        suite.cases.push(Case {
            caller: caller.to_string(),
            tenant: get("tenant").and_then(Value::as_integer),
            model: model.to_string(),
            id,
            action,
            field: get("field").and_then(Value::as_str).map(str::to_string),
            custom: custom.map(str::to_string),
            expect,
            why: get("why").and_then(Value::as_str).map(str::to_string),
            platform_roles: get("platform_roles")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            context: get("context")
                .and_then(Value::as_table)
                .map(|t| {
                    t.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    for (i, c) in t
        .get("list")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let path = format!("list[{i}]");
        let get = |k: &str| c.get(k);
        let strings = |k: &str| -> Vec<String> {
            get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let expect: Option<Vec<i64>> = get("expect")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().map(Value::as_integer).collect());
        let (Some(caller), Some(model), Some(expect)) = (
            get("caller").and_then(Value::as_str),
            get("model").and_then(Value::as_str),
            expect,
        ) else {
            diags.push(
                Diagnostic::new(
                    "P0409",
                    "a list needs caller, model and expect, the ids it finds",
                )
                .in_file(file)
                .at(path),
            );
            continue;
        };
        let search = get("search").and_then(Value::as_str).map(str::to_string);
        let filters: Result<Vec<crate::list::Filter>, String> = match get("filters") {
            None => Ok(Vec::new()),
            Some(v) => v
                .clone()
                .try_into()
                .map_err(|e: toml::de::Error| e.message().to_string()),
        };
        let filters = match filters {
            Ok(f) => f,
            Err(e) => {
                diags.push(
                    Diagnostic::new("P0409", format!("filters: {e}"))
                        .in_file(file)
                        .at(path)
                        .help(r#"for example filters = [{ field = "status", op = "eq", value = "active" }]"#),
                );
                continue;
            }
        };
        // A filter the list query refuses is refused here.
        let query = crate::list::ListQuery {
            model: model.to_string(),
            filters: filters.clone(),
            ..Default::default()
        };
        let refused = schema
            .models
            .contains_key(model)
            .then(|| crate::list::list(schema, &query, None, crate::sql::Dialect::Sqlite).err());
        if let Some(Some(e)) = refused {
            diags.push(Diagnostic::new("P0409", e).in_file(file).at(path));
            continue;
        }
        match schema.models.get(model) {
            None => diags.push(
                Diagnostic::new("P0402", format!("unknown model `{model}`"))
                    .in_file(file)
                    .at(path),
            ),
            Some(m) if search.is_some() && m.searched().next().is_none() => diags.push(
                Diagnostic::new("P0409", format!("{model} has nothing to search"))
                    .in_file(file)
                    .at(path)
                    .help("mark the text to search with @search"),
            ),
            Some(_) => suite.lists.push(ListCase {
                caller: caller.to_string(),
                tenant: get("tenant").and_then(Value::as_integer),
                model: model.to_string(),
                search,
                filters,
                expect,
                why: get("why").and_then(Value::as_str).map(str::to_string),
                platform_roles: strings("platform_roles"),
            }),
        }
    }
    diags.extend(strangers(schema, &suite.world).map(|d| d.in_file(file)));
    if diags.is_empty() {
        suite.world.link_sets(schema);
        Ok(suite)
    } else {
        Err(diags)
    }
}

/// Members of a tenant whose own record says another. Atom lets a caller who
/// has a tenant work in that one alone, whatever else they are a member of.
fn strangers<'a>(
    schema: &'a Schema,
    world: &'a World,
) -> impl Iterator<Item = Diagnostic> + use<'a> {
    let tenant = |of: &Ent| match world
        .get(of)?
        .get(schema.tenant_field(schema.model(&of.model)?)?)
    {
        Some(Val::Int(tenant)) => Some(*tenant),
        _ => None,
    };
    let all = world.records.get(MEMBERSHIP).into_iter().flatten();
    let all = all.filter(|_| schema.runtime == crate::Runtime::Atom);
    all.filter_map(move |(id, rec)| {
        let member = rec.values().find_map(|v| match v {
            Val::Ent(e) => Some(e),
            _ => None,
        })?;
        let model = MEMBERSHIP.to_string();
        let (home, here) = (tenant(member)?, tenant(&Ent { model, id: *id })?);
        let says = format!(
            "{MEMBERSHIP}#{id}: {}#{} has the tenant {home}, so Atom refuses them in {here}",
            member.model, member.id
        );
        (home != here).then(|| {
            Diagnostic::new("P0412", says)
                .at(format!("fixtures.{MEMBERSHIP}"))
                .help("leave out `tenant` on a caller who is in several")
        })
    })
}

const MEMBERSHIP: &str = "Membership";

/// `v` as a value of a field of type `ty`, if it is one.
pub fn value(schema: &Schema, ty: &FieldType, v: &Value) -> Option<Val> {
    Some(match (ty, v) {
        (FieldType::Ref { .. }, Value::Integer(i)) => Val::Int(*i),
        (FieldType::PrincipalRef, Value::String(s)) => Val::Ent(parse_principal(schema, s)?),
        (FieldType::Many { target, .. }, Value::Array(items)) => Val::List(
            items
                .iter()
                .map(|x| {
                    x.as_integer().map(|id| Ent {
                        model: target.clone(),
                        id,
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        (FieldType::Roles, Value::Array(items)) => Val::Roles(
            items
                .iter()
                .map(|x| x.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()?,
        ),
        (_, Value::String(s)) => Val::Str(s.clone()),
        (_, Value::Integer(i)) => Val::Int(*i),
        (_, Value::Boolean(b)) => Val::Bool(*b),
        _ => return None,
    })
}

/// Build the request for `caller` in `tenant` from the Membership fixtures.
pub fn request(
    schema: &Schema,
    world: &World,
    caller: &str,
    tenant: Option<i64>,
    now: i64,
) -> Option<Request> {
    let caller = parse_principal(schema, caller)?;
    let mut roles = BTreeSet::new();
    let mut member = false;
    if let (Some(t), Some(mm)) = (tenant, schema.models.values().find(|m| m.membership)) {
        let tf = match &mm.scope {
            Scope::Tenant { field } => field.clone(),
            _ => String::new(),
        };
        for rec in world
            .records
            .get(&mm.name)
            .into_iter()
            .flat_map(|r| r.values())
        {
            let in_tenant = matches!(rec.get(&tf), Some(Val::Int(x)) if *x == t);
            let is_caller = matches!(rec.get("principal"), Some(Val::Ent(e)) if *e == caller);
            let active = !matches!(rec.get("status"), Some(Val::Str(s)) if s != "active");
            if in_tenant && is_caller && active {
                member = true;
                if let Some(Val::Roles(rs)) = rec.get("roles") {
                    roles.extend(rs.iter().cloned());
                }
            }
        }
    }
    Some(Request {
        caller,
        tenant,
        roles,
        member,
        now,
        clock: clock(schema, world, tenant, now),
        platform_roles: BTreeSet::new(),
        context: BTreeMap::new(),
    })
}

/// The calendar at `now` in `tenant`'s time zone, as its fixture gives it.
pub fn clock(schema: &Schema, world: &World, tenant: Option<i64>, now: i64) -> crate::clock::Clock {
    let zone = tenant.and_then(|t| {
        let rec = world.records.get(schema.tenant.as_ref()?)?.get(&t)?;
        match rec.get(crate::schema::TIME_ZONE) {
            Some(Val::Str(z)) => Some(z.as_str()),
            _ => None,
        }
    });
    crate::clock::Clock::at(now, zone)
}

/// What a case asks about.
pub fn target(c: &Case) -> Target {
    if let Some(n) = &c.custom {
        return Target::Custom(n.clone());
    }
    match (&c.field, c.action) {
        (Some(f), Action::Read) => Target::Field(f.clone(), FieldAction::Read),
        (Some(f), _) => Target::Field(f.clone(), FieldAction::Update),
        (None, a) => Target::Action(a),
    }
}

/// The request of `caller` in `tenant`; one that is no fixture is nobody.
fn asked(schema: &Schema, suite: &Suite, caller: &str, tenant: Option<i64>) -> Request {
    request(schema, &suite.world, caller, tenant, suite.now).unwrap_or(Request {
        caller: Ent {
            model: "User".into(),
            id: -1,
        },
        tenant,
        roles: BTreeSet::new(),
        member: false,
        now: suite.now,
        clock: clock(schema, &suite.world, tenant, suite.now),
        platform_roles: BTreeSet::new(),
        context: BTreeMap::new(),
    })
}

/// The request a list case makes.
pub fn list_request(schema: &Schema, suite: &Suite, c: &ListCase) -> Request {
    Request {
        platform_roles: c.platform_roles.iter().cloned().collect(),
        ..asked(schema, suite, &c.caller, c.tenant)
    }
}

/// The request a list case makes, and the query that answers it.
pub fn list_query(
    schema: &Schema,
    suite: &Suite,
    c: &ListCase,
    dialect: Dialect,
) -> Result<(Request, ListSql), String> {
    let req = list_request(schema, suite, c);
    let roles = schema.role_closure(&req.roles.iter().cloned().collect::<Vec<_>>());
    let q = ListQuery {
        model: c.model.clone(),
        search: c.search.clone(),
        filters: c.filters.clone(),
        limit: Some(MAX_LIMIT),
        ..Default::default()
    };
    let l = list_as(schema, &q, Some(&roles), Some(req.member), dialect)?;
    Ok((req, l))
}

/// Whether record `id` (`rec`) of `model` passes `f`, as the list query has
/// it: only where the caller may read the field, and never on a NULL but
/// for `is_null`. A path follows references and sets (some member), each
/// to a record the caller may read, by a field they may read.
fn passes(
    schema: &Schema,
    world: &World,
    ev: &Evaluator,
    model: &str,
    id: i64,
    rec: &Record,
    f: &crate::list::Filter,
) -> bool {
    let segs: Vec<&str> = f.field.split('.').collect();
    reach(schema, world, ev, model, id, rec, &segs, &End::Filter(f))
}

/// What a path ends in: a filter, or a word of a search, found in the text
/// whatever its case, unless `@search("unless …")` holds.
enum End<'a> {
    Filter(&'a crate::list::Filter),
    Word(&'a str),
}

#[allow(clippy::too_many_arguments)]
fn reach(
    schema: &Schema,
    world: &World,
    ev: &Evaluator,
    model: &str,
    id: i64,
    rec: &Record,
    segs: &[&str],
    f: &End,
) -> bool {
    let (seg, rest) = segs.split_first().expect("a path has a field");
    if *seg == "id" && rest.is_empty() {
        return matches!(f, End::Filter(f) if holds(&Val::Int(id), f));
    }
    // A reverse: the records the caller may read whose reference, which
    // they may read, is this one.
    if let Some(r) = schema.models[model].reverses.get(*seg) {
        let to: Vec<(String, i64)> = world
            .records
            .get(&r.target)
            .into_iter()
            .flatten()
            .filter(|(cid, c)| {
                c.get(&r.field) == Some(&Val::Int(id))
                    && ev.decide(&r.target, Action::Read, **cid).allowed
                    && ev
                        .decide_field(&r.target, &r.field, FieldAction::Read, **cid)
                        .allowed
            })
            .map(|(cid, _)| (r.target.clone(), *cid))
            .collect();
        return members(schema, world, ev, &to, rest, f);
    }
    if !ev.decide_field(model, seg, FieldAction::Read, id).allowed {
        return false;
    }
    let ty = schema.models[model].fields.get(*seg).map(|f| &f.ty);
    // A fixture holds a reference as the id, a set as its members.
    let to: Vec<(String, i64)> = match (ty, rec.get(*seg)) {
        (Some(FieldType::Ref { target }), Some(Val::Int(to))) => vec![(target.clone(), *to)],
        (Some(FieldType::Many { .. }), Some(Val::List(es))) => {
            es.iter().map(|e| (e.model.clone(), e.id)).collect()
        }
        _ => Vec::new(),
    };
    match ty {
        Some(FieldType::Many { .. }) => members(schema, world, ev, &to, rest, f),
        _ if rest.is_empty() => match f {
            End::Filter(h) if h.op == crate::list::Op::Has => {
                members(schema, world, ev, &to, rest, f)
            }
            End::Filter(f) => holds(rec.get(*seg).unwrap_or(&Val::Null), f),
            End::Word(w) => {
                let field = &schema.models[model].fields[*seg];
                let unless = field.search.as_ref().and_then(|s| s.unless.as_ref());
                !unless.is_some_and(|u| rec.get(u) == Some(&Val::Bool(true)))
                    && matches!(rec.get(*seg), Some(Val::Str(t)) if t.to_lowercase().contains(w))
            }
        },
        _ => members(schema, world, ev, &to, rest, f),
    }
}

/// Whether the records `to`, of a set or a reverse, pass `f` at the end of
/// the path (`rest` empty: by their ids, `is_null` when there are none), or
/// some of them, readable, pass `rest`.
fn members(
    schema: &Schema,
    world: &World,
    ev: &Evaluator,
    to: &[(String, i64)],
    rest: &[&str],
    f: &End,
) -> bool {
    use crate::list::Op;
    if rest.is_empty() {
        let End::Filter(f) = f else { return false };
        return match f.op {
            Op::Has => to.iter().any(|(m, i)| {
                let rec = world.records.get(m).and_then(|r| r.get(i));
                rec.is_some_and(|rec| {
                    ev.decide(m, Action::Read, *i).allowed
                        && (f.filters.iter()).all(|f| passes(schema, world, ev, m, *i, rec, f))
                })
            }),
            Op::IsNull => to.is_empty(),
            Op::NotNull => !to.is_empty(),
            _ => to.iter().any(|(_, i)| holds(&Val::Int(*i), f)),
        };
    }
    to.iter().any(|(m, i)| {
        world
            .records
            .get(m)
            .and_then(|r| r.get(i))
            .is_some_and(|next| {
                ev.decide(m, Action::Read, *i).allowed
                    && reach(schema, world, ev, m, *i, next, rest, f)
            })
    })
}

/// Whether value `v` passes filter `f`, as SQL compares: a NULL never does
/// but for `is_null`.
fn holds(v: &Val, f: &crate::list::Filter) -> bool {
    use crate::list::{Op, Value as Lv};
    use std::cmp::Ordering;
    let cmp = |w: &Lv| -> Option<Ordering> {
        match (v, w) {
            (Val::Int(a), Lv::Int(b)) => Some(a.cmp(b)),
            (Val::Ent(e), Lv::Int(b)) => Some(e.id.cmp(b)),
            (Val::Str(a), Lv::Text(b)) => Some(a.as_str().cmp(b.as_str())),
            (Val::Bool(a), Lv::Bool(b)) => Some(a.cmp(b)),
            _ => None,
        }
    };
    let one = |want: fn(Ordering) -> bool| f.value.as_ref().and_then(cmp).is_some_and(want);
    match f.op {
        Op::IsNull => *v == Val::Null,
        Op::NotNull => *v != Val::Null,
        // Asked of the records at the end of a path, never of a value.
        Op::Has => false,
        Op::In => f.values.iter().any(|w| cmp(w) == Some(Ordering::Equal)),
        Op::Eq => one(|o| o.is_eq()),
        Op::Ne => one(|o| o.is_ne()),
        Op::Lt => one(|o| o.is_lt()),
        Op::Le => one(|o| o.is_le()),
        Op::Gt => one(|o| o.is_gt()),
        Op::Ge => one(|o| o.is_ge()),
    }
}

/// The records of `model` that `ev`'s caller may read and that pass every
/// filter, and with `search`, that have every word of it in a searched field
/// the caller may read, in capitals or not: what a list finds.
pub fn found(
    schema: &Schema,
    world: &World,
    ev: &Evaluator,
    model: &str,
    filters: &[crate::list::Filter],
    search: Option<&str>,
) -> Vec<i64> {
    let m = &schema.models[model];
    let words: Vec<String> = search
        .map(|s| s.split_whitespace().map(str::to_lowercase).collect())
        .unwrap_or_default();
    let has =
        |id: i64, rec: &Record, word: &str| {
            m.searched().any(|f| {
            let unless = f.search.as_ref().and_then(|s| s.unless.as_ref());
            !unless.is_some_and(|u| rec.get(u) == Some(&Val::Bool(true)))
                && matches!(rec.get(&f.name), Some(Val::Str(t)) if t.to_lowercase().contains(word))
                && ev.decide_field(model, &f.name, FieldAction::Read, id).allowed
        }) || m.searches.iter().any(|p| {
            let segs: Vec<&str> = p.split('.').collect();
            reach(schema, world, ev, model, id, rec, &segs, &End::Word(word))
        })
        };
    world
        .records
        .get(model)
        .into_iter()
        .flatten()
        .filter(|(id, rec)| {
            ev.decide(model, Action::Read, **id).allowed
                && filters
                    .iter()
                    .all(|f| passes(schema, world, ev, model, **id, rec, f))
                && words.iter().all(|w| has(**id, rec, w))
        })
        .map(|(id, _)| *id)
        .collect()
}

/// Check every list case with the evaluator.
pub fn run_lists(schema: &Schema, suite: &Suite) -> Vec<ListResult> {
    suite
        .lists
        .iter()
        .map(|c| {
            let req = list_request(schema, suite, c);
            let ev = Evaluator::new(schema, &suite.world, &req);
            let found = found(
                schema,
                &suite.world,
                &ev,
                &c.model,
                &c.filters,
                c.search.as_deref(),
            );
            let mut expect = c.expect.clone();
            expect.sort();
            ListResult {
                passed: found == expect,
                case: c.clone(),
                found,
            }
        })
        .collect()
}

/// The request a case makes.
pub(crate) fn case_request(schema: &Schema, suite: &Suite, c: &Case) -> Request {
    Request {
        platform_roles: c.platform_roles.iter().cloned().collect(),
        context: c.context.clone(),
        ..asked(schema, suite, &c.caller, c.tenant)
    }
}

/// What the evaluator says of a case.
pub fn decide(schema: &Schema, suite: &Suite, c: &Case) -> Decision {
    let req = case_request(schema, suite, c);
    Evaluator::new(schema, &suite.world, &req).decide_target(&c.model, &target(c), c.id)
}

/// Run every case through the evaluator and through Cedar.
pub fn run(schema: &Schema, suite: &Suite) -> Vec<CaseResult> {
    let engine = Engine::new(schema);
    let mut cedar = engine.as_ref().map(|e| e.on(schema, &suite.world));
    // One caller after another, as Cedar keeps the records for one.
    let mut cases: Vec<(usize, &Case, Request)> = (suite.cases.iter().enumerate())
        .map(|(i, c)| (i, c, case_request(schema, suite, c)))
        .collect();
    cases.sort_by_cached_key(|(_, _, req)| asked_by(req));
    let mut out: Vec<(usize, CaseResult)> = cases
        .into_iter()
        .map(|(i, c, req)| {
            let decision = Evaluator::new(schema, &suite.world, &req).decide_target(
                &c.model,
                &target(c),
                c.id,
            );
            let ent = Ent {
                model: c.model.clone(),
                id: c.id,
            };
            let cedar = match &mut cedar {
                Ok(on) => on.decide(&req, &ent, &target(c)),
                Err(err) => CedarDecision {
                    allowed: false,
                    reasons: vec![],
                    errors: vec![err.clone()],
                    reached_cedar: false,
                    ring: false,
                },
            };
            let result = CaseResult {
                passed: decision.allowed == c.expect && cedar.allowed == c.expect,
                case: c.clone(),
                decision,
                cedar,
            };
            (i, result)
        })
        .collect();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{compile, Source};

    /// A record that leaves out a field with a default has it, for the rules
    /// as for the tables.
    #[test]
    fn a_fixture_has_the_defaults() {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let model = "@tenant entity Shop { admin: Role };\n\
            entity Status enum [\"open\", \"done\"];\n\
            entity Task in [Shop] { shop: Shop, @default(\"open\") status: Status, title?: String };";
        let rules = "permit (principal, action == Action::\"read\", resource is Task)\n\
            when { resource.status == Status::\"open\" && principal in resource.shop.admin };";
        let sources = [source("a.cedarschema", model), source("a.cedar", rules)];
        let compiled = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        let schema = compiled.schema.expect("compiles");
        let cases = r#"
            [fixtures]
            Shop = [{ id = 1 }]
            Human = [{ id = 7 }]
            Membership = [{ id = 1, shop = 1, principal = "human:7", roles = ["admin"] }]
            Task = [{ id = 1, shop = 1 }, { id = 2, shop = 1, status = "done" }]
            [[list]]
            caller = "human:7"
            tenant = 1
            model = "Task"
            expect = [1]
        "#;
        let suite = parse(&schema, "t", cases).unwrap();
        assert!(!suite.world.records["Task"][&1].contains_key("title"));
        let found = run_lists(&schema, &suite).remove(0);
        assert!(found.passed, "{found:?}");

        // A caller with a tenant of their own is a member of no other.
        let at =
            |tenant: i64| cases.replace("{ id = 7 }", &format!("{{ id = 7, tenant = {tenant} }}"));
        assert!(parse(&schema, "t", &at(1)).is_ok());
        let two = at(2).replace("[{ id = 1 }]", "[{ id = 1 }, { id = 2 }]");
        assert_eq!(parse(&schema, "t", &two).unwrap_err()[0].code, "P0412");
    }

    /// A rule for one operation holds inside it alone, on a built-in action,
    /// and the name is the runtime's: an action cannot declare it.
    #[test]
    fn a_rule_can_ask_which_operation_runs() {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let model = r#"
            @tenant entity Shop { name: String, @creator admin: Role, customer: Role };
            entity Item in [Shop] { shop: Shop, stock: Long };
        "#;
        let policies = r#"
            permit (principal, action == Action::"update", resource is Item)
            when { context.operation == "Item.reserve" && principal in resource.shop.customer };
        "#;
        let compile = |model: &str| {
            let sources = [source("a.cedarschema", model), source("a.cedar", policies)];
            crate::schema::compile_for(&sources, crate::Runtime::Atom)
        };
        let compiled = compile(model);
        let schema = compiled
            .schema
            .unwrap_or_else(|| panic!("{:?}", compiled.diagnostics));
        let case = |context: &str, expect: &str| {
            format!(
                "[[case]]\ncaller = \"human:7\"\ntenant = 1\nmodel = \"Item\"\nid = 3\naction = \"update\"\nexpect = {expect}\n{context}\n"
            )
        };
        let tests = format!(
            r#"
            now = 100
            [fixtures]
            Shop = [{{ id = 1, name = "Acme" }}]
            Human = [{{ id = 7 }}]
            Membership = [{{ id = 1, shop = 1, principal = "human:7", roles = ["customer"] }}]
            Item = [{{ id = 3, shop = 1, stock = 1 }}]
            {}{}{}"#,
            case("", "false"),
            case("context = { operation = \"Item.reserve\" }", "true"),
            case("context = { operation = \"Item.other\" }", "false"),
        );
        let suite = parse(&schema, "t", &tests).expect("cases");
        for r in run(&schema, &suite) {
            assert!(r.passed, "{:?}: {:?}", r.case.context, r.cedar);
        }
        let declared = format!(
            "{model} action \"publish\" appliesTo {{ principal: [Human], resource: [Item], context: {{ operation: String }} }};"
        );
        let codes = compile(&declared).diagnostics;
        assert!(codes.iter().any(|d| d.code == "P0119"), "{codes:?}");
    }

    /// Grants are rows; the template that gives them meaning is code. Cedar
    /// (with each grant linked into its template) and the evaluator agree.
    #[test]
    fn grants_give_what_their_template_says_where_they_point() {
        let schema = r#"
            @tenant entity Shop { name: String, member: Role };
            entity User;
            entity Rack in [Shop] { shop: Shop, name: String };
            entity Machine in [Shop, Rack] { shop: Shop, rack: Rack, name: String };
        "#;
        let policies = r#"
            @grant("viewer")
            permit (principal in ?principal, action == Action::"read", resource is Machine in ?resource);
        "#;
        let tests = r#"
            now = 100
            [fixtures]
            Shop = [{ id = 1, name = "Acme" }, { id = 2, name = "Other" }]
            User = [{ id = 7 }, { id = 8 }]
            Membership = [
              { id = 1, shop = 1, principal = "user:7", roles = ["member"] },
              { id = 2, shop = 1, principal = "user:8", roles = ["member"] },
            ]
            Rack = [{ id = 3, shop = 1, name = "A" }, { id = 4, shop = 1, name = "B" }]
            Machine = [
              { id = 30, shop = 1, rack = 3, name = "a1" },
              { id = 40, shop = 1, rack = 4, name = "b1" },
              { id = 41, shop = 1, rack = 4, name = "b2" },
            ]
            [[grant]]
            grant = "viewer"
            principal = "user:7"
            resource = "Rack:3"
            [[grant]]
            grant = "viewer"
            principal = "user:7"
            resource = "Machine:40"
            [[grant]]
            grant = "viewer"
            principal = "user:8"
            resource = "Shop:1"
            expires = 50

            [[case]]
            caller = "user:7"
            tenant = 1
            model = "Machine"
            id = 30
            action = "read"
            expect = true
            why = "a grant on its rack"
            [[case]]
            caller = "user:7"
            tenant = 1
            model = "Machine"
            id = 40
            action = "read"
            expect = true
            why = "a grant on the machine itself"
            [[case]]
            caller = "user:7"
            tenant = 1
            model = "Machine"
            id = 41
            action = "read"
            expect = false
            why = "nothing grants it"
            [[case]]
            caller = "user:7"
            tenant = 1
            model = "Machine"
            id = 30
            action = "update"
            expect = false
            why = "the template gives read only"
            [[case]]
            caller = "user:8"
            tenant = 1
            model = "Machine"
            id = 30
            action = "read"
            expect = false
            why = "the grant on the whole shop has expired"
        "#;
        let c = compile(&[
            Source {
                name: "schema/app.cedarschema".into(),
                text: schema.into(),
            },
            Source {
                name: "schema/access.cedar".into(),
                text: policies.into(),
            },
        ]);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let suite = parse(&s, "access.tests.toml", tests).unwrap_or_else(|d| panic!("{d:?}"));
        // The callers take turns, and each case keeps its place.
        let mut suite = suite;
        suite.cases.swap(1, 4);
        let ran = run(&s, &suite);
        let ids = |c: &Case| (c.caller.clone(), c.id, c.action);
        let (asked, answered): (Vec<_>, Vec<_>) = (
            suite.cases.iter().map(ids).collect(),
            ran.iter().map(|r| ids(&r.case)).collect(),
        );
        assert_eq!(asked, answered);
        for r in ran {
            assert!(
                r.passed,
                "{} {} #{}: expected {}, evaluator {}, Cedar {} {:?}",
                r.case.caller,
                r.case.action.as_str(),
                r.case.id,
                r.case.expect,
                r.decision.allowed,
                r.cedar.allowed,
                r.cedar.errors
            );
        }
    }

    #[test]
    fn a_template_must_say_what_it_grants() {
        let c = compile(&[
            Source { name: "app.cedarschema".into(), text: "@tenant entity Shop { name: String, member: Role };\nentity Rack in [Shop] { shop: Shop };".into() },
            Source {
                name: "access.cedar".into(),
                text: "permit (principal in ?principal, action == Action::\"read\", resource is Rack in ?resource);".into(),
            },
        ]);
        assert!(
            c.diagnostics.iter().any(|d| d.code == "P0217"),
            "{:?}",
            c.diagnostics
        );
    }

    /// A case about a field the model does not have is an error: decided by
    /// the record's rule alone, a misspelt field would pass.
    #[test]
    fn a_case_names_a_field_the_model_has() {
        let c = compile(&[Source {
            name: "app.cedarschema".into(),
            text: "@tenant entity Shop { name: String, member: Role };\nentity Rack in [Shop] { shop: Shop, name: String };".into(),
        }]);
        let schema = c.schema.expect("compiles");
        let case = |field: &str| {
            format!(
                "[[case]]\ncaller = \"user:1\"\nmodel = \"Rack\"\nid = 1\naction = \"read\"\nfield = \"{field}\"\nexpect = false\n"
            )
        };
        let diags = parse(&schema, "access.tests.toml", &case("nmae")).unwrap_err();
        assert!(diags.iter().any(|d| d.code == "P0404"), "{diags:?}");
        assert!(parse(&schema, "access.tests.toml", &case("name")).is_ok());
    }

    /// A list finds the records the caller may read, and a search those with
    /// every word in a searched field the caller may read and that is not
    /// left out by its `unless`, in capitals or not.
    #[test]
    fn a_list_finds_what_the_caller_may_read_and_search_for() {
        let schema = r#"
            @tenant entity Shop { name: String, member: Role };
            entity User;
            entity Tag in [Shop] { shop: Shop, name: String };
            entity Folder in [Shop] { shop: Shop, owner: User, name: String };
            entity Label in [Shop] { shop: Shop, owner: User, name: String };
            entity NoteTag in [Shop] { shop: Shop, note: Note, name: String };
            @search("tags.name")
            entity Note in [Shop] {
              shop: Shop,
              owner: User,
              folder?: Folder,
              labels: Set<Label>,
              @reverse("note") tags: Set<NoteTag>,
              @search title: String,
              @search("unless sealed") body: String,
              sealed: Bool,
            };
        "#;
        let policies = r#"
            permit (principal, action == Action::"read", resource is Note)
            when { principal in resource.shop.member };
            permit (principal, action == Action::"read.body", resource is Note)
            when { resource.owner == principal };
            permit (principal, action == Action::"read", resource is Folder)
            when { resource.owner == principal };
            permit (principal, action == Action::"read.folder", resource is Note)
            when { resource.owner == principal };
            permit (principal, action == Action::"read", resource is Label)
            when { resource.owner == principal };
            permit (principal, action == Action::"read", resource is NoteTag)
            when { resource.note.owner == principal };
        "#;
        let fixtures = r#"
            [fixtures]
            Shop = [{ id = 1, name = "Acme" }, { id = 2, name = "Other" }]
            User = [{ id = 7 }, { id = 8 }, { id = 9 }]
            Membership = [
              { id = 1, shop = 1, principal = "user:7", roles = ["member"] },
              { id = 2, shop = 1, principal = "user:8", roles = ["member"] },
              { id = 3, shop = 2, principal = "user:9", roles = ["member"] },
            ]
            Folder = [{ id = 10, shop = 1, owner = 7, name = "Work" }, { id = 11, shop = 1, owner = 8, name = "Work" }]
            Note = [
              { id = 1, shop = 1, owner = 7, folder = 10, labels = [20, 21], title = "Plan", body = "a word", sealed = false },
              { id = 2, shop = 1, owner = 7, title = "Other", body = "a word", sealed = true },
              { id = 3, shop = 1, owner = 8, folder = 11, labels = [21], title = "Third", body = "a word", sealed = false },
            ]
            Label = [{ id = 20, shop = 1, owner = 7, name = "red" }, { id = 21, shop = 1, owner = 8, name = "red" }]
            NoteTag = [{ id = 30, shop = 1, note = 1, name = "urgent" }, { id = 31, shop = 1, note = 3, name = "urgent" }]
        "#;
        let s = compile(&[
            Source {
                name: "schema.cedarschema".into(),
                text: schema.into(),
            },
            Source {
                name: "policies.cedar".into(),
                text: policies.into(),
            },
        ])
        .schema
        .unwrap();
        let list = |caller: &str, tenant: i64, search: &str, expect: &str| {
            let search = if search.is_empty() {
                String::new()
            } else {
                format!("search = {search:?}")
            };
            format!("[[list]]\ncaller = {caller:?}\ntenant = {tenant}\nmodel = \"Note\"\n{search}\nexpect = {expect}\n")
        };
        let lists = [
            list("user:7", 1, "", "[3, 1, 2]"),
            // Sealed text is not searched, nor text the caller may not read.
            list("user:7", 1, "WORD", "[1]"),
            list("user:8", 1, "word", "[3]"),
            list("user:8", 1, "plan", "[1]"),
            list("user:8", 1, "plan word", "[]"),
            list("user:9", 2, "", "[]"),
            // Through `@search("tags.name")`: in the tags the caller may
            // read, and a word may be found here, another there.
            list("user:7", 1, "URGENT", "[1]"),
            list("user:8", 1, "urgent", "[3]"),
            list("user:7", 1, "urgent plan", "[1]"),
            list("user:8", 1, "urgent plan", "[]"),
        ];
        // Filters, as the list query has them: on a field the caller may
        // not read, nothing passes, whatever the value.
        let filtered = |caller: &str, filters: &str, expect: &str| {
            format!("[[list]]\ncaller = {caller:?}\ntenant = 1\nmodel = \"Note\"\nfilters = {filters}\nexpect = {expect}\n")
        };
        let lists = [
            lists.join("\n"),
            filtered(
                "user:7",
                r#"[{ field = "sealed", op = "eq", value = true }]"#,
                "[2]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "title", op = "in", values = ["Plan", "Third"] }]"#,
                "[1, 3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "owner", op = "ne", value = 7 }, { field = "id", op = "gt", value = 1 }]"#,
                "[3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "body", op = "eq", value = "a word" }]"#,
                "[1, 2]",
            ),
            filtered("user:8", r#"[{ field = "body", op = "not_null" }]"#, "[3]"),
            // Through a reference: to a record the caller may read, by a
            // field they may read.
            filtered(
                "user:7",
                r#"[{ field = "folder.name", op = "eq", value = "Work" }]"#,
                "[1]",
            ),
            filtered(
                "user:8",
                r#"[{ field = "folder.name", op = "eq", value = "Work" }]"#,
                "[3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "folder.owner", op = "eq", value = 7 }]"#,
                "[1]",
            ),
            // Nobody may read a User here, so no path goes through one.
            filtered(
                "user:7",
                r#"[{ field = "folder.owner.id", op = "eq", value = 7 }]"#,
                "[]",
            ),
            filtered(
                "user:8",
                r#"[{ field = "folder.id", op = "eq", value = 10 }]"#,
                "[]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "folder.name", op = "is_null" }]"#,
                "[]",
            ),
            // Through a set: some member. Its ids are the set's to read;
            // its members' fields, theirs.
            filtered(
                "user:7",
                r#"[{ field = "labels", op = "eq", value = 21 }]"#,
                "[1, 3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "labels.name", op = "eq", value = "red" }]"#,
                "[1]",
            ),
            filtered(
                "user:8",
                r#"[{ field = "labels.name", op = "eq", value = "red" }]"#,
                "[1, 3]",
            ),
            filtered("user:7", r#"[{ field = "labels", op = "is_null" }]"#, "[2]"),
            filtered(
                "user:7",
                r#"[{ field = "labels", op = "not_null" }]"#,
                "[1, 3]",
            ),
            // Through a reverse: the children the caller may read.
            filtered(
                "user:7",
                r#"[{ field = "tags.name", op = "eq", value = "urgent" }]"#,
                "[1]",
            ),
            filtered(
                "user:8",
                r#"[{ field = "tags.name", op = "eq", value = "urgent" }]"#,
                "[3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "tags", op = "is_null" }]"#,
                "[2, 3]",
            ),
            filtered(
                "user:7",
                r#"[{ field = "tags", op = "eq", value = 30 }]"#,
                "[1]",
            ),
        ];
        let suite = parse(&s, "t", &format!("{fixtures}\n{}", lists.join("\n"))).unwrap();
        let rs = run_lists(&s, &suite);
        assert_eq!(rs.len(), 30);
        for r in &rs {
            assert!(r.passed, "{:?} found {:?}", r.case, r.found);
        }

        let refused = |text: &str| {
            parse(&s, "t", &format!("{fixtures}\n{text}"))
                .unwrap_err()
                .iter()
                .any(|d| d.code == "P0409")
        };
        assert!(refused("[[list]]\ncaller = \"user:7\"\nmodel = \"Note\"\n"));
        assert!(refused(
            "[[list]]\ncaller = \"user:7\"\nmodel = \"Tag\"\nsearch = \"a\"\nexpect = []\n"
        ));
        let filter = |f: &str| {
            format!(
                "[[list]]\ncaller = \"user:7\"\nmodel = \"Note\"\nfilters = [{f}]\nexpect = []\n"
            )
        };
        assert!(refused(&filter(
            r#"{ field = "nope", op = "eq", value = 1 }"#
        )));
        assert!(refused(&filter(r#"{ field = "title", op = "like" }"#)));
        assert!(refused(&filter(
            r#"{ field = "title.name", op = "eq", value = "a" }"#
        )));
        assert!(refused(&filter(
            r#"{ field = "folder.nope", op = "eq", value = "a" }"#
        )));
    }

    #[test]
    fn a_tests_file_may_take_the_seeds_as_fixtures() {
        let seeds = [(
            "seeds/0001_demo.toml".to_string(),
            "[fixtures]\nShop = [{ id = 1, name = \"Acme\" }]\n[[grant]]\ngrant = \"viewer\"\nprincipal = \"user:7\"\nresource = \"Shop:1\"\n".to_string(),
        )];
        let tests = "seeds = true\n[fixtures]\nUser = [{ id = 7 }]\n";
        let (text, clash) = with_seeds(tests, &seeds);
        assert!(clash.is_empty());
        let t: toml::Table = text.parse().unwrap();
        assert!(t.get("seeds").is_none());
        assert_eq!(t["fixtures"]["Shop"][0]["name"].as_str(), Some("Acme"));
        assert_eq!(t["fixtures"]["User"][0]["id"].as_integer(), Some(7));
        assert_eq!(t["grant"].as_array().map(Vec::len), Some(1));
        // An id both give one model is a problem; without the flag, nothing.
        let (_, clash) = with_seeds("seeds = true\n[fixtures]\nShop = [{ id = 1 }]\n", &seeds);
        assert_eq!(clash[0].code, "P0410");
        assert!(clash[0]
            .message
            .contains("Shop#1 is in seeds/0001_demo.toml and in access.tests.toml"));
        assert_eq!(
            with_seeds(tests.trim_start_matches("seeds = true\n"), &seeds).0,
            tests.trim_start_matches("seeds = true\n")
        );
    }
}

//! Concrete test cases (`access.tests.toml`): fixtures and expected
//! decisions.

use crate::cedar::{CedarDecision, Engine};
use crate::diag::Diagnostic;
use crate::eval::{parse_principal, Decision, Ent, Evaluator, Record, Request, Val, World};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Schema, Scope};
use serde::Serialize;
use std::collections::BTreeSet;
use toml::Value;

#[derive(Clone, Debug, Serialize)]
pub struct Case {
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub id: i64,
    pub action: Action,
    pub field: Option<String>,
    pub expect: bool,
    pub why: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Suite {
    pub now: i64,
    pub world: World,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CaseResult {
    pub case: Case,
    /// The policy IR's decision, with a trace: what the proofs are about.
    pub decision: Decision,
    /// Cedar's decision: what the runtime does.
    pub cedar: CedarDecision,
    /// Both agree with `expect`.
    pub passed: bool,
}

/// Parse `access.tests.toml`.
pub fn parse(schema: &Schema, file: &str, text: &str) -> Result<Suite, Vec<Diagnostic>> {
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        vec![Diagnostic::new("N0401", format!("invalid TOML: {}", e.message())).in_file(file)]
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
                    Diagnostic::new("N0402", format!("unknown model `{model}`"))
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
                        Diagnostic::new("N0403", "every fixture needs an integer id")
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
                            Diagnostic::new("N0404", format!("`{model}` has no field `{k}`"))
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
                            Diagnostic::new("N0405", format!("bad value for `{k}`"))
                                .in_file(file)
                                .at(format!("{path}.{k}")),
                        ),
                    }
                }
                // A missing value is filled in for the tables, except a
                // reference: no placeholder points at a real record.
                for f in m
                    .fields
                    .values()
                    .filter(|f| !f.optional && !f.implicit && !rec.contains_key(&f.name))
                {
                    if matches!(f.ty, FieldType::Ref { .. } | FieldType::PrincipalRef) {
                        diags.push(
                            Diagnostic::new("N0407", format!("{model}#{id} leaves out `{}`, a required reference", f.name))
                                .in_file(file)
                                .at(path.clone())
                                .help(format!("give it the id of a record, or make `{}` optional with `?` in the schema", f.name)),
                        );
                    }
                }
                suite.world.insert(model, id, rec);
            }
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
        let action = get("action")
            .and_then(Value::as_str)
            .and_then(Action::parse);
        let (Some(caller), Some(model), Some(id), Some(action), Some(expect)) = (
            get("caller").and_then(Value::as_str),
            get("model").and_then(Value::as_str),
            get("id").and_then(Value::as_integer),
            action,
            get("expect").and_then(Value::as_bool),
        ) else {
            diags.push(
                Diagnostic::new("N0406", "a case needs caller, model, id, action and expect")
                    .in_file(file)
                    .at(path),
            );
            continue;
        };
        if !schema.models.contains_key(model) {
            diags.push(
                Diagnostic::new("N0402", format!("unknown model `{model}`"))
                    .in_file(file)
                    .at(path),
            );
            continue;
        }
        suite.cases.push(Case {
            caller: caller.to_string(),
            tenant: get("tenant").and_then(Value::as_integer),
            model: model.to_string(),
            id,
            action,
            field: get("field").and_then(Value::as_str).map(str::to_string),
            expect,
            why: get("why").and_then(Value::as_str).map(str::to_string),
        });
    }
    if diags.is_empty() {
        Ok(suite)
    } else {
        Err(diags)
    }
}

fn value(schema: &Schema, ty: &FieldType, v: &Value) -> Option<Val> {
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
    })
}

/// What a case asks about.
pub fn target(c: &Case) -> Target {
    match (&c.field, c.action) {
        (Some(f), Action::Read) => Target::Field(f.clone(), FieldAction::Read),
        (Some(f), _) => Target::Field(f.clone(), FieldAction::Update),
        (None, a) => Target::Action(a),
    }
}

/// Run every case through the evaluator and through Cedar.
pub fn run(schema: &Schema, suite: &Suite) -> Vec<CaseResult> {
    let engine = Engine::new(schema);
    suite
        .cases
        .iter()
        .map(|c| {
            let req =
                request(schema, &suite.world, &c.caller, c.tenant, suite.now).unwrap_or(Request {
                    caller: Ent {
                        model: "User".into(),
                        id: -1,
                    },
                    tenant: c.tenant,
                    roles: BTreeSet::new(),
                    member: false,
                    now: suite.now,
                });
            let ev = Evaluator::new(schema, &suite.world, &req);
            let decision = match (&c.field, c.action) {
                (Some(f), Action::Read) => ev.decide_field(&c.model, f, FieldAction::Read, c.id),
                (Some(f), _) => ev.decide_field(&c.model, f, FieldAction::Update, c.id),
                (None, a) => ev.decide(&c.model, a, c.id),
            };
            let ent = Ent {
                model: c.model.clone(),
                id: c.id,
            };
            let cedar = match &engine {
                Ok(e) => e.decide(schema, &suite.world, &req, &ent, &target(c)),
                Err(err) => CedarDecision {
                    allowed: false,
                    reasons: vec![],
                    errors: vec![err.clone()],
                    reached_cedar: false,
                },
            };
            CaseResult {
                passed: decision.allowed == c.expect && cedar.allowed == c.expect,
                case: c.clone(),
                decision,
                cedar,
            }
        })
        .collect()
}

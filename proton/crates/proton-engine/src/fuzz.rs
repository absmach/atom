//! Differential fuzzing: random worlds drawn from the schema, in which every
//! caller asks every action of every record, decided by Cedar's own engine on
//! the policies as written, by the evaluator (what the proofs are about) and by
//! the generated SQL. A world is one a database could hold: a
//! reference stays in the record's tenant where a key keeps it there. A difference is a translation bug, given
//! with the seed that draws its world again.

use anyhow::Result;
use proton_core::cases::{self, Case, Suite};
use proton_core::eval::{Ent, Grant, Record, Val, World};
use proton_core::policy::{Action, FieldAction};
use proton_core::schema::{self, FieldType, Model, Origin, Scalar, Schema, Scope};
use proton_core::sql::Dialect;
use proton_core::verify;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Records drawn per model, and tenants.
const RECORDS: i64 = 3;
const TENANTS: i64 = 2;
/// Grants drawn per world.
const GRANTS: usize = 12;
const NOW: i64 = 1_700_000_000;

/// One decision that Cedar, the evaluator and the SQL do not all make alike, or
/// that lets a caller out of the request's tenant ([`in_reach`]).
#[derive(Debug, Serialize)]
pub struct Mismatch {
    pub seed: u64,
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub id: i64,
    pub action: String,
    /// None where Cedar does not take the records.
    pub cedar: Option<bool>,
    /// What Cedar could not evaluate.
    pub errors: Vec<String>,
    pub evaluator: bool,
    pub sql: bool,
    /// The SQL allows what is not in the request's tenant.
    pub out_of_tenant: bool,
    pub query: String,
}

/// What a run compared.
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    pub worlds: usize,
    pub decisions: usize,
    /// Decisions the evaluator allows: worlds that deny everything would
    /// agree for nothing.
    pub allowed: usize,
    /// Decisions only the evaluator and the SQL made: some records of the
    /// world are in one another in a ring, which Cedar does not take.
    pub unjudged: usize,
    pub mismatches: Vec<Mismatch>,
    /// List requests run by both strategies ([`crate::equivalence`]).
    pub lists: usize,
    /// Of those, the ones that list something.
    pub lists_found: usize,
    /// Of all, the ones the strategies run differently.
    pub lists_rewritten: usize,
    /// Of those, the ones that list something.
    pub lists_rewritten_found: usize,
    /// Those whose rows or totals differ.
    pub list_mismatches: Vec<crate::equivalence::ListDiff>,
    /// Statements that write, run.
    pub writes: usize,
    /// Of those, the ones that wrote.
    pub writes_made: usize,
    /// Writes refused before any statement: a value its field does not take, or
    /// a record of Atom's own.
    pub writes_refused: usize,
    /// Some rule allows a write, so that none made says nothing.
    pub writable: bool,
    /// Those that wrote what the rules do not allow, or did not write what they
    /// do.
    pub write_mismatches: Vec<crate::writes::WriteDiff>,
}

impl Outcome {
    /// Whether nothing differs: no decision, no list and no write.
    pub fn passed(&self) -> bool {
        self.mismatches.is_empty()
            && self.list_mismatches.is_empty()
            && self.write_mismatches.is_empty()
    }

    /// Whether agreeing says nothing: no decision allows, no write wrote, or no
    /// list compared has a row.
    pub fn empty(&self) -> bool {
        self.allowed == 0
            || (self.writable && self.writes_made == 0)
            || (self.lists > 0 && self.lists_found == 0)
    }

    fn wrote(&mut self, w: crate::writes::Written) {
        self.writes = w.run;
        self.writes_made = w.made;
        self.writes_refused = w.refused;
        self.write_mismatches = w.differ;
    }

    fn compared(&mut self, seed: u64, lists: crate::equivalence::Compared) {
        self.lists = lists.requests;
        self.lists_found = lists.found;
        self.lists_rewritten = lists.rewritten;
        self.lists_rewritten_found = lists.rewritten_found;
        self.list_mismatches = lists.differ;
        self.list_mismatches.iter_mut().for_each(|d| d.seed = seed);
    }
}

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub(crate) fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    pub(crate) fn pick<'a, T>(&mut self, xs: &'a [T]) -> Option<&'a T> {
        (!xs.is_empty()).then(|| &xs[self.below(xs.len())])
    }
}

/// The values rules compare with, so drawn records meet them: the text and
/// numbers written in the Cedar policies, and a few of their own.
fn literals(schema: &Schema) -> (Vec<String>, Vec<i64>) {
    let mut text = vec!["a".to_string(), "b".to_string()];
    let mut ints = vec![0, 1, 2, -1, NOW - 3600, NOW + 3600];
    for v in walk(&schema.cedar.json) {
        match v {
            serde_json::Value::String(s) if s.len() < 40 => text.push(s),
            serde_json::Value::Number(n) => ints.extend(n.as_i64()),
            _ => {}
        }
    }
    text.sort();
    text.dedup();
    (text, ints)
}

fn walk(j: &serde_json::Value) -> Vec<serde_json::Value> {
    match j {
        serde_json::Value::Object(o) => o
            .iter()
            .flat_map(|(k, v)| {
                if k == "Value" {
                    vec![v.clone()]
                } else {
                    walk(v)
                }
            })
            .collect(),
        serde_json::Value::Array(a) => a.iter().flat_map(walk).collect(),
        _ => Vec::new(),
    }
}

/// Whether the field marks a record deleted: rules may read it.
fn marks(f: &schema::Field) -> bool {
    f.stamp == Some(schema::Stamp::Deleted)
}

/// The tenant field of a model in a tenant, if any.
fn tenant_field(m: &Model) -> Option<&str> {
    match &m.scope {
        Scope::Tenant { field } => Some(field),
        _ => None,
    }
}

/// A template that lets someone read a record, and that record or one that it
/// is in. `reads` has the templates of each model.
fn reading(
    schema: &Schema,
    world: &World,
    reads: &[(&str, String)],
    types: &[String],
    rng: &mut Rng,
) -> Option<(String, Ent)> {
    let (model, template) = rng.pick(reads)?;
    let ids: Vec<i64> = world.records.get(*model)?.keys().copied().collect();
    let mut on = Ent {
        model: model.to_string(),
        id: *rng.pick(&ids)?,
    };
    while rng.chance(40) {
        let m = &schema.models[&on.model];
        let above = m.parents.iter().filter_map(|f| {
            let value = world.get(&on)?.get(f)?;
            match (&m.fields[f].ty, value) {
                (FieldType::Ref { target }, Val::Int(id)) => Some(vec![Ent {
                    model: target.clone(),
                    id: *id,
                }]),
                (FieldType::Many { .. }, Val::List(all)) => Some(all.clone()),
                _ => None,
            }
        });
        match rng.pick(&above.flatten().collect::<Vec<_>>()) {
            Some(up) => on = up.clone(),
            None => break,
        }
    }
    types.contains(&on.model).then(|| (template.clone(), on))
}

/// Who has a membership in `tenant`.
fn members(schema: &Schema, world: &World, tenant: Option<i64>) -> Vec<Ent> {
    let Some(mm) = schema.models.values().find(|m| m.membership) else {
        return Vec::new();
    };
    let of = tenant.map(Val::Int);
    let rows = world.records.get(&mm.name).into_iter().flatten();
    rows.filter(|(_, r)| tenant_field(mm).and_then(|f| r.get(f)) == of.as_ref())
        .flat_map(|(_, r)| r.values())
        .filter_map(|v| match v {
            Val::Ent(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

/// Draw world `seed`, with a case for every caller, tenant, record and action.
pub fn suite(schema: &Schema, seed: u64) -> Suite {
    let mut rng = Rng(seed ^ 0x9e37_79b9_7f4a_7c15);
    let (text, ints) = literals(schema);
    // A list's `@through` model holds the list's rows: the lists fill it.
    let through: Vec<&str> = schema
        .models
        .values()
        .flat_map(|m| m.fields.values())
        .filter_map(|f| match &f.ty {
            FieldType::Many { through, .. } => Some(through.as_str()),
            _ => None,
        })
        .collect();
    // Grants are drawn as grants, below, not as records.
    let runtime = [
        schema::GRANT,
        schema::GRANT_ROLE,
        schema::GRANT_ROLE_TEMPLATE,
    ];
    let models: Vec<&Model> = schema
        .models
        .values()
        .filter(|m| {
            !m.join && !through.contains(&m.name.as_str()) && !runtime.contains(&m.name.as_str())
        })
        .collect();
    // Every record's tenant first, so references can stay inside it.
    // Ids are unique across models (on Atom every caller is also a row of
    // one `principals` table); tenants are 1 and 2.
    let mut home: BTreeMap<(String, i64), Option<i64>> = BTreeMap::new();
    for (i, m) in models.iter().enumerate() {
        let ids = match m.scope {
            Scope::TenantRoot => 1..=TENANTS,
            _ => (10 * (i as i64 + 1) + 1)..=(10 * (i as i64 + 1) + RECORDS),
        };
        for (n, id) in (0..).zip(ids) {
            let t = match m.scope {
                Scope::TenantRoot => Some(id),
                // One in each tenant first, for the references that need one.
                Scope::Tenant { .. } if n < TENANTS => Some(1 + n),
                Scope::Tenant { .. } => Some(1 + rng.below(TENANTS as usize) as i64),
                Scope::Global => None,
            };
            home.insert((m.name.clone(), id), t);
        }
    }
    let principals: Vec<Ent> = home
        .keys()
        .filter(|(m, _)| schema.models[m].principal.is_some())
        .map(|(m, id)| Ent {
            model: m.clone(),
            id: *id,
        })
        .collect();
    let in_tenant = |model: &str, t: Option<i64>| -> Vec<i64> {
        home.iter()
            .filter(|((m, _), h)| m == model && (t.is_none() || h.is_none() || **h == t))
            .map(|((_, id), _)| *id)
            .collect()
    };
    // What a reference may name: a record of the same tenant where the database
    // keeps it there, any record otherwise.
    let named = |m: &Model, f: &schema::Field, target: &str, t: Option<i64>| {
        in_tenant(target, t.filter(|_| schema.tied_by_key(m, f).is_some()))
    };
    // Folders in folders: in most worlds each is in earlier ones only. In the
    // others they may form rings, which a database can hold and SQL has to
    // end, but Cedar does not take.
    let rings = seed % 4 == 3;
    let above = |m: &Model, f: &schema::Field, target: &str, id: i64, all: Vec<i64>| {
        let nests = target == m.name && m.parents.contains(&f.name);
        let fits = |o: &i64| rings || !nests || *o < id;
        all.into_iter().filter(fits).collect::<Vec<_>>()
    };
    let mut world = World::default();
    for m in &models {
        for ((model, id), t) in home.iter().filter(|((model, _), _)| model == &m.name) {
            let mut rec = Record::new();
            for f in m
                .fields
                .values()
                .filter(|f| !f.implicit || Some(f.name.as_str()) == tenant_field(m))
            {
                // A record starts at its first revision, and each write counts.
                if f.stamp == Some(schema::Stamp::Revision) {
                    rec.insert(f.name.clone(), Val::Int(1));
                    continue;
                }
                if Some(f.name.as_str()) == tenant_field(m) {
                    // Some records of a model whose tenant is optional are
                    // outside any tenant.
                    if !(schema.may_be_outside(m) && rng.chance(25)) {
                        rec.insert(f.name.clone(), Val::Int(t.unwrap_or(1)));
                    }
                    continue;
                }
                if f.optional && rng.chance(if marks(f) { 75 } else { 25 }) {
                    continue;
                }
                let v = match &f.ty {
                    FieldType::Scalar {
                        scalar: Scalar::Bool,
                    } => Val::Bool(rng.chance(50)),
                    FieldType::Scalar {
                        scalar: Scalar::Text,
                    } => Val::Str(rng.pick(&text).cloned().unwrap_or_default()),
                    // Values Postgres takes for its UUID and JSONB columns.
                    FieldType::Scalar {
                        scalar: Scalar::Uuid,
                    } => Val::Str(format!("00000000-0000-4000-8000-{:012}", rng.below(4))),
                    FieldType::Scalar {
                        scalar: Scalar::Json,
                    } => Val::Str(
                        rng.pick(&["{}", "[]", "\"a\"", "1"])
                            .map_or("{}", |s| *s)
                            .to_string(),
                    ),
                    // Up to what a write accepts, both ends included.
                    FieldType::Scalar { .. } => {
                        let of = (m.name.clone(), f.name.clone());
                        let limit = schema.limits.get(&of).copied().unwrap_or(i64::MAX);
                        let mut from = ints.clone();
                        from.extend([limit, -limit]);
                        from.retain(|i| i.unsigned_abs() <= limit as u64);
                        Val::Int(*rng.pick(&from).unwrap_or(&0))
                    }
                    FieldType::Enum { values, .. } => {
                        Val::Str(rng.pick(values).cloned().unwrap_or_default())
                    }
                    FieldType::Ref { target } => {
                        match rng.pick(&above(m, f, target, *id, named(m, f, target, *t))) {
                            Some(id) => Val::Int(*id),
                            None => continue,
                        }
                    }
                    FieldType::PrincipalRef => match rng.pick(&principals) {
                        Some(p) => Val::Ent(p.clone()),
                        None => continue,
                    },
                    FieldType::Many {
                        target,
                        through,
                        target_column,
                        ..
                    } => Val::List(
                        // The join's reference to the member.
                        schema.models[through]
                            .fields
                            .values()
                            .find(|j| j.column == *target_column)
                            .map(|j| named(&schema.models[through], j, target, *t))
                            .map(|all| above(m, f, target, *id, all))
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|_| rng.chance(40))
                            .map(|id| Ent {
                                model: target.clone(),
                                id,
                            })
                            .collect(),
                    ),
                    FieldType::Roles => Val::Roles(
                        schema
                            .roles
                            .iter()
                            .filter(|_| rng.chance(40))
                            .cloned()
                            .collect(),
                    ),
                };
                rec.insert(f.name.clone(), v);
            }
            world.insert(model, *id, rec);
        }
    }
    // Two sets may share a join table: what one draws, the other holds.
    world.link_sets(schema);
    // Memberships: each caller in each tenant, or not, with some roles.
    if let Some(mm) = models.iter().find(|m| m.membership) {
        world.records.remove(&mm.name);
        let (tf, pf, rf) = (
            tenant_field(mm),
            mm.fields.values().find(|f| f.ty == FieldType::PrincipalRef),
            mm.fields.values().find(|f| f.ty == FieldType::Roles),
        );
        let mut id = 0;
        for p in &principals {
            for t in 1..=TENANTS {
                if !rng.chance(60) {
                    continue;
                }
                id += 1;
                let mut rec = Record::new();
                if let (Some(tf), Some(pf), Some(rf)) = (tf, pf, rf) {
                    rec.insert(tf.to_string(), Val::Int(t));
                    rec.insert(pf.name.clone(), Val::Ent(p.clone()));
                    rec.insert(
                        rf.name.clone(),
                        Val::Roles(
                            schema
                                .roles
                                .iter()
                                .filter(|_| rng.chance(40))
                                .cloned()
                                .collect(),
                        ),
                    );
                }
                if let Some(FieldType::Enum { values, .. }) = mm.fields.get("status").map(|f| &f.ty)
                {
                    rec.insert(
                        "status".into(),
                        Val::Str(if rng.chance(85) {
                            "active".into()
                        } else {
                            values.last().cloned().unwrap_or_default()
                        }),
                    );
                }
                world.insert(&mm.name, id, rec);
            }
        }
    }
    // Grants of the app's templates, on records of the types they name;
    // some have expired.
    let enum_of = |field: &str| match schema
        .models
        .get(schema::GRANT)
        .and_then(|m| m.fields.get(field))
        .map(|f| &f.ty)
    {
        Some(FieldType::Enum { values, .. }) => values.clone(),
        _ => Vec::new(),
    };
    let (templates, types) = (enum_of("grant"), enum_of("resource_type"));
    // To callers, and to the groups that callers are in.
    let groups: Vec<Ent> = enum_of("group_type")
        .iter()
        .flat_map(|g| {
            in_tenant(g, None).into_iter().map(|id| Ent {
                model: g.clone(),
                id,
            })
        })
        .collect();
    let mut reads: Vec<(&str, String)> = Vec::new();
    for m in &models {
        let mut by = BTreeSet::new();
        for p in m.access.action(Action::Read).iter().flat_map(|r| &r.allow) {
            p.templates(&mut by);
        }
        reads.extend(by.into_iter().map(|t| (m.name.as_str(), t)));
    }
    for _ in 0..if templates.is_empty() { 0 } else { GRANTS } {
        // One in two lets a member read a record. Drawn blind, few would, and
        // lists that find nothing agree on nothing.
        if rng.chance(50) {
            let aimed = reading(schema, &world, &reads, &types, &mut rng);
            if let Some((template, resource)) = aimed {
                let tenant = home[&(resource.model.clone(), resource.id)];
                if let Some(p) = rng.pick(&members(schema, &world, tenant)) {
                    world.grants.push(Grant {
                        grant: Some(template),
                        role: None,
                        principal: p.clone(),
                        resource,
                        expires: None,
                    });
                    continue;
                }
            }
        }
        let to = match rng.chance(40) && !groups.is_empty() {
            true => &groups,
            false => &principals,
        };
        let (Some(t), Some(ty), Some(p)) = (
            rng.pick(&templates).cloned(),
            rng.pick(&types).cloned(),
            rng.pick(to).cloned(),
        ) else {
            break;
        };
        let Some(id) = rng.pick(&in_tenant(&ty, None)).copied() else {
            continue;
        };
        let expires = match rng.below(5) {
            0 => Some(NOW - 10),
            1 => Some(NOW + 10),
            _ => None,
        };
        world.grants.push(Grant {
            grant: Some(t),
            role: None,
            principal: p,
            resource: Ent { model: ty, id },
            expires,
        });
    }
    // The cases: every caller, tenant, record and action.
    let platform: Vec<String> = schema.platform_roles().into_iter().collect();
    let context: Vec<(String, bool, String)> = schema.context_tests().into_iter().collect();
    let mut cases = Vec::new();
    for p in &principals {
        let kind = schema.models[&p.model]
            .principal
            .as_ref()
            .map_or("user", |k| k.as_str())
            .to_string();
        // Each tenant, and no tenant at all where a record may be outside one.
        let outside = models.iter().any(|m| schema.may_be_outside(m));
        let tenants = (1..=TENANTS).map(Some).chain(outside.then_some(None));
        for t in tenants {
            for m in models.iter().filter(|m| !m.membership) {
                let mut targets: Vec<(Action, Option<String>, Option<String>)> =
                    Action::ALL.iter().map(|a| (*a, None, None)).collect();
                targets.extend(
                    m.actions
                        .iter()
                        .map(|a| (Action::Read, None, Some(a.clone()))),
                );
                for (f, rules) in &m.access.fields {
                    for fa in rules.keys() {
                        let a = if *fa == FieldAction::Read {
                            Action::Read
                        } else {
                            Action::Update
                        };
                        targets.push((a, Some(f.clone()), None));
                    }
                }
                for id in in_tenant(&m.name, None) {
                    for (action, field, custom) in &targets {
                        cases.push(Case {
                            caller: format!("{kind}:{}", p.id),
                            tenant: t,
                            model: m.name.clone(),
                            id,
                            action: *action,
                            field: field.clone(),
                            custom: custom.clone(),
                            expect: false,
                            why: None,
                            platform_roles: platform
                                .iter()
                                .filter(|_| rng.chance(20))
                                .cloned()
                                .collect(),
                            context: context
                                .iter()
                                .filter(|_| rng.chance(50))
                                .map(|(n, like, v)| {
                                    (
                                        n.clone(),
                                        if *like {
                                            v.replace("\\*", "\u{0}")
                                                .replace('*', "x")
                                                .replace('\u{0}', "*")
                                        } else {
                                            v.clone()
                                        },
                                    )
                                })
                                .collect(),
                        });
                    }
                }
            }
        }
    }
    Suite {
        now: NOW,
        world,
        cases,
        lists: Vec::new(),
    }
}

/// Run `worlds` worlds from `seed` through SQLite, or Postgres at `pg`
/// (`Some(None)`: the local container), side by side. In the first `lists` of
/// them every list is compared too, which takes most of the time.
pub fn run(
    schema: &Schema,
    worlds: usize,
    lists: usize,
    seed: u64,
    pg: Option<Option<&str>>,
) -> Result<Outcome> {
    let seeds: Vec<(u64, bool)> = (0..worlds)
        .map(|w| (seed.wrapping_add(w as u64), w < lists))
        .collect();
    let mut out = Outcome::default();
    for one in verify::side_by_side(seeds, |(seed, lists)| world(schema, seed, lists, pg)) {
        let one = one?;
        out.worlds += 1;
        out.decisions += one.decisions;
        out.allowed += one.allowed;
        out.unjudged += one.unjudged;
        out.mismatches.extend(one.mismatches);
        out.lists += one.lists;
        out.lists_found += one.lists_found;
        out.lists_rewritten += one.lists_rewritten;
        out.lists_rewritten_found += one.lists_rewritten_found;
        out.list_mismatches.extend(one.list_mismatches);
        out.writes += one.writes;
        out.writable |= one.writable;
        out.writes_made += one.writes_made;
        out.writes_refused += one.writes_refused;
        out.write_mismatches.extend(one.write_mismatches);
    }
    Ok(out)
}

fn world(schema: &Schema, seed: u64, lists: bool, pg: Option<Option<&str>>) -> Result<Outcome> {
    let suite = suite(schema, seed);
    let mut out = Outcome::default();
    let results = match pg {
        None => {
            let ddl = crate::sandbox::loose_ddl(schema, Dialect::Sqlite);
            let mut sb = crate::sandbox::Sandbox::with_tables(&ddl)?;
            sb.load(schema, &suite)?;
            if lists {
                out.compared(
                    seed,
                    crate::equivalence::differences(&mut sb, schema, &suite)?,
                );
            }
            out.wrote(crate::writes::compare(&mut sb, schema, &suite, seed)?);
            sb.run(schema, &suite)?
        }
        Some(url) => {
            let ddl = crate::sandbox::loose_ddl(schema, Dialect::Postgres);
            let mut sb = crate::pg::PgSandbox::new(url, &ddl)?;
            sb.load(schema, &suite)?;
            if lists {
                out.compared(
                    seed,
                    crate::equivalence::differences(&mut sb, schema, &suite)?,
                );
            }
            out.wrote(crate::writes::compare(&mut sb, schema, &suite, seed)?);
            sb.run(schema, &suite)?
        }
    };
    let written = [Action::Create, Action::Update, Action::Delete];
    // Of what `writes::compare` tries: no membership, and nothing that holds a set.
    let tried: BTreeSet<&str> = suite.cases.iter().map(|c| c.model.as_str()).collect();
    out.writable = (tried.iter().map(|m| &schema.models[*m])).any(|m| {
        let mut rules = written.iter().filter_map(|a| m.access.action(*a));
        !proton_core::write::atoms_own(schema, m) && rules.any(|r| r.allow.is_some())
    });
    out.decisions = results.len();
    out.allowed = results.iter().filter(|r| r.eval_allowed).count();
    let cedar = cases::run(schema, &suite);
    for r in results {
        let c = &suite.cases[r.index];
        let judge = &cedar[r.index].cedar;
        let cedar = judge.judged().then_some(judge.allowed);
        out.unjudged += usize::from(judge.ring);
        let out_of_tenant = r.sql_allowed && !in_reach(schema, &suite, c);
        if r.sql_allowed == r.eval_allowed
            && (judge.ring || cedar == Some(r.sql_allowed))
            && !out_of_tenant
        {
            continue;
        }
        out.mismatches.push(Mismatch {
            seed,
            caller: c.caller.clone(),
            tenant: c.tenant,
            model: c.model.clone(),
            id: c.id,
            action: proton_core::smt::target_label(&cases::target(c)),
            cedar,
            errors: judge.errors.clone(),
            evaluator: r.eval_allowed,
            sql: r.sql_allowed,
            out_of_tenant,
            query: r.sql,
        });
    }
    Ok(out)
}

/// Whether the record of `c` may be reached in its request at all: it is in the
/// request's tenant, and the caller is a member of it or holds a platform role
/// that a rule names. Cedar, the evaluator, the SQL and the proofs all go by
/// what the compiler found to be a model's tenant, so none of them would notice
/// a model it lost. This goes by the record: one that names a tenant is in it,
/// unless its model says `@global`, or is a built-in one that is so: a person
/// is in no tenant, whichever they work for.
fn in_reach(schema: &Schema, suite: &Suite, c: &Case) -> bool {
    let (m, rec) = (
        &schema.models[&c.model],
        suite.world.records[&c.model].get(&c.id),
    );
    let global = m.global || (m.origin != Origin::Project && m.scope == Scope::Global);
    let Some(tenant) = schema.tenant.as_ref().filter(|_| !global) else {
        return true;
    };
    let named: Vec<i64> = if m.name == *tenant {
        vec![c.id]
    } else {
        let to_tenant =
            |f: &&schema::Field| matches!(&f.ty, FieldType::Ref { target } if target == tenant);
        let fields: Vec<_> = m.fields.values().filter(to_tenant).collect();
        if fields.is_empty() {
            return true;
        }
        let value = |f: &&schema::Field| match rec?.get(&f.name)? {
            Val::Int(id) => Some(*id),
            _ => None,
        };
        fields.iter().filter_map(value).collect()
    };
    let Some(asked) = c.tenant else {
        return named.is_empty();
    };
    let member = cases::request(schema, &suite.world, &c.caller, c.tenant, suite.now)
        .is_some_and(|r| r.member);
    let held = |r: &String| c.platform_roles.contains(r);
    named.contains(&asked) && (member || schema.platform_roles().iter().any(held))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn app(models: &str, rules: &str) -> Schema {
        let of = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            of("schema/app.cedarschema", models),
            of("schema/app.cedar", rules),
        ]);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    fn agrees(schema: &Schema) {
        let out = super::run(schema, 8, 2, 1, None).unwrap();
        let differ = (out.mismatches.first(), out.write_mismatches.first());
        assert!(out.passed() && !out.empty(), "{differ:#?}");
    }

    /// Cedar is told of JSON too, as the text it is declared as.
    #[test]
    fn a_rule_may_ask_for_json() {
        agrees(&app(
            r#"@tenant entity Org { name: String };
               entity User;
               entity Membership;
               entity Note in [Org] { org: Org, @type("json") more?: String };"#,
            r#"permit (principal, action in [Action::"read", Action::"create"], resource is Note)
               when { resource has more };"#,
        ));
    }

    /// A change to a set is refused where the rule on it, which reads it, does
    /// not hold on what the change leaves.
    #[test]
    fn a_rule_may_read_the_set_it_guards() {
        agrees(&app(
            r#"@tenant entity Org { name: String };
               entity User;
               entity Membership;
               entity Note in [Org] { org: Org, author: User, readers: Set<User>, barred: Set<User> };"#,
            r#"permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"update.readers"], resource is Note);
               forbid (principal, action == Action::"update", resource is Note)
               when { resource.barred.contains(principal) };
               forbid (principal, action == Action::"update.readers", resource is Note)
               when { resource.readers.contains(resource.author) };"#,
        ));
    }

    /// A write counts the revision on, and the rules hold on what it leaves.
    #[test]
    fn a_rule_may_read_the_revision() {
        agrees(&app(
            r#"@tenant entity Org { name: String };
               entity User;
               entity Membership;
               entity Note in [Org] { org: Org, title: String, @revision rev: Long };"#,
            r#"permit (principal, action in [Action::"read", Action::"create"], resource is Note);
               permit (principal, action == Action::"update", resource is Note) when { resource.rev == 1 };"#,
        ));
    }

    /// A person is in no tenant, whichever they work for.
    #[test]
    fn a_person_may_name_a_tenant() {
        agrees(&app(
            r#"@tenant entity Shop { name: String };
               entity User { employer?: Shop };
               entity Membership;
               entity Item in [Shop] { shop: Shop, title: String };"#,
            r#"permit (principal, action == Action::"read", resource is User);
               permit (principal, action in [Action::"read", Action::"create"], resource is Item);"#,
        ));
    }

    /// Nobody writes a membership as a record, so none written is no fault.
    #[test]
    fn rules_may_be_about_writing_memberships_only() {
        agrees(&app(
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Membership in [Org] { org: Org, user: User };
               entity Note in [Org] { org: Org, title: String };"#,
            r#"permit (principal, action == Action::"read", resource is Note);
               permit (principal, action == Action::"create", resource is Membership)
               when { principal in resource.org.admin };"#,
        ));
    }

    /// Nor is the model that holds a set drawn: the sets fill it.
    #[test]
    fn rules_may_be_about_writing_what_holds_a_set_only() {
        agrees(&app(
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Membership;
               entity Note in [Org] { org: Org, @through("Share") readers: Set<User> };
               entity Share in [Org] { org: Org, note: Note, user: User };"#,
            r#"permit (principal, action == Action::"read", resource is Note);
               permit (principal, action in [Action::"create", Action::"delete"], resource is Share)
               when { principal in resource.org.admin };"#,
        ));
    }

    /// Without Cedar's answer there is no agreement, but for records in a ring.
    #[test]
    fn a_cedar_that_cannot_start_fails_the_run() {
        let mut schema = small("people");
        schema.cedar.schema = "no schema".into();
        let out = super::run(&schema, 1, 0, 7, None).unwrap();
        assert!(!out.passed() && out.unjudged == 0);
        assert!(out.mismatches.iter().all(|m| !m.errors.is_empty()));
    }

    /// What the compiler takes for global is caught by what the records say.
    /// The evaluator, the SQL and Cedar agree on such a schema.
    #[test]
    fn a_model_that_lost_its_tenant_is_found() {
        let mut schema = small("people");
        assert!(super::run(&schema, 5, 0, 7, None).unwrap().passed());
        schema.models["Doc"].scope = Scope::Global;
        let out = super::run(&schema, 5, 0, 7, None).unwrap();
        assert!(!out.passed());
        assert!(out.mismatches.iter().all(|m| m.model == "Doc"
            && m.out_of_tenant
            && m.sql
            && m.evaluator
            && m.cedar == Some(true)));
        // Meant to be so, it is nothing to report.
        schema.models["Doc"].global = true;
        assert!(super::run(&schema, 5, 0, 7, None).unwrap().passed());
    }

    /// A list that differs fails a run as a decision does.
    #[test]
    fn a_list_difference_fails_the_run() {
        let mut out = Outcome::default();
        assert!(out.passed());
        out.list_mismatches.push(crate::equivalence::ListDiff {
            seed: 7,
            caller: "user:1".into(),
            tenant: Some(1),
            model: "Task".into(),
            query: "{}".into(),
            what: "total".into(),
            plain: "1".into(),
            candidates: "0".into(),
        });
        assert!(!out.passed());
    }

    /// Nor does a run count that compared refusals and empty lists only.
    #[test]
    fn agreeing_on_nothing_is_no_result() {
        let mut out = Outcome::default();
        assert!(out.empty());
        out.allowed = 1;
        assert!(!out.empty());
        out.lists = 4;
        assert!(out.empty());
        out.lists_found = 1;
        assert!(!out.empty());
    }

    /// The evaluator and the generated SQL agree on random worlds of every
    /// example app, and the worlds allow something; both list strategies
    /// return the same.
    #[test]
    fn random_worlds_decide_alike_in_sql() {
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        // Agreeing on lists that find nothing proves little.
        let mut found = 0;
        for app in [
            "projects",
            "projects-fixed",
            "fleet",
            "grants",
            "device-fleets",
        ] {
            let p = proton_core::project::load(&examples.join(app)).unwrap();
            let schema = p.schema.unwrap();
            let out = super::run(&schema, 2, 2, 7, None).unwrap();
            assert!(!out.empty(), "{app}: agreed on nothing");
            assert!(
                out.mismatches.is_empty(),
                "{app}: {:?}",
                out.mismatches.first()
            );
            assert!(out.lists > 0, "{app}: no list compared");
            eprintln!(
                "{app}: {} lists, {} rewritten, {} of them listing something",
                out.lists, out.lists_rewritten, out.lists_rewritten_found
            );
            found += out.lists_rewritten_found;
            assert!(
                out.list_mismatches.is_empty(),
                "{app}: {} lists differ, first {:?}",
                out.list_mismatches.len(),
                out.list_mismatches.first()
            );
        }
        assert!(found > 0, "no rewritten list found anything");
    }

    /// Apps for what the examples do not have: records six models deep,
    /// teams in teams, folders in a set of folders and in a project, and sums.
    pub(crate) const SMALL: [(&str, &str, &str); 9] = [
        (
            "chain",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity A { org: Org };
               entity B in [A] { org: Org, a: A };
               entity C in [B] { org: Org, b: B };
               entity D in [C] { org: Org, c: C };
               entity E in [D] { org: Org, d?: D };
               entity F in [E] { org: Org, e: E };"#,
            r#"@grant("reader")
               permit (principal in ?principal, action == Action::"read", resource is F in ?resource);"#,
        ),
        (
            "teams",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User in [Team] { teams: Set<Team> };
               entity Team in [Team] { org: Org, parent?: Team };
               entity Doc { org: Org, name: String };"#,
            r#"@grant("editor")
               permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Doc in ?resource);"#,
        ),
        (
            "units",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User in [Unit, Team] { unit?: Unit, teams: Set<Team> };
               entity Unit in [Unit] { org: Org, inside: Set<Unit> };
               entity Team in [Unit] { org: Org, unit: Unit };
               entity Doc { org: Org, name: String };"#,
            r#"@grant("editor")
               permit (principal in ?principal, action == Action::"read", resource is Doc in ?resource);"#,
        ),
        (
            "folders",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Project { org: Org };
               entity Folder in [Folder, Project] { org: Org, inside: Set<Folder>, project?: Project };
               entity File in [Folder] { org: Org, folders: Set<Folder> };
               entity Note in [Folder] { org: Org, folder?: Folder };
               entity Task in [Task, Project] { org: Org, parent?: Task, project?: Project };"#,
            r#"@grant("reader")
               permit (principal in ?principal, action == Action::"read", resource is File in ?resource);
               @grant("reader")
               permit (principal in ?principal, action == Action::"read", resource is Note in ?resource);
               @grant("reader")
               permit (principal in ?principal, action == Action::"read", resource is Task in ?resource);
               @grant("reader")
               permit (principal in ?principal, action == Action::"read", resource is Folder in ?resource);"#,
        ),
        ("sums", SUMS[0].1, SUMS[1].1),
        // A person may be of another tenant, or of none, and so may a set's.
        (
            "people",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Person in [Org] { org?: Org, vip: Bool };
               entity Doc { org: Org, origin: Org, owner: Person, readers: Set<Person> };"#,
            r#"permit (principal, action == Action::"read", resource is Doc)
               when { resource.owner has org && resource.owner.org == resource.org && resource.owner.vip };
               permit (principal, action == Action::"update", resource is Doc)
               unless { resource.owner has org && resource.owner.org == resource.org };
               permit (principal, action == Action::"delete", resource is Doc)
               when { resource.readers.contains(resource.owner) && resource.origin == resource.org };"#,
        ),
        // Records that belong to others, by a reference and in a set that only
        // some may see.
        (
            "shelves",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Tag { org: Org, name: String };
               entity Shelf {
                 org: Org, name: String, owner: User, tags: Set<Tag>,
                 @reverse("shelf") books: Set<Book>,
               };
               entity Book { org: Org, name?: String, open: Bool, lent: Bool, shelf: Shelf };"#,
            r#"permit (principal, action == Action::"read", resource is Tag);
               permit (principal, action == Action::"read", resource is Shelf);
               permit (principal, action == Action::"read.tags", resource is Shelf)
               when { resource.owner == principal };
               permit (principal, action == Action::"read", resource is Book)
               when { resource.open || resource.shelf.owner == principal };
               permit (principal, action == Action::"read.shelf", resource is Book)
               unless { resource.lent };"#,
        ),
        // Every kind of write, each allowed to some and refused to others.
        (
            "notes",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Folder in [Org] { org: Org, owner: User };
               entity Note in [Folder] {
                 org: Org, folder: Folder, owner: User, open: Bool,
                 @revision version: Long, @once seal?: String, readers: Set<User>,
               };"#,
            r#"permit (principal, action in [Action::"create", Action::"update", Action::"update.folder", Action::"delete"], resource is Note)
               when { resource.folder.owner == principal };
               permit (principal, action in [Action::"read", Action::"update"], resource is Note)
               when { resource.owner == principal };
               permit (principal, action in [Action::"update.owner", Action::"update.readers"], resource is Note)
               when { resource.owner == principal && resource.open };"#,
        ),
        (
            "deleted",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               @soft_delete("deletedAt") entity Project in [Org] { org: Org, owner: User, deletedAt?: Long };
               entity Task in [Project] { org: Org, project: Project };
               entity Note in [Project] { org: Org, project?: Project };"#,
            r#"permit (principal, action in [Action::"read", Action::"delete"], resource is Project)
               when { resource.owner == principal };
               permit (principal, action == Action::"read", resource is Task)
               when { resource.project.owner == principal };
               permit (principal, action == Action::"read", resource is Note)
               when { resource has project && resource.project.owner == principal && !(resource.project has deletedAt) };"#,
        ),
    ];

    pub(crate) fn small(app: &str) -> Schema {
        let (_, schema, policies) = SMALL.iter().find(|(n, ..)| *n == app).unwrap();
        let of = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            of("schema/app.cedarschema", schema),
            of("schema/app.cedar", policies),
        ]);
        c.schema
            .unwrap_or_else(|| panic!("{app}: {:?}", c.diagnostics))
    }

    /// What `random_worlds_decide_alike_in_sql` asks of the examples, of the
    /// small apps.
    fn small_worlds(pg: Option<Option<&str>>, worlds: usize, lists: usize) {
        std::thread::scope(|s| {
            for (app, ..) in SMALL {
                s.spawn(move || {
                    let t = std::time::Instant::now();
                    let out = super::run(&small(app), worlds, lists, 7, pg).unwrap();
                    eprintln!(
                        "{app}: {} decisions, {} allowed, {} lists, {} rewritten, {} found, {:?}",
                        out.decisions,
                        out.allowed,
                        out.lists,
                        out.lists_rewritten,
                        out.lists_rewritten_found,
                        t.elapsed()
                    );
                    assert!(!out.empty(), "{app}: agreed on nothing");
                    // Cedar decides in the worlds without rings, and only there.
                    assert!(out.unjudged < out.decisions / 2, "{app}: {}", out.unjudged);
                    let nests = ["teams", "units", "folders"].contains(&app);
                    assert_eq!(out.unjudged > 0, nests, "{app}: rings");
                    assert!(
                        out.write_mismatches.is_empty(),
                        "{app}: {:#?}",
                        out.write_mismatches.first()
                    );
                    assert!(
                        out.mismatches.is_empty(),
                        "{app}: {} differ, first {:#?}",
                        out.mismatches.len(),
                        out.mismatches.first()
                    );
                    assert!(
                        out.list_mismatches.is_empty(),
                        "{app}: {} lists differ, first {:#?}",
                        out.list_mismatches.len(),
                        out.list_mismatches.first()
                    );
                });
            }
        });
    }

    #[test]
    fn random_worlds_of_small_apps_decide_alike_in_sql() {
        small_worlds(None, 40, 8);
    }

    #[test]
    #[ignore = "needs Docker, or PROTON_TEST_PG with a Postgres address"]
    fn random_worlds_of_small_apps_decide_alike_on_postgres() {
        let url = std::env::var("PROTON_TEST_PG").ok();
        small_worlds(Some(url.as_deref()), 12, 1);
    }

    /// Every field that a table holds as `NOT NULL` has a value: without one
    /// Cedar cannot read the rule, and SQL reads it as false.
    #[test]
    fn worlds_leave_out_no_required_field() {
        for (app, ..) in SMALL {
            let schema = small(app);
            for seed in 0..40 {
                for (model, records) in suite(&schema, seed).world.records {
                    let fields = schema.models[&model].fields.values();
                    for f in fields.filter(|f| !f.optional && !f.implicit && f.stamp.is_none()) {
                        assert!(
                            records.values().all(|r| r.contains_key(&f.name)),
                            "{app}, seed {seed}: {model}.{}",
                            f.name
                        );
                    }
                }
            }
        }
    }

    /// The worlds hold what the database lets in, and no more: a person of
    /// another tenant in a reference and in a set, and another tenant named
    /// beside the record's own; but never a record that a key ties to its own.
    #[test]
    fn worlds_cross_tenants_only_where_no_key_forbids_it() {
        let crossing = |app: &str| {
            let schema = small(app);
            let mut found = BTreeSet::new();
            for seed in 0..20 {
                let world = suite(&schema, seed).world;
                let records = &world.records;
                for (m, rec) in records
                    .iter()
                    .flat_map(|(m, r)| r.values().map(move |r| (m, r)))
                {
                    let Some(home) = tenant_field(&schema.models[m]).map(|f| rec.get(f)) else {
                        continue;
                    };
                    for (f, v) in rec {
                        let target = match &schema.models[m].fields[f].ty {
                            FieldType::Ref { target } | FieldType::Many { target, .. } => target,
                            _ => continue,
                        };
                        let ids = match v {
                            Val::Int(id) => vec![*id],
                            Val::List(all) => all.iter().map(|e| e.id).collect(),
                            _ => continue,
                        };
                        let of = |id: i64| match tenant_field(&schema.models[target]) {
                            Some(f) => world.records[target][&id].get(f).cloned(),
                            None => Some(Val::Int(id)),
                        };
                        if home.is_some()
                            && schema.models[target].scope != Scope::Global
                            && ids
                                .iter()
                                .any(|id| of(*id).is_some_and(|t| Some(&t) != home))
                        {
                            found.insert(format!("{m}.{f}"));
                        }
                    }
                }
            }
            found
        };
        let loose = ["Doc.origin", "Doc.owner", "Doc.readers"].map(String::from);
        assert_eq!(crossing("people"), BTreeSet::from(loose));
        assert_eq!(crossing("folders"), BTreeSet::new());
    }

    /// Teams whose members see them, with the two sets on one join table.
    const TEAMS: [(&str, &str); 2] = [
        (
            "schema/app.cedarschema",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User in [Team] { @through("TeamMember") teams: Set<Team> };
               entity Team { org: Org, owner: User, @through("TeamMember") members: Set<User> };
               entity TeamMember { org: Org, team: Team, user: User };"#,
        ),
        (
            "schema/app.cedar",
            r#"permit (principal is User, action == Action::"read", resource is Team)
               when { resource.owner == principal || resource.members.contains(principal) };
               permit (principal, action == Action::"read", resource is TeamMember)
               when { resource.team.owner == principal };"#,
        ),
    ];

    fn teams() -> proton_core::schema::Schema {
        let c = proton_core::schema::compile(&TEAMS.map(|(name, text)| proton_core::Source {
            name: name.into(),
            text: text.into(),
        }));
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    #[test]
    fn two_sets_on_one_join_table_hold_the_same_links() {
        let out = super::run(&teams(), 20, 20, 0, None).unwrap();
        assert!(out.allowed > 0);
        assert!(out.mismatches.is_empty(), "{:?}", out.mismatches.first());
    }

    /// Each link is one row, wherever the fixtures say it: in one set, in
    /// both, or as a record of the join model.
    #[test]
    fn a_link_said_twice_is_stored_once() {
        let schema = teams();
        for (teams, members, records) in [
            ("[5]", "[]", "[]"),
            ("[]", "[11]", "[]"),
            ("[]", "[]", "[{ id = 1, org = 1, team = 5, user = 11 }]"),
            ("[5]", "[11]", "[{ id = 1, org = 1, team = 5, user = 11 }]"),
        ] {
            let text = format!(
                r#"[fixtures]
                Org = [{{ id = 1, name = "Acme" }}]
                User = [{{ id = 10, email = "ada@acme.test" }}, {{ id = 11, email = "ben@acme.test", teams = {teams} }}]
                Membership = [{{ id = 1, org = 1, principal = "user:11", roles = [] }}]
                Team = [{{ id = 5, org = 1, owner = 10, members = {members} }}]
                TeamMember = {records}
                [[case]]
                caller = "user:11"
                tenant = 1
                model = "Team"
                id = 5
                action = "read"
                expect = true"#
            );
            let suite = proton_core::cases::parse(&schema, "access.tests.toml", &text).unwrap();
            assert!(proton_core::cases::run(&schema, &suite)[0].passed, "{text}");
            let rows = crate::sandbox::inserts(&schema, &suite).unwrap();
            let links = rows.iter().filter(|r| r.table == "team_member").count();
            assert_eq!(links, 1, "{text}");
        }
    }

    /// Sums of fields in every place a policy can have one.
    const SUMS: [(&str, &str); 2] = [
        (
            "schema/app.cedarschema",
            r#"@tenant entity Org { name: String, admin: Role };
               entity User;
               entity Item { org: Org, a: Long, b: Long, c?: Long, open: Bool };"#,
        ),
        (
            "schema/app.cedar",
            r#"permit (principal, action == Action::"read", resource is Item)
               when { resource.a + resource.b < 10 };
               forbid (principal, action == Action::"read", resource is Item)
               when { resource has c && resource.c + resource.a > 100 };
               permit (principal, action == Action::"update", resource is Item)
               when { !(resource.a + resource.b < 0) };
               permit (principal, action == Action::"delete", resource is Item)
               when { resource.open || resource.a - resource.b > 0 };
               forbid (principal, action == Action::"delete", resource is Item)
               when { resource.a + resource.b + 1 > 5 && !resource.open };"#,
        ),
    ];

    fn sums() -> (proton_core::schema::Schema, Suite) {
        let c = proton_core::schema::compile(&SUMS.map(|(name, text)| proton_core::Source {
            name: name.into(),
            text: text.into(),
        }));
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let big = [i64::MIN, -7, 0, 3, i64::MAX / 2 + 1, i64::MAX];
        let (mut items, mut cases, mut id) = (String::new(), String::new(), 100);
        for a in big {
            for b in big {
                for (c, open) in [
                    ("", true),
                    (", c = 5", false),
                    (", c = 9223372036854775807", true),
                ] {
                    id += 1;
                    items +=
                        &format!("{{ id = {id}, org = 1, a = {a}, b = {b}, open = {open}{c} }},\n");
                    for action in ["read", "update", "delete"] {
                        cases += &format!("[[case]]\ncaller = \"user:11\"\ntenant = 1\nmodel = \"Item\"\nid = {id}\naction = \"{action}\"\nexpect = true\n");
                    }
                }
            }
        }
        let text = format!("[fixtures]\nOrg = [{{ id = 1, name = \"Acme\" }}]\nUser = [{{ id = 11, email = \"ben@acme.test\" }}]\nMembership = [{{ id = 1, org = 1, principal = \"user:11\", roles = [] }}]\nItem = [\n{items}]\n{cases}");
        let suite = proton_core::cases::parse(&schema, "access.tests.toml", &text).unwrap();
        (schema, suite)
    }

    /// Rows that no write accepts, put in around Atom: no statement fails, SQL
    /// decides as the evaluator does, and neither allows what Cedar refuses.
    fn sums_never_open(results: Vec<crate::sandbox::SqlCase>, schema: &Schema, suite: &Suite) {
        let cedar = proton_core::cases::run(schema, suite);
        let (mut narrower, mut allowed) = (0, 0);
        for r in &results {
            let c = &suite.cases[r.index];
            let what = format!(
                "{:?} {} {:?}",
                c.action, c.id, suite.world.records["Item"][&c.id]
            );
            assert_eq!(r.sql_allowed, r.eval_allowed, "{what}\n{}", r.sql);
            let reference = cedar[r.index].cedar.allowed;
            assert!(reference || !r.sql_allowed, "wider than Cedar: {what}");
            narrower += usize::from(reference && !r.sql_allowed);
            allowed += usize::from(r.sql_allowed);
        }
        eprintln!(
            "{} decisions, {allowed} allowed, {narrower} only by Cedar",
            results.len()
        );
        assert!(allowed > 0);
    }

    #[test]
    fn a_sum_past_64_bits_never_gives_access() {
        let (schema, suite) = sums();
        assert_eq!(
            schema.limits[&("Item".to_string(), "a".to_string())],
            i64::MAX / 3
        );
        let ddl = crate::sandbox::loose_ddl(&schema, Dialect::Sqlite);
        let sb = crate::sandbox::Sandbox::with_tables(&ddl).unwrap();
        sb.load(&schema, &suite).unwrap();
        sums_never_open(sb.run(&schema, &suite).unwrap(), &schema, &suite);
    }

    #[test]
    #[ignore = "needs Docker, or PROTON_TEST_PG with a Postgres address"]
    fn a_sum_past_64_bits_never_gives_access_on_postgres() {
        let (schema, suite) = sums();
        let url = std::env::var("PROTON_TEST_PG").ok();
        let ddl = crate::sandbox::loose_ddl(&schema, Dialect::Postgres);
        let mut sb = crate::pg::PgSandbox::new(url.as_deref(), &ddl).unwrap();
        sb.load(&schema, &suite).unwrap();
        sums_never_open(sb.run(&schema, &suite).unwrap(), &schema, &suite);
    }
}

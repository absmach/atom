//! Differential fuzzing: random worlds drawn from the schema, in which every
//! caller asks every action of every record, decided by the evaluator and by
//! the generated SQL. A world is one a database could hold: a record's
//! references stay in its tenant. A difference is a translation bug, given
//! with the seed that draws its world again.

use crate::equivalence::ListDiff;
use anyhow::Result;
use proton_core::cases::{Case, Suite};
use proton_core::eval::{Ent, Grant, Record, Val, World};
use proton_core::policy::{Action, FieldAction};
use proton_core::schema::{self, FieldType, Model, Scalar, Schema, Scope};
use proton_core::sql::Dialect;
use serde::Serialize;
use std::collections::BTreeMap;

/// Records drawn per model, and tenants.
const RECORDS: i64 = 3;
const TENANTS: i64 = 2;
const NOW: i64 = 1_700_000_000;

/// One decision the evaluator and the SQL make differently.
#[derive(Debug, Serialize)]
pub struct Mismatch {
    pub seed: u64,
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub id: i64,
    pub action: String,
    pub evaluator: bool,
    pub sql: bool,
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
    pub mismatches: Vec<Mismatch>,
    /// List requests run by both strategies ([`crate::equivalence`]).
    pub lists: usize,
    /// Of those, the ones the strategies run differently.
    pub lists_rewritten: usize,
    /// Of those, the ones that list something.
    pub lists_rewritten_found: usize,
    /// Those whose rows or totals differ.
    pub list_mismatches: Vec<crate::equivalence::ListDiff>,
}

impl Outcome {
    /// Whether nothing differs: no decision, and no list either.
    pub fn passed(&self) -> bool {
        self.mismatches.is_empty() && self.list_mismatches.is_empty()
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> Option<&'a T> {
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

/// The tenant field of a model in a tenant, if any.
fn tenant_field(m: &Model) -> Option<&str> {
    match &m.scope {
        Scope::Tenant { field } => Some(field),
        _ => None,
    }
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
        for id in ids {
            let t = match m.scope {
                Scope::TenantRoot => Some(id),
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
    let mut world = World::default();
    for m in &models {
        for ((model, id), t) in home.iter().filter(|((model, _), _)| model == &m.name) {
            let mut rec = Record::new();
            for f in m
                .fields
                .values()
                .filter(|f| !f.implicit && f.stamp.is_none())
            {
                if Some(f.name.as_str()) == tenant_field(m) {
                    // Some records of a model whose tenant is optional are
                    // outside any tenant.
                    if !(schema.may_be_outside(m) && rng.chance(25)) {
                        rec.insert(f.name.clone(), Val::Int(t.unwrap_or(1)));
                    }
                    continue;
                }
                if f.optional && rng.chance(25) {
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
                    FieldType::Scalar { .. } => Val::Int(*rng.pick(&ints).unwrap_or(&0)),
                    FieldType::Enum { values, .. } => {
                        Val::Str(rng.pick(values).cloned().unwrap_or_default())
                    }
                    FieldType::Ref { target } => match rng.pick(&in_tenant(target, *t)) {
                        Some(id) => Val::Int(*id),
                        None => continue,
                    },
                    FieldType::PrincipalRef => match rng.pick(&principals) {
                        Some(p) => Val::Ent(p.clone()),
                        None => continue,
                    },
                    FieldType::Many { target, .. } => Val::List(
                        in_tenant(target, *t)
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
    for _ in 0..if templates.is_empty() { 0 } else { 6 } {
        let (Some(t), Some(ty), Some(p)) = (
            rng.pick(&templates).cloned(),
            rng.pick(&types).cloned(),
            rng.pick(&principals).cloned(),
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
/// (`Some(None)`: the local container).
pub fn run(schema: &Schema, worlds: usize, seed: u64, pg: Option<Option<&str>>) -> Result<Outcome> {
    let mut out = Outcome::default();
    for w in 0..worlds as u64 {
        let s = seed.wrapping_add(w);
        let suite = suite(schema, s);
        let (results, compared) = match pg {
            None => {
                let mut sb = crate::sandbox::Sandbox::with_tables(&crate::sandbox::loose_ddl(
                    schema,
                    Dialect::Sqlite,
                ))?;
                sb.load(schema, &suite)?;
                let results = sb.run(schema, &suite)?;
                (
                    results,
                    crate::equivalence::differences(&mut sb, schema, &suite)?,
                )
            }
            Some(url) => {
                let mut sb = crate::pg::PgSandbox::new(
                    url,
                    &crate::sandbox::loose_ddl(schema, Dialect::Postgres),
                )?;
                sb.load(schema, &suite)?;
                let results = sb.run(schema, &suite)?;
                (
                    results,
                    crate::equivalence::differences(&mut sb, schema, &suite)?,
                )
            }
        };
        out.lists += compared.requests;
        out.lists_rewritten += compared.rewritten;
        out.lists_rewritten_found += compared.rewritten_found;
        out.list_mismatches.extend(
            compared
                .differ
                .into_iter()
                .map(|d| ListDiff { seed: s, ..d }),
        );
        out.worlds += 1;
        out.decisions += results.len();
        out.allowed += results.iter().filter(|r| r.eval_allowed).count();
        for r in results
            .into_iter()
            .filter(|r| r.sql_allowed != r.eval_allowed)
        {
            let c = &suite.cases[r.index];
            out.mismatches.push(Mismatch {
                seed: s,
                caller: c.caller.clone(),
                tenant: c.tenant,
                model: c.model.clone(),
                id: c.id,
                action: proton_core::smt::target_label(&proton_core::cases::target(c)),
                evaluator: r.eval_allowed,
                sql: r.sql_allowed,
                query: r.sql,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list that differs fails a run as a decision does.
    #[test]
    fn a_list_difference_fails_the_run() {
        let mut out = Outcome::default();
        assert!(out.passed());
        out.list_mismatches.push(ListDiff {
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
            let out = super::run(&schema, 2, 7, None).unwrap();
            assert!(out.allowed > 0, "{app}: no world allows anything");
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
        let out = super::run(&teams(), 20, 0, None).unwrap();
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

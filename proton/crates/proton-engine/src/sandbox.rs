//! Database sandboxes: load the generated tables and the test fixtures, and
//! run the generated filters, so SQL decisions can be compared with the
//! evaluator. SQLite runs in memory; Postgres is in `pg.rs`.

use anyhow::{Context, Result};
use proton_core::cases::{self, Suite};
use proton_core::eval::{Ent, Request, Val};
use proton_core::policy::{Action, FieldAction, Target};
use proton_core::schema::{FieldType, Runtime, Scalar, Schema, Scope};
use proton_core::sql::{self, ident, kind_column, Dialect};
use proton_core::verify::Finding;
use rusqlite::types::Value as Sq;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// A value of a fixture row or a query parameter, in either dialect.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Null,
    Int(i64),
    Text(String),
    Bool(bool),
}

/// One row to insert.
pub struct Insert {
    pub table: String,
    pub cols: Vec<String>,
    pub vals: Vec<V>,
}

/// One test case as a query: does the generated filter let the caller reach
/// the record? Parameters are named (`:caller`), as the filters write them.
pub struct Probe {
    pub index: usize,
    pub query: String,
    pub params: Vec<(String, V)>,
    /// The caller is not a member of the record's tenant, so no query runs:
    /// the request is refused before SQL.
    pub refused: bool,
    pub eval_allowed: bool,
    pub expect: bool,
}

/// A list query checked against the evaluator: for one caller in one
/// tenant, the records of a model it lists, and whether every hidden field
/// came back NULL.
#[derive(Serialize)]
pub struct ListCheck {
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub expected: Vec<i64>,
    pub listed: Vec<i64>,
    /// Fields that came back where the evaluator hides them, as `id.field`.
    pub leaked: Vec<String>,
    pub passed: bool,
    pub sql: String,
    /// The words searched, for a `[[list]]` case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
}

#[derive(Serialize)]
pub struct SqlCase {
    pub index: usize,
    pub sql_allowed: bool,
    pub eval_allowed: bool,
    pub expect: bool,
    pub sql: String,
}

/// A link two records have through a join model: the model, and the id in each
/// of its two columns.
type Link<'a> = (&'a str, BTreeMap<&'a str, i64>);

/// The links the fixtures give as records of the join model itself.
fn recorded_links<'a>(schema: &'a Schema, suite: &Suite) -> BTreeSet<Link<'a>> {
    schema
        .models
        .values()
        .flat_map(|m| m.fields.values())
        .filter_map(|f| match &f.ty {
            FieldType::Many {
                through,
                self_column,
                target_column,
                ..
            } => Some((through, self_column, target_column)),
            _ => None,
        })
        .flat_map(|(through, own, other)| {
            let join = &schema.models[through];
            let end = move |rec: &proton_core::eval::Record, column: &'a str| {
                let f = join.fields.values().find(|f| f.column == column)?;
                match rec.get(&f.name)? {
                    Val::Int(id) => Some((column, *id)),
                    Val::Ent(e) => Some((column, e.id)),
                    _ => None,
                }
            };
            let recs = suite.world.records.get(through);
            recs.into_iter()
                .flat_map(|r| r.values())
                .filter_map(move |rec| {
                    let ends = [end(rec, own)?, end(rec, other)?];
                    Some((through.as_str(), BTreeMap::from(ends)))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The test fixtures as rows: every record, then the join rows of its lists.
pub fn inserts(schema: &Schema, suite: &Suite) -> Result<Vec<Insert>> {
    let mut rows = Vec::new();
    let mut joins: Vec<Insert> = Vec::new();
    // A link is one row, though two sets and a record of the join model may
    // each say it.
    let mut linked = recorded_links(schema, suite);
    // On Atom every caller is registered with its kind first: memberships
    // and grants point at callers whose own tables may come later.
    if schema.runtime == Runtime::Atom {
        for m in schema.models.values() {
            let (Some(kind), Some(recs)) = (&m.principal, suite.world.records.get(&m.name)) else {
                continue;
            };
            for id in recs.keys() {
                rows.push(Insert {
                    table: "principals".into(),
                    cols: vec!["id".to_string(), ident("kind")],
                    vals: vec![V::Int(*id), V::Text(kind.as_str().into())],
                });
            }
        }
    }
    for m in sql::table_order(schema) {
        let Some(recs) = suite.world.records.get(&m.name) else {
            continue;
        };
        for (id, rec) in recs {
            let mut cols = vec!["id".to_string()];
            let mut vals = vec![V::Int(*id)];
            for f in m.fields.values() {
                match (&f.ty, rec.get(&f.name)) {
                    (
                        FieldType::Many {
                            through,
                            self_column,
                            target_column,
                            ..
                        },
                        Some(Val::List(items)),
                    ) => {
                        for e in items {
                            let tm = &schema.models[through];
                            let ends = BTreeMap::from([
                                (self_column.as_str(), *id),
                                (target_column.as_str(), e.id),
                            ]);
                            if !linked.insert((through.as_str(), ends)) {
                                continue;
                            }
                            let mut jc = vec![ident(self_column), ident(target_column)];
                            let mut jv = vec![V::Int(*id), V::Int(e.id)];
                            if let Scope::Tenant { field } = &tm.scope {
                                // The tenant of the owner, or of the record
                                // it holds (a global user in a team).
                                let own = match &m.scope {
                                    Scope::Tenant { field: own } => match rec.get(own) {
                                        Some(Val::Int(t)) => Some(*t),
                                        _ => None,
                                    },
                                    _ => None,
                                };
                                if let Some(t) = own.or_else(|| tenant_of(schema, &suite.world, e))
                                {
                                    jc.push(ident(&tm.fields[field].column));
                                    jv.push(V::Int(t));
                                }
                            }
                            joins.push(Insert {
                                table: tm.table.clone(),
                                cols: jc,
                                vals: jv,
                            });
                        }
                    }
                    (FieldType::Many { .. }, _) => {}
                    (FieldType::PrincipalRef, Some(Val::Ent(e))) => {
                        let kind = schema
                            .models
                            .get(&e.model)
                            .and_then(|m| m.principal.as_ref())
                            .map_or("user", |k| k.as_str());
                        cols.push(ident(&kind_column(&f.column)));
                        vals.push(V::Text(kind.into()));
                        cols.push(ident(&f.column));
                        vals.push(V::Int(e.id));
                    }
                    (FieldType::Roles, Some(Val::Roles(rs))) => {
                        cols.push(ident(&f.column));
                        vals.push(V::Text(serde_json::to_string(rs)?));
                    }
                    (_, Some(v)) => {
                        cols.push(ident(&f.column));
                        vals.push(match v {
                            Val::Bool(b) => V::Bool(*b),
                            Val::Int(i) => V::Int(*i),
                            Val::Str(s) => V::Text(s.clone()),
                            Val::Ent(e) => V::Int(e.id),
                            _ => V::Null,
                        });
                    }
                    (_, None) if !f.optional && f.default.is_none() => {
                        // Fill required columns the fixture leaves out.
                        cols.push(ident(&f.column));
                        vals.push(placeholder(&f.ty, *id));
                        if matches!(f.ty, FieldType::PrincipalRef) {
                            cols.push(ident(&kind_column(&f.column)));
                            vals.push(V::Text("user".into()));
                        }
                    }
                    _ => {}
                }
            }
            rows.push(Insert {
                table: m.table.clone(),
                cols,
                vals,
            });
        }
    }
    // Their ids come after those of the join models' own records.
    let last = schema
        .models
        .values()
        .filter_map(|m| suite.world.records.get(&m.name)?.keys().max())
        .max()
        .map_or(0, |id| *id);
    for (i, mut j) in joins.into_iter().enumerate() {
        j.cols.insert(0, "id".into());
        j.vals.insert(0, V::Int(last + i as i64 + 1));
        rows.push(j);
    }
    // Grants, each in the tenant of what it points at.
    if let Some(gm) = schema.models.get(proton_core::schema::GRANT) {
        for (i, g) in suite.world.grants.iter().enumerate() {
            // To a caller, or to a group of callers.
            let (who, whom) = match schema
                .models
                .get(&g.principal.model)
                .and_then(|m| m.principal.as_ref())
            {
                Some(kind) => (
                    ["principal_kind", "principal_id"],
                    V::Text(kind.as_str().into()),
                ),
                None => (
                    ["group_type", "group_id"],
                    V::Text(g.principal.model.clone()),
                ),
            };
            rows.push(Insert {
                table: gm.table.clone(),
                cols: [
                    "id",
                    "tenant_id",
                    "grant",
                    "role_id",
                    who[0],
                    who[1],
                    "resource_type",
                    "resource_id",
                    "expires_at",
                ]
                .map(|c| if c == "id" { c.to_string() } else { ident(c) })
                .to_vec(),
                vals: vec![
                    V::Int(i as i64 + 1),
                    tenant_of(schema, &suite.world, &g.resource).map_or(V::Null, V::Int),
                    g.grant.clone().map_or(V::Null, V::Text),
                    g.role.map_or(V::Null, V::Int),
                    whom,
                    V::Int(g.principal.id),
                    V::Text(g.resource.model.clone()),
                    V::Int(g.resource.id),
                    g.expires.map_or(V::Null, V::Int),
                ],
            });
        }
    }
    Ok(rows)
}

/// The tenant a record is in, following what holds it there.
fn tenant_of(
    schema: &Schema,
    world: &proton_core::eval::World,
    e: &proton_core::eval::Ent,
) -> Option<i64> {
    let mut cur = e.clone();
    for _ in 0..8 {
        if schema.tenant.as_deref() == Some(cur.model.as_str()) {
            return Some(cur.id);
        }
        let m = schema.models.get(&cur.model)?;
        let field = schema.tenant_field(m)?;
        let FieldType::Ref { target } = &m.fields[field].ty else {
            return None;
        };
        let Val::Int(id) = world.get(&cur)?.get(field)? else {
            return None;
        };
        cur = proton_core::eval::Ent {
            model: target.clone(),
            id: *id,
        };
    }
    None
}

/// Every test case as a query in dialect `d`, with its parameters.
pub fn probes(schema: &Schema, suite: &Suite, d: Dialect) -> Vec<Probe> {
    let mut out = Vec::new();
    for (i, c) in suite.cases.iter().enumerate() {
        let req =
            cases::request(schema, &suite.world, &c.caller, c.tenant, suite.now).map(|r| Request {
                platform_roles: c.platform_roles.iter().cloned().collect(),
                context: c.context.clone(),
                ..r
            });
        let (query, params, refused) = probe(
            schema,
            req.as_ref(),
            &c.model,
            c.id,
            &cases::target(c),
            c.tenant,
            suite.now,
            d,
        );
        out.push(Probe {
            index: i,
            query,
            params,
            refused,
            eval_allowed: cases::decide(schema, suite, c).allowed,
            expect: c.expect,
        });
    }
    out
}

/// The query asking whether `req` (none: an unknown caller) may do `target`
/// on record `id` of `model`, its parameters, and whether the request is
/// refused before SQL: outside the record's tenant, as neither a member nor
/// a holder of a platform role a rule names.
#[allow(clippy::too_many_arguments)]
fn probe(
    schema: &Schema,
    req: Option<&Request>,
    model: &str,
    id: i64,
    target: &Target,
    tenant: Option<i64>,
    now: i64,
    d: Dialect,
) -> (String, Vec<(String, V)>, bool) {
    let m = &schema.models[model];
    let mut roles: BTreeSet<String> = req
        .map(|r| schema.role_closure(&r.roles.iter().cloned().collect::<Vec<_>>()))
        .unwrap_or_default();
    // Platform roles and request attributes fold in with the roles.
    if let Some(r) = req {
        roles.extend(
            r.platform_roles
                .iter()
                .map(|p| proton_core::policy::platform_key(p)),
        );
        roles.extend(
            r.context
                .iter()
                .map(|(k, v)| proton_core::policy::context_key(k, v)),
        );
    }
    let filter = sql::filter(schema, model, target, Some(&roles), d);
    let query = format!(
        "SELECT EXISTS (SELECT 1 FROM {} t WHERE t.id = :id AND {filter})",
        ident(&m.table)
    );
    // With no tenant there is none to be a member of: the guard lets the
    // request reach only records outside any tenant.
    let admitted = req.is_some_and(|r| {
        tenant.is_none()
            || r.member
            || schema
                .platform_roles()
                .iter()
                .any(|p| r.platform_roles.contains(p))
    });
    let (kind, caller) = match req {
        Some(r) => (
            schema
                .models
                .get(&r.caller.model)
                .and_then(|m| m.principal.as_ref())
                .map_or("user", |k| k.as_str()),
            r.caller.id,
        ),
        None => ("user", -1),
    };
    let params = param_names(&query)
        .into_iter()
        .map(|n| {
            let v = match n.as_str() {
                "id" => V::Int(id),
                "caller" => V::Int(caller),
                "caller_kind" => V::Text(kind.into()),
                "tenant" => tenant.map_or(V::Null, V::Int),
                "now" => V::Int(now),
                n => match proton_core::clock::Part::of_param(n) {
                    Some(p) => V::Int(req.map_or_else(Default::default, |r| r.clock).get(p)),
                    None => V::Null,
                },
            };
            (n, v)
        })
        .collect();
    (query, params, m.scope != Scope::Global && !admitted)
}

/// The model's tables in dialect `d` with their columns and none of their
/// constraints (see [`Sandbox::loose`]).
pub fn loose_ddl(schema: &Schema, d: Dialect) -> String {
    let mut ddl = String::new();
    for t in sql::tables(schema, d)
        .into_iter()
        .chain(sql::external_tables(schema, d))
    {
        let cols: Vec<String> = t
            .columns
            .iter()
            .map(|(_, def)| {
                let mut w = def.split_whitespace();
                let (name, ty) = (w.next().unwrap_or_default(), w.next().unwrap_or_default());
                if def.contains("PRIMARY KEY") {
                    format!("{name} {ty} PRIMARY KEY")
                } else {
                    format!("{name} {ty}")
                }
            })
            .collect();
        ddl.push_str(&format!(
            "CREATE TABLE {} ({});\n",
            ident(&t.name),
            cols.join(", ")
        ));
    }
    if let Some(view) = sql::principal_view(schema, d) {
        ddl.push_str(&view);
    }
    ddl
}

/// Replay every example the solver gave through the generated SQL: each
/// step asked of the evaluator and Cedar is asked of SQLite too, on the
/// example's records loaded as they are. A step against an older schema
/// (`diff`) is left out, and one about a record before it is made, which no
/// table has.
pub fn replay(schema: &Schema, findings: &mut [Finding]) -> Result<()> {
    // Its tables are made once; what an example puts in them is taken back.
    let sb = Sandbox::loose(schema)?;
    for f in findings {
        let Some(cx) = &mut f.counterexample else {
            continue;
        };
        let mut agrees = None;
        for s in cx.steps.iter_mut().filter(|s| !s.schema_old && !s.made) {
            let world = match (&cx.decoded.after, s.after) {
                (Some(after), true) => after,
                _ => &cx.decoded.world,
            };
            let req = if s.subset {
                &cx.decoded.req2
            } else {
                &cx.decoded.req
            };
            let example = sb.conn.unchecked_transaction()?;
            sb.load(
                schema,
                &Suite {
                    now: req.now,
                    world: world.clone(),
                    cases: Vec::new(),
                    lists: Vec::new(),
                },
            )?;
            let allowed = sb.allows(schema, req, &s.record, &s.target)?;
            example.rollback()?;
            s.sql = Some(allowed);
            agrees = Some(agrees.unwrap_or(true) && allowed == s.expected);
        }
        cx.sql_agrees = agrees;
    }
    Ok(())
}

/// The named parameters of a query (`:caller`), in order of first use,
/// outside string literals and quoted names.
pub fn param_names(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    map_params(q, |n| {
        if !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
        None
    });
    out
}

/// Rewrite the named parameters of a query: `f` gets each name and returns
/// its replacement, or `None` to keep it. String literals and quoted names
/// are left alone, and so are casts (`x::text`).
pub fn map_params(q: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let b = q.as_bytes();
    let mut out = String::with_capacity(q.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            quote @ (b'\'' | b'"') => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != quote {
                    i += 1;
                }
                i = (i + 1).min(b.len());
                out.push_str(&q[start..i]);
                continue;
            }
            b':' if i + 1 < b.len()
                && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_')
                && (i == 0 || b[i - 1] != b':') =>
            {
                let start = i + 1;
                let mut j = start;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                match f(&q[start..j]) {
                    Some(r) => out.push_str(&r),
                    None => out.push_str(&q[i..j]),
                }
                i = j;
                continue;
            }
            _ => {}
        }
        // Copy one character (UTF-8 safe).
        let ch = q[i..].chars().next().expect("in bounds");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Whether `sql` names the parameter `name` (`:caller`), as a whole name:
/// `:caller_kind` does not name `:caller`.
pub(crate) fn uses(sql: &str, name: &str) -> bool {
    sql.match_indices(name).any(|(i, _)| {
        !sql[i + name.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// SQLite in memory.
pub struct Sandbox {
    pub conn: Connection,
}

fn sq(v: &V) -> Sq {
    match v {
        V::Null => Sq::Null,
        V::Int(i) => Sq::Integer(*i),
        V::Text(s) => Sq::Text(s.clone()),
        V::Bool(b) => Sq::Integer(i64::from(*b)),
    }
}

impl Sandbox {
    pub fn new(schema: &Schema) -> Result<Sandbox> {
        Self::with_tables(
            &(sql::ddl(schema, Dialect::Sqlite) + &sql::external_ddl(schema, Dialect::Sqlite)),
        )
    }

    /// The model's tables with their columns and none of their constraints,
    /// for records that name only the fields the rules read, as a solver's
    /// example does: a field it leaves out is NULL, as the evaluator reads
    /// it.
    pub fn loose(schema: &Schema) -> Result<Sandbox> {
        Self::with_tables(&loose_ddl(schema, Dialect::Sqlite))
    }

    /// Whether the generated SQL lets `req` do `target` on `rec`.
    pub fn allows(
        &self,
        schema: &Schema,
        req: &Request,
        rec: &Ent,
        target: &Target,
    ) -> Result<bool> {
        let (query, params, refused) = probe(
            schema,
            Some(req),
            &rec.model,
            rec.id,
            target,
            req.tenant,
            req.now,
            Dialect::Sqlite,
        );
        if refused {
            return Ok(false);
        }
        self.exists(&query, &params)
    }

    fn exists(&self, query: &str, params: &[(String, V)]) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare(query)
            .with_context(|| format!("preparing\n{query}"))?;
        let params: Vec<(String, Sq)> = params
            .iter()
            .map(|(n, v)| (format!(":{n}"), sq(v)))
            .collect();
        let refs: Vec<(&str, &dyn rusqlite::ToSql)> = params
            .iter()
            .map(|(n, v)| (n.as_str(), v as &dyn rusqlite::ToSql))
            .collect();
        Ok(stmt.query_row(refs.as_slice(), |r| r.get::<_, i64>(0))? == 1)
    }

    /// A sandbox whose tables come from `ddl`, such as the migration files.
    pub fn with_tables(ddl: &str) -> Result<Sandbox> {
        let conn = Connection::open_in_memory()?;
        add_regexp(&conn)?;
        conn.execute_batch(ddl).context("creating tables")?;
        Ok(Sandbox { conn })
    }

    pub fn load(&self, schema: &Schema, suite: &Suite) -> Result<()> {
        for r in inserts(schema, suite)? {
            let ph: Vec<String> = (1..=r.cols.len()).map(|i| format!("?{i}")).collect();
            self.conn
                .execute(
                    &format!(
                        "INSERT INTO {} ({}) VALUES ({})",
                        ident(&r.table),
                        r.cols.join(", "),
                        ph.join(", ")
                    ),
                    rusqlite::params_from_iter(r.vals.iter().map(sq)),
                )
                .with_context(|| format!("inserting into {}", r.table))?;
        }
        Ok(())
    }

    /// Run every case through the generated SQL.
    pub fn run(&self, schema: &Schema, suite: &Suite) -> Result<Vec<SqlCase>> {
        let mut out = Vec::new();
        for p in probes(schema, suite, Dialect::Sqlite) {
            let allowed = !p.refused && self.exists(&p.query, &p.params)?;
            out.push(SqlCase {
                index: p.index,
                sql_allowed: allowed,
                eval_allowed: p.eval_allowed,
                expect: p.expect,
                sql: p.query,
            });
        }
        Ok(out)
    }

    /// List every model for each caller and tenant of the cases, and compare
    /// with the evaluator: the same records, and NULL for every field the
    /// caller may not read. Callers outside a tenant are refused before SQL,
    /// so they are not listed there.
    pub fn lists(&self, schema: &Schema, suite: &Suite) -> Result<Vec<ListCheck>> {
        // Materialized models list from their access tables: build them.
        let script = proton_core::materialize::script(schema, Dialect::Sqlite);
        if !script.is_empty() {
            self.conn
                .execute_batch(&script)
                .context("building the access tables")?;
        }
        let mut who: Vec<(String, Option<i64>)> = suite
            .cases
            .iter()
            .map(|c| (c.caller.clone(), c.tenant))
            .collect();
        who.sort();
        who.dedup();
        let mut out = Vec::new();
        for (caller, tenant) in who {
            let Some(req) = cases::request(schema, &suite.world, &caller, tenant, suite.now) else {
                continue;
            };
            let roles = schema.role_closure(&req.roles.iter().cloned().collect::<Vec<_>>());
            let ev = proton_core::eval::Evaluator::new(schema, &suite.world, &req);
            for m in schema
                .models
                .values()
                .filter(|m| !m.join && suite.world.records.contains_key(&m.name))
            {
                if m.scope != Scope::Global && !req.member {
                    continue;
                }
                let q = proton_core::list::ListQuery {
                    model: m.name.clone(),
                    limit: Some(proton_core::list::MAX_LIMIT),
                    ..Default::default()
                };
                let l = proton_core::list::list(schema, &q, Some(&roles), Dialect::Sqlite)
                    .map_err(anyhow::Error::msg)?;
                let masked: Vec<(usize, &str)> = l
                    .columns
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.masked)
                    .map(|(i, c)| (i, c.field.as_str()))
                    .collect();
                let mut listed = Vec::new();
                let mut leaked = Vec::new();
                for r in self.listed(schema, &l, &req, suite.now)? {
                    let Sq::Integer(id) = r[0] else { continue };
                    listed.push(id);
                    for (i, f) in &masked {
                        let hidden = !ev.decide_field(&m.name, f, FieldAction::Read, id).allowed;
                        if hidden && !matches!(r[*i], Sq::Null) {
                            leaked.push(format!("{id}.{f}"));
                        }
                    }
                }
                let expected: Vec<i64> = suite.world.records[&m.name]
                    .keys()
                    .copied()
                    .filter(|id| ev.decide(&m.name, Action::Read, *id).allowed)
                    .collect();
                listed.sort();
                out.push(ListCheck {
                    passed: listed == expected && leaked.is_empty(),
                    caller: caller.clone(),
                    tenant,
                    model: m.name.clone(),
                    expected,
                    listed,
                    leaked,
                    sql: l.sql,
                    search: None,
                });
            }
        }
        Ok(out)
    }

    /// Run each `[[list]]` case's list query, searching as it says, and
    /// compare what it finds with what the case expects.
    pub fn list_cases(&self, schema: &Schema, suite: &Suite) -> Result<Vec<ListCheck>> {
        let mut out = Vec::new();
        for c in &suite.lists {
            let (req, l) =
                cases::list_query(schema, suite, c, Dialect::Sqlite).map_err(anyhow::Error::msg)?;
            let mut listed: Vec<i64> = self
                .listed(schema, &l, &req, suite.now)?
                .iter()
                .filter_map(|r| match r[0] {
                    Sq::Integer(id) => Some(id),
                    _ => None,
                })
                .collect();
            listed.sort();
            let mut expected = c.expect.clone();
            expected.sort();
            out.push(ListCheck {
                passed: listed == expected,
                caller: c.caller.clone(),
                tenant: c.tenant,
                model: c.model.clone(),
                expected,
                listed,
                leaked: Vec::new(),
                sql: l.sql,
                search: c.search.clone(),
            });
        }
        Ok(out)
    }

    /// The rows list query `l` gives `req`'s caller.
    fn listed(
        &self,
        schema: &Schema,
        l: &proton_core::list::ListSql,
        req: &Request,
        now: i64,
    ) -> Result<Vec<Vec<Sq>>> {
        use proton_core::list::Value;
        let kind = schema
            .models
            .get(&req.caller.model)
            .and_then(|m| m.principal.as_ref())
            .map_or("user", |k| k.as_str());
        let mut stmt = self
            .conn
            .prepare(&l.sql)
            .with_context(|| format!("preparing\n{}", l.sql))?;
        let mut params: Vec<(String, Sq)> = vec![
            (":caller".into(), Sq::Integer(req.caller.id)),
            (":caller_kind".into(), Sq::Text(kind.into())),
            (":tenant".into(), req.tenant.map_or(Sq::Null, Sq::Integer)),
            (":now".into(), Sq::Integer(now)),
        ];
        params.extend(
            req.clock
                .params()
                .map(|(n, v)| (format!(":{n}"), Sq::Integer(v))),
        );
        params.extend(l.params.iter().map(|(n, v)| {
            let v = match v {
                Value::Bool(b) => Sq::Integer(i64::from(*b)),
                Value::Int(i) => Sq::Integer(*i),
                Value::Text(t) => Sq::Text(t.clone()),
            };
            (format!(":{n}"), v)
        }));
        params.retain(|(n, _)| uses(&l.sql, n));
        let refs: Vec<(&str, &dyn rusqlite::ToSql)> = params
            .iter()
            .map(|(n, v)| (n.as_str(), v as &dyn rusqlite::ToSql))
            .collect();
        let width = stmt.column_count();
        let rows = stmt.query_map(refs.as_slice(), |r| {
            (0..width).map(|i| r.get::<_, Sq>(i)).collect()
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<Vec<Sq>>>>()?)
    }

    /// Run any read-only query, returning column names and rows as strings.
    pub fn query(&self, q: &str) -> Result<(Vec<String>, Vec<Vec<String>>)> {
        let mut stmt = self.conn.prepare(q)?;
        let cols: Vec<String> = stmt
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let n = cols.len();
        let rows = stmt
            .query_map([], |r| {
                (0..n)
                    .map(|i| {
                        Ok(match r.get::<_, Sq>(i)? {
                            Sq::Null => "NULL".to_string(),
                            Sq::Integer(i) => i.to_string(),
                            Sq::Real(f) => f.to_string(),
                            Sq::Text(s) => s,
                            Sq::Blob(b) => format!("<{} bytes>", b.len()),
                        })
                    })
                    .collect::<rusqlite::Result<Vec<String>>>()
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((cols, rows))
    }
}

fn placeholder(ty: &FieldType, id: i64) -> V {
    match ty {
        FieldType::Enum { values, .. } => V::Text(values[0].clone()),
        FieldType::Scalar {
            scalar: Scalar::Text | Scalar::Json,
        } => V::Text(format!("fixture-{id}")),
        FieldType::Scalar {
            scalar: Scalar::Uuid,
        } => V::Text(format!("00000000-0000-0000-0000-{id:012}")),
        FieldType::Scalar {
            scalar: Scalar::Bool,
        } => V::Bool(false),
        FieldType::Roles => V::Text("[]".into()),
        _ => V::Int(0),
    }
}

/// `regexp(pattern, text)`, which SQLite's `REGEXP` calls: the generated
/// tables check `@pattern` fields with it. NULL text matches, as a CHECK on
/// NULL does.
pub(crate) fn add_regexp(conn: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    conn.create_scalar_function(
        "regexp",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let pattern: String = ctx.get(0)?;
            let text: Option<String> = ctx.get(1)?;
            let re = regex::Regex::new(&pattern)
                .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            Ok(text.map(|t| re.is_match(&t)))
        },
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_parameter_is_named_whole() {
        let sql = "WHERE :caller_kind = 'human' AND t.id > :after_id";
        assert!(!super::uses(sql, ":caller"));
        assert!(super::uses(sql, ":caller_kind"));
        assert!(super::uses(sql, ":after_id"));
        assert!(super::uses("t.id = :caller", ":caller"));
    }

    use super::*;

    #[test]
    fn sqlite_checks_patterns() {
        let sb = Sandbox::with_tables(
            r#"CREATE TABLE shop (slug TEXT CHECK (slug REGEXP '^[a-z-]+$'));"#,
        )
        .unwrap();
        assert!(sb
            .conn
            .execute("INSERT INTO shop VALUES ('studio-mia')", [])
            .is_ok());
        assert!(
            sb.conn
                .execute("INSERT INTO shop VALUES (NULL)", [])
                .is_ok(),
            "NULL passes, as in a CHECK"
        );
        assert!(sb
            .conn
            .execute("INSERT INTO shop VALUES ('Studio Mia')", [])
            .is_err());
    }

    /// Every example the solver gives for the projects app (proofs and the
    /// counterexamples of its deliberate mistakes alike) is decided the same
    /// by the generated SQL as by the solver.
    #[test]
    fn every_solver_example_replays_alike_through_sql() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let p = proton_core::project::load(&dir).unwrap();
        let schema = p.schema.unwrap();
        let z3 = proton_z3::Z3::default();
        let v = proton_core::verify::Verifier::new(&schema, &z3);
        let mut findings = v.builtins();
        findings.extend(v.properties(&p.props));
        replay(&schema, &mut findings).unwrap();
        let replayed: Vec<bool> = findings
            .iter()
            .filter_map(|f| f.counterexample.as_ref()?.sql_agrees)
            .collect();
        assert!(replayed.len() >= 10, "{} examples replayed", replayed.len());
        assert!(replayed.iter().all(|a| *a), "SQL disagrees on an example");
    }

    /// A sensor signs in, so a ticket's sensor is checked as a person is. Moving
    /// the ticket to a sensor the writer holds a grant on keeps their access. No
    /// rule reads the sensor, so the example has to invent where it moved.
    #[test]
    fn a_grant_on_where_a_record_moves_is_in_the_example() {
        let source = |name: &str, text: &str| proton_core::schema::Source {
            name: name.into(),
            text: text.into(),
        };
        let models = r#"
            @tenant entity Shop { name: String, staff: Role };
            @principal entity Sensor { shop: Shop, name: String };
            entity Ticket in [Shop, Sensor] { shop: Shop, sensor: Sensor, title: String };
            "#;
        let rules = r#"
            permit (principal, action in [Action::"read", Action::"update"], resource is Ticket)
            when { principal in resource.shop.staff };
            @grant("helper")
            permit (principal in ?principal, action == Action::"read", resource is Ticket in ?resource);
            "#;
        let schema = proton_core::schema::compile(&[
            source("t.cedarschema", models),
            source("t.cedar", rules),
        ])
        .schema
        .unwrap();
        let z3 = proton_z3::Z3::default();
        let mut fs = proton_core::verify::Verifier::new(&schema, &z3).builtins();
        replay(&schema, &mut fs).unwrap();
        let f = fs
            .iter()
            .find(|f| f.id == "builtin.no_self_grant.Ticket.sensor.read")
            .expect("the property is checked");
        let cx = f.counterexample.as_ref().expect("a counterexample");
        let after = cx.decoded.after.as_ref().expect("the records after");
        assert_eq!(after.grants[0].resource.model, "Sensor");
        assert!(cx.replay_agrees && cx.cedar_agrees, "{:?}", cx.steps);
        assert_eq!(cx.sql_agrees, Some(true), "{:?}", cx.steps);
    }

    /// The projects example with Project and Task materialized.
    fn materialized() -> (Schema, Suite) {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let dir = std::env::temp_dir().join(format!("proton-materialize-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        for f in [
            "schema/access.cedar",
            "access.props.cedar",
            "access.tests.toml",
        ] {
            std::fs::copy(src.join(f), dir.join(f)).unwrap();
        }
        let schema = std::fs::read_to_string(src.join("schema/app.cedarschema")).unwrap();
        let schema = schema
            .replace("entity Project in", "@materialize\nentity Project in")
            .replace("entity Task {", "@materialize\nentity Task {");
        std::fs::write(dir.join("schema/app.cedarschema"), schema).unwrap();
        let p = proton_core::project::load(&dir).unwrap();
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        let _ = std::fs::remove_dir_all(&dir);
        (p.schema.unwrap(), p.suite.unwrap())
    }

    /// Deleting a project hides it, and what follows from it stays: its owner
    /// reads its tasks still, and not its notes, whose rule asks. The mark is
    /// one column, which only a deletion sets.
    #[test]
    fn a_rule_can_ask_whether_the_parent_is_deleted() {
        use proton_core::contract::{AccessContext, Caller};
        use proton_core::eval::Val;
        use proton_core::list::Value;
        use proton_core::write::{create_plan, delete_plan, update_plan, Values};
        let of = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            of(
                "schema/app.cedarschema",
                r#"@tenant entity Org { name: String, admin: Role };
                   entity User;
                   @soft_delete("deletedAt") entity Project in [Org] { org: Org, owner: User, deletedAt?: Long };
                   entity Task in [Project] { org: Org, project: Project };
                   entity Note in [Project] { org: Org, project: Project };"#,
            ),
            of(
                "schema/app.cedar",
                r#"permit (principal, action, resource is Project) when { resource.owner == principal };
                   permit (principal, action == Action::"read", resource is Task)
                   when { resource.project.owner == principal };
                   permit (principal, action == Action::"read", resource is Note)
                   when { resource.project.owner == principal && !(resource.project has deletedAt) };"#,
            ),
        ];
        let c = proton_core::schema::compile(&sources);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let mut on_atom = sources.clone();
        for s in &mut on_atom {
            // Atom has its people already.
            s.text = s
                .text
                .replace("entity User;", "")
                .replace(": User", ": Human");
        }
        let on_atom = proton_core::schema::compile_for(&on_atom, proton_core::Runtime::Atom);
        for schema in [&schema, &on_atom.schema.unwrap()] {
            let ddl = sql::ddl(schema, Dialect::Sqlite);
            let table = &ddl[ddl.find("CREATE TABLE \"project\"").unwrap()..];
            let table = &table[..table.find(";").unwrap()];
            assert!(table.contains(r#""deletedAt" INTEGER"#), "{table}");
            assert_eq!(table.matches("deletedAt").count(), 1, "{table}");
        }

        let ent = |model: &str, id: i64| Ent {
            model: model.into(),
            id,
        };
        let ctx = AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(7),
            },
            tenant: Some(Value::Int(1)),
            member: true,
            roles: Default::default(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 50,
            clock: Default::default(),
            platform_roles: Default::default(),
            context: Default::default(),
        };
        let mut world = proton_core::eval::World::default();
        world.insert("Org", 1, Default::default());
        world.insert("User", 7, Default::default());
        let project = [
            ("org".to_string(), Val::Int(1)),
            ("owner".to_string(), Val::Int(7)),
        ];
        world.insert("Project", 2, project.into());
        for model in ["Task", "Note"] {
            let rec = [
                ("org".to_string(), Val::Int(1)),
                ("project".to_string(), Val::Int(2)),
            ];
            world.insert(model, 3, rec.into());
        }
        let req = Request {
            caller: ent("User", 7),
            tenant: Some(1),
            roles: Default::default(),
            member: true,
            now: 50,
            clock: Default::default(),
            platform_roles: Default::default(),
            context: Default::default(),
        };
        let engine = proton_core::cedar::Engine::new(&schema).unwrap();
        let sb = Sandbox::loose(&schema).unwrap();
        let mut suite = Suite {
            now: 50,
            world,
            cases: Vec::new(),
            lists: Vec::new(),
        };
        sb.load(&schema, &suite).unwrap();
        let read = Target::Action(Action::Read);
        let decide = |world: &proton_core::eval::World| {
            [("Project", 2), ("Task", 3), ("Note", 3)].map(|(model, id)| {
                let rec = ent(model, id);
                let by_sql = sb.allows(&schema, &req, &rec, &read).unwrap();
                let by_eval = proton_core::eval::Evaluator::new(&schema, world, &req)
                    .decide(model, Action::Read, id)
                    .allowed;
                let by_cedar = engine.on(&schema, world).decide(&req, &rec, &read).allowed;
                assert_eq!((by_eval, by_cedar), (by_sql, by_sql), "{model}");
                by_sql
            })
        };
        assert_eq!(decide(&suite.world), [true, true, true]);

        let run = |plan: &proton_core::contract::Plan| {
            let params = plan.binds.iter().map(|b| match &b.value {
                Some(Value::Int(i)) => Sq::Integer(*i),
                Some(Value::Text(t)) => Sq::Text(t.clone()),
                Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                None => Sq::Null,
            });
            let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
            stmt.exists(rusqlite::params_from_iter(params)).unwrap()
        };
        let (id, d) = (Value::Int(2), Dialect::Sqlite);
        assert!(run(
            &delete_plan(&schema, "Project", &id, None, &ctx, d).unwrap()
        ));
        let at: i64 = sb
            .conn
            .query_row("SELECT \"deletedAt\" FROM project", [], |r| r.get(0))
            .unwrap();
        assert_eq!(at, 50, "in Unix seconds, as rules compare it");
        let deleted = suite.world.records.get_mut("Project").unwrap();
        let mark = ("deletedAt".to_string(), Val::Int(50));
        deleted.get_mut(&2).unwrap().extend([mark]);
        assert_eq!(decide(&suite.world), [false, true, false]);

        let values = Values::from([("deletedAt".into(), None)]);
        let says = "Project.deletedAt is set when the record is deleted: leave it out";
        let restore = update_plan(&schema, "Project", &id, &values, None, &ctx, d);
        assert_eq!(restore.unwrap_err(), says);
        let made = create_plan(&schema, "Project", &values, &ctx, d);
        assert_eq!(made.unwrap_err(), says);
    }

    /// Of two who change what they both read, the second is told, if they may
    /// change it at all; and each change counts, one of a set too.
    #[test]
    fn a_write_is_refused_when_the_record_moved_on() {
        use proton_core::contract::{AccessContext, Caller, Plan};
        use proton_core::list::Value;
        use proton_core::write::{
            count_plan, delete_plan, lost_plan, update_plan, Changing, Values,
        };
        let models = r#"entity User;
            entity Note { @revision version: Long, title: String, owner: User, readers: Set<User> };"#;
        let rules = r#"
            permit (principal, action in [Action::"update", Action::"delete"], resource is Note)
            when { resource.owner == principal };
            permit (principal, action == Action::"read", resource is Note);
            permit (principal, action == Action::"read.version", resource is Note)
            when { resource.title != "secret" };"#;
        let source = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            source("schema/app.cedarschema", models),
            source("schema/app.cedar", rules),
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let world = r#"[fixtures]
            User = [{ id = 1 }, { id = 2 }]
            Note = [{ id = 5, title = "a", owner = 1 }]"#;
        let suite = proton_core::cases::parse(&schema, "t", world).unwrap();
        let sb = Sandbox::new(&schema).unwrap();
        sb.load(&schema, &suite).unwrap();
        let ctx = |id: i64| AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(id),
            },
            tenant: None,
            member: false,
            roles: Default::default(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 50,
            clock: Default::default(),
            platform_roles: Default::default(),
            context: Default::default(),
        };
        let run = |plan: Plan| -> Option<Option<i64>> {
            let params = plan.binds.iter().map(|b| match &b.value {
                Some(Value::Int(v)) => Sq::Integer(*v),
                Some(Value::Text(t)) => Sq::Text(t.clone()),
                Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                None => Sq::Null,
            });
            let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
            let mut rows = stmt.query(rusqlite::params_from_iter(params)).unwrap();
            rows.next().unwrap().map(|r| r.get(0).unwrap())
        };
        let (note, d) = (Value::Int(5), Dialect::Sqlite);
        let titled = |t: &str| Values::from([("title".into(), Some(Value::Text(t.into())))]);
        let update = |who: i64, title: &str, read: i64| {
            let plan = update_plan(
                &schema,
                "Note",
                &note,
                &titled(title),
                Some(read),
                &ctx(who),
                d,
            );
            run(plan.unwrap()).is_some()
        };
        let moved = |who: i64, read: i64| {
            let values = titled("b");
            let what = Changing::Fields(&values);
            let plan = lost_plan(&schema, "Note", &note, &what, Some(read), &ctx(who), d);
            run(plan.unwrap().unwrap())
        };
        assert!(update(1, "b", 1), "it is as it was read");
        assert!(!update(1, "c", 1), "it was read before the last write");
        assert_eq!(moved(1, 1), Some(Some(2)));
        assert!(!update(2, "c", 2), "not theirs");
        assert_eq!(moved(2, 1), None, "and they are not told");
        assert_eq!(moved(1, 2), None, "nobody else wrote it");

        let count = |who: i64, read: i64| {
            let plan = count_plan(&schema, "Note", &note, "readers", Some(read), &ctx(who), d);
            run(plan.unwrap().unwrap()).is_some()
        };
        assert!(count(1, 2) && !count(1, 2) && !count(2, 3));
        assert_eq!(moved(1, 2), Some(Some(3)), "a set counts too");
        assert!(update(1, "secret", 3));
        assert_eq!(
            moved(1, 3),
            Some(None),
            "told, without a number they may not read"
        );

        let delete = |read: i64| {
            let plan = delete_plan(&schema, "Note", &note, Some(read), &ctx(1), d).unwrap();
            run(plan).is_some()
        };
        assert!(!delete(3) && delete(4));

        // It is asked for where it is kept, and only there; a client sets none.
        let says = |expected, values: &Values, model: &str| {
            update_plan(&schema, model, &note, values, expected, &ctx(1), d).unwrap_err()
        };
        assert!(says(None, &titled("x"), "Note").contains("send the `version` you read"));
        assert!(says(Some(1), &Values::new(), "User").contains("keeps no revision"));
        let own = Values::from([("version".into(), Some(Value::Int(9)))]);
        assert!(says(Some(4), &own, "Note").contains("counts the writes"));
    }

    /// No plan that Atom sends gives or changes a record of another tenant, or
    /// one of the caller's tenant where the caller is no member: in random
    /// worlds of every shipped app, by callers who hold every role, for every
    /// action. The rules cannot say this, so no proof of them can fail for it.
    #[test]
    fn no_plan_reaches_a_record_of_another_tenant() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        std::thread::scope(|s| {
            for app in [
                "crates/atom-app/project",
                "examples/magistrala",
                "examples/proton-app",
                "examples/first-app",
                "proton/examples/device-fleets",
                "proton/examples/fleet",
                "proton/examples/grants",
                "proton/examples/projects",
                "proton/examples/projects-fixed",
            ] {
                let dir = root.join(app);
                s.spawn(move || {
                    let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
                    let (reached, refused) = isolated(&schema, app);
                    eprintln!("{app}: {reached} plans reached a record, {refused} refused one");
                    assert!(reached > 0 && refused > 0, "{app}: {reached}, {refused}");
                });
            }
        });
    }

    /// Ask every plan about each record of a world, in each tenant. How many
    /// returned a record the request may reach, and how many were asked for
    /// one that it may not and returned nothing.
    fn isolated(schema: &Schema, app: &str) -> (usize, usize) {
        use proton_core::contract::{self, AccessContext, Caller, Plan};
        use proton_core::list::{ListQuery, Value, MAX_LIMIT};
        use proton_core::schema::Scope;
        use proton_core::write::{self, Values};
        let d = Dialect::Sqlite;
        let suite = crate::fuzz::suite(schema, 1);
        let sb = Sandbox::loose(schema).unwrap();
        sb.load(schema, &suite).unwrap();
        // The ids a plan returns, in its first column, and what it changed.
        let run = |plan: &Plan| -> (Vec<i64>, u64) {
            let params = plan.binds.iter().map(|b| match &b.value {
                Some(Value::Int(i)) => Sq::Integer(*i),
                Some(Value::Text(t)) => Sq::Text(t.clone()),
                Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                None => Sq::Null,
            });
            let before = sb.conn.total_changes();
            sb.conn.execute_batch("SAVEPOINT w").unwrap();
            let ids = {
                let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
                let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
                    Ok(match r.get::<_, Sq>(0)? {
                        Sq::Integer(i) => i,
                        _ => -1,
                    })
                });
                rows.unwrap().map(Result::unwrap).collect()
            };
            let changed = sb.conn.total_changes() - before;
            sb.conn.execute_batch("ROLLBACK TO w; RELEASE w").unwrap();
            (ids, changed)
        };
        let models: Vec<&proton_core::schema::Model> = schema
            .models
            .values()
            .filter(|m| m.scope != Scope::Global && !m.join && !m.materialize)
            .filter(|m| suite.world.records.contains_key(&m.name))
            .collect();
        // The tenant a record is in.
        let home = |m: &proton_core::schema::Model, id: i64| match &m.scope {
            Scope::TenantRoot => Some(id),
            Scope::Tenant { field } => match suite.world.records[&m.name][&id].get(field) {
                Some(Val::Int(t)) => Some(*t),
                _ => None,
            },
            Scope::Global => unreachable!("left out"),
        };
        // A record's own values, as a client sends them.
        let values = |m: &proton_core::schema::Model, id: i64| -> Values {
            let given = suite.world.records[&m.name][&id].iter();
            let given = given.filter(|(f, _)| m.fields[*f].stamp.is_none());
            given
                .filter_map(|(f, v)| {
                    let v = match v {
                        Val::Int(i) => Value::Int(*i),
                        Val::Bool(b) => Value::Bool(*b),
                        Val::Str(s) => Value::Text(s.clone()),
                        Val::Ent(e) => {
                            let kind = schema.models[&e.model].principal.as_ref()?;
                            Value::Text(format!("{}:{}", kind.as_str(), e.id))
                        }
                        _ => return None,
                    };
                    Some((f.clone(), Some(v)))
                })
                .collect()
        };
        // The sets of roles that members hold.
        let held: Vec<BTreeSet<String>> = schema
            .models
            .values()
            .filter(|m| m.membership)
            .flat_map(|m| {
                suite
                    .world
                    .records
                    .get(&m.name)
                    .into_iter()
                    .flat_map(|r| r.values())
            })
            .filter_map(|r| match r.get("roles") {
                Some(Val::Roles(roles)) => Some(roles.iter().cloned().collect()),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let platform = schema.platform_roles();
        // A member with every role, one of no tenant's, and one of the platform's.
        let mut standings = vec![(true, BTreeSet::new()), (false, BTreeSet::new())];
        if !platform.is_empty() {
            standings.push((false, platform));
        }
        let callers = schema.models.values().filter_map(|m| {
            let kind = m.principal.as_ref()?.as_str().to_string();
            let id = *suite.world.records.get(&m.name)?.keys().next()?;
            Some((kind, id))
        });
        let (mut reached, mut refused) = (0, 0);
        for (kind, caller) in callers {
            for tenant in [Some(1), Some(2), None] {
                for (member, platform_roles) in &standings {
                    let ctx = AccessContext {
                        caller: Caller {
                            kind: kind.clone(),
                            id: Value::Int(caller),
                        },
                        tenant: tenant.map(Value::Int),
                        member: *member,
                        roles: schema.roles.iter().cloned().collect(),
                        scopes: None,
                        scoped_records: Vec::new(),
                        now: suite.now,
                        clock: Default::default(),
                        platform_roles: platform_roles.clone(),
                        context: Default::default(),
                    };
                    let who = format!(
                        "{app}: {kind}:{caller} in {tenant:?}, member {member}, {platform_roles:?}"
                    );
                    let admitted = tenant.is_none() || *member || !platform_roles.is_empty();
                    for m in &models {
                        let within = |id: i64| admitted && home(m, id) == tenant;
                        let mut see = |plan: Result<Plan, String>, of: Option<i64>, what: &str| {
                            // What the model does not have is no plan.
                            let Ok(plan) = plan else { return };
                            let (ids, changed) = run(&plan);
                            let on = |id: i64| of.unwrap_or(id);
                            for id in &ids {
                                assert!(
                                    within(on(*id)),
                                    "{who}: {what} gave {} {}\n{}",
                                    m.name,
                                    on(*id),
                                    plan.sql
                                );
                            }
                            if let Some(id) = of.filter(|id| !within(*id)) {
                                assert_eq!(
                                    changed, 0,
                                    "{who}: {what} changed {} {id}\n{}",
                                    m.name, plan.sql
                                );
                                refused += 1;
                            }
                            reached += usize::from(!ids.is_empty());
                        };
                        let targets = || {
                            let own = m.actions.iter().cloned().map(Target::Custom);
                            Action::ALL.map(Target::Action).into_iter().chain(own)
                        };
                        let q = ListQuery {
                            model: m.name.clone(),
                            limit: Some(MAX_LIMIT),
                            ..Default::default()
                        };
                        for by in [
                            proton_core::list::Strategy::Plain,
                            proton_core::list::Strategy::Candidates,
                        ] {
                            see(
                                contract::list_plan_using(schema, &q, &ctx, d, by),
                                None,
                                "list",
                            );
                            let listed = contract::list_plan_using(schema, &q, &ctx, d, by);
                            let counted = contract::count_plan_using(schema, &q, &ctx, d, by);
                            if let (Ok(listed), Ok(counted)) = (listed, counted) {
                                let n = run(&listed).0.len() as i64;
                                assert_eq!(run(&counted).0, [n], "{who}: count of {}", m.name);
                            }
                        }
                        // What the caller may do `t` on, asked of all records at once.
                        let survey = |t: &Target| {
                            let ctxs = std::slice::from_ref(&ctx);
                            contract::ids_plan(schema, &[&m.name], t, ctxs, d).unwrap()
                        };
                        for t in targets() {
                            let found: BTreeSet<i64> = survey(&t)
                                .map(|p| run(&p).0)
                                .into_iter()
                                .flatten()
                                .collect();
                            for &id in suite.world.records[&m.name].keys() {
                                let v = Value::Int(id);
                                let check =
                                    contract::check_target_plan(schema, &m.name, &v, &t, &ctx, d);
                                assert_eq!(
                                    found.contains(&id),
                                    !run(&check.unwrap()).0.is_empty(),
                                    "{who}: {t:?} on {} {id}",
                                    m.name
                                );
                            }
                            see(survey(&t).ok_or_else(String::new), None, "survey");
                        }
                        see(
                            contract::table_plan(schema, &m.name, &ctx, d),
                            None,
                            "explorer",
                        );
                        for t in targets() {
                            see(
                                contract::allowed_plan(schema, &m.name, &t, &ctx, None, 100, d),
                                None,
                                "allowed",
                            );
                        }
                        for &id in suite.world.records[&m.name].keys() {
                            let v = Value::Int(id);
                            for t in targets() {
                                see(
                                    contract::check_target_plan(schema, &m.name, &v, &t, &ctx, d),
                                    Some(id),
                                    "check",
                                );
                            }
                            // As if the caller read it before another write.
                            let read = m.revision().map(|_| 1);
                            let gone = write::Changing::Gone;
                            let before = read.map(|_| 0);
                            if let Some(plan) =
                                write::lost_plan(schema, &m.name, &v, &gone, before, &ctx, d)
                                    .unwrap()
                            {
                                see(Ok(plan), Some(id), "moved");
                            }
                            see(
                                write::update_plan(
                                    schema,
                                    &m.name,
                                    &v,
                                    &Values::new(),
                                    read,
                                    &ctx,
                                    d,
                                ),
                                Some(id),
                                "update",
                            );
                            see(
                                write::update_result_plan(
                                    schema,
                                    &m.name,
                                    &v,
                                    &Values::new(),
                                    &ctx,
                                    d,
                                ),
                                Some(id),
                                "update result",
                            );
                            if let (true, Some(tenant)) = (admitted, &ctx.tenant) {
                                for t in targets() {
                                    let who = contract::holders_plan(
                                        schema, &m.name, &v, &t, tenant, &held, None, 100,
                                        suite.now, &ctx.clock, d,
                                    );
                                    see(who, Some(id), "holders");
                                }
                            }
                            // A new record with what this one has: in its tenant.
                            let mut like = values(m, id);
                            if schema.runtime == proton_core::Runtime::Proton {
                                like.insert("id".into(), Some(Value::Int(900_000)));
                            }
                            see(
                                write::create_plan(schema, &m.name, &like, &ctx, d),
                                Some(id),
                                "create",
                            );
                            see(
                                write::delete_plan(schema, &m.name, &v, read, &ctx, d),
                                Some(id),
                                "delete",
                            );
                            for f in m.fields.values() {
                                let proton_core::schema::FieldType::Many { target, .. } = &f.ty
                                else {
                                    continue;
                                };
                                for to in suite
                                    .world
                                    .records
                                    .get(target)
                                    .into_iter()
                                    .flat_map(|r| r.keys())
                                {
                                    for add in [true, false] {
                                        see(
                                            write::member_plan(
                                                schema,
                                                &m.name,
                                                &v,
                                                &f.name,
                                                &Value::Int(*to),
                                                add,
                                                &ctx,
                                                d,
                                            ),
                                            Some(id),
                                            "set",
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        (reached, refused)
    }

    /// Grants as rows of the grants table: the SQL agrees with the evaluator
    /// on every case and every list of the grants example.
    #[test]
    fn grants_in_sql_agree_with_the_evaluator() {
        for example in ["grants", "device-fleets"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(example);
            let p = proton_core::project::load(&dir).unwrap();
            let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
            let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.load(&schema, &suite).unwrap();
            for c in sb.run(&schema, &suite).unwrap() {
                assert_eq!(
                    c.sql_allowed, c.eval_allowed,
                    "{example} case {}: {}",
                    c.index, c.sql
                );
            }
            for l in sb.lists(&schema, &suite).unwrap() {
                assert!(
                    l.passed,
                    "{example}: {} as {}: expected {:?}, listed {:?}",
                    l.model, l.caller, l.expected, l.listed
                );
            }
        }
    }

    /// A check plan (may this caller do this to that record?) decides every
    /// case of the grants example as the evaluator does.
    #[test]
    fn check_plans_decide_as_the_evaluator() {
        use proton_core::contract::{check_plan, AccessContext, Caller};
        use proton_core::list::Value;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/grants");
        let p = proton_core::project::load(&dir).unwrap();
        let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let mut checked = 0;
        for (c, r) in suite.cases.iter().zip(cases::run(&schema, &suite)) {
            if c.field.is_some() {
                continue;
            }
            let req =
                cases::request(&schema, &suite.world, &c.caller, c.tenant, suite.now).unwrap();
            let kind = schema.models[&req.caller.model]
                .principal
                .as_ref()
                .unwrap()
                .as_str()
                .to_string();
            let ctx = AccessContext {
                caller: Caller {
                    kind,
                    id: Value::Int(req.caller.id),
                },
                tenant: req.tenant.map(Value::Int),
                member: req.member,
                roles: req.roles.clone(),
                scopes: None,
                scoped_records: Vec::new(),
                now: req.now,
                clock: req.clock,
                platform_roles: Default::default(),
                context: Default::default(),
            };
            let plan = check_plan(
                &schema,
                &c.model,
                &Value::Int(c.id),
                c.action,
                &ctx,
                Dialect::Sqlite,
            )
            .unwrap();
            let params: Vec<Sq> = plan
                .binds
                .iter()
                .map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                    _ => Sq::Null,
                })
                .collect();
            let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
            let allowed = stmt.exists(rusqlite::params_from_iter(params)).unwrap();
            assert_eq!(
                allowed,
                r.decision.allowed,
                "{} {} {}#{}: {}",
                c.caller,
                c.action.as_str(),
                c.model,
                c.id,
                plan.sql
            );
            checked += 1;
        }
        assert!(checked >= 10);
    }

    /// A count plan counts exactly the records the list plan returns, for
    /// every caller of the grants example and every model.
    #[test]
    fn count_plans_count_what_lists_return() {
        use proton_core::contract::{count_plan, list_plan, AccessContext, Caller};
        use proton_core::list::{ListQuery, Value};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/grants");
        let p = proton_core::project::load(&dir).unwrap();
        let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let run = |plan: &proton_core::contract::Plan| -> Vec<Vec<Sq>> {
            let params: Vec<Sq> = plan
                .binds
                .iter()
                .map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                    _ => Sq::Null,
                })
                .collect();
            let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
            let n = stmt.column_count();
            stmt.query_map(rusqlite::params_from_iter(params), |r| {
                (0..n).map(|i| r.get::<_, Sq>(i)).collect()
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        let mut checked = 0;
        for c in &suite.cases {
            let req =
                cases::request(&schema, &suite.world, &c.caller, c.tenant, suite.now).unwrap();
            let kind = schema.models[&req.caller.model]
                .principal
                .as_ref()
                .unwrap()
                .as_str()
                .to_string();
            let ctx = AccessContext {
                caller: Caller {
                    kind,
                    id: Value::Int(req.caller.id),
                },
                tenant: req.tenant.map(Value::Int),
                member: req.member,
                roles: req.roles.clone(),
                scopes: None,
                scoped_records: Vec::new(),
                now: req.now,
                clock: req.clock,
                platform_roles: Default::default(),
                context: Default::default(),
            };
            for model in schema.models.keys() {
                let q = ListQuery {
                    model: model.clone(),
                    limit: Some(1000),
                    ..ListQuery::default()
                };
                let listed =
                    run(&list_plan(&schema, &q, &ctx, Dialect::Sqlite).unwrap()).len() as i64;
                let counted = run(&count_plan(&schema, &q, &ctx, Dialect::Sqlite).unwrap());
                assert_eq!(
                    counted[0][0],
                    Sq::Integer(listed),
                    "{} counting {model}",
                    c.caller
                );
                checked += 1;
            }
        }
        assert!(checked > 50);
    }

    /// Every create, update and delete case of the examples, as a write plan
    /// run on SQLite (and rolled back): it writes exactly when the evaluator
    /// allows. A create re-creates the case's record as a new row.
    #[test]
    fn write_plans_write_what_the_evaluator_allows() {
        use proton_core::contract::{AccessContext, Caller};
        use proton_core::list::Value;
        use proton_core::write::{atoms_own, create_plan, delete_plan, update_plan, Values};
        let mut checked = 0;
        for example in ["projects", "grants", "device-fleets"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(example);
            let p = proton_core::project::load(&dir).unwrap();
            let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
            let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.load(&schema, &suite).unwrap();
            let results = cases::run(&schema, &suite);
            for (i, (c, r)) in suite.cases.iter().zip(&results).enumerate() {
                if c.custom.is_some()
                    || (c.field.is_some() && c.action != Action::Update)
                    || c.action == Action::Read
                    // Atom's own API makes and deletes these.
                    || (c.action != Action::Update && atoms_own(&schema, &schema.models[&c.model]))
                {
                    continue;
                }
                let req =
                    cases::request(&schema, &suite.world, &c.caller, c.tenant, suite.now).unwrap();
                let kind = schema.models[&req.caller.model]
                    .principal
                    .as_ref()
                    .unwrap()
                    .as_str()
                    .to_string();
                let ctx = AccessContext {
                    caller: Caller {
                        kind,
                        id: Value::Int(req.caller.id),
                    },
                    tenant: req.tenant.map(Value::Int),
                    member: req.member,
                    roles: req.roles.clone(),
                    scopes: None,
                    scoped_records: Vec::new(),
                    now: req.now,
                    clock: req.clock,
                    platform_roles: Default::default(),
                    context: Default::default(),
                };
                let m = &schema.models[&c.model];
                let rec = suite
                    .world
                    .get(&proton_core::eval::Ent {
                        model: c.model.clone(),
                        id: c.id,
                    })
                    .cloned()
                    .unwrap_or_default();
                let value = |f: &proton_core::schema::Field, v: &Val| -> Option<Option<Value>> {
                    Some(Some(match v {
                        Val::Int(i) => Value::Int(*i),
                        Val::Bool(b) => Value::Bool(*b),
                        Val::Str(s) if f.unique => Value::Text(format!("{s}~")),
                        Val::Str(s) => Value::Text(s.clone()),
                        Val::Ent(e) => Value::Text(format!(
                            "{}:{}",
                            schema.models[&e.model]
                                .principal
                                .as_ref()
                                .map_or("user", |k| k.as_str()),
                            e.id
                        )),
                        _ => return None,
                    }))
                };
                let plan = match (c.action, &c.field) {
                    (Action::Create, _) => {
                        let mut values: Values = rec
                            .iter()
                            .filter_map(|(k, v)| Some((k.clone(), value(&m.fields[k], v)?)))
                            .collect();
                        values.insert("id".into(), Some(Value::Int(900_000 + i as i64)));
                        create_plan(&schema, &c.model, &values, &ctx, Dialect::Sqlite)
                    }
                    (Action::Update, Some(f)) => {
                        let current = rec
                            .get(f)
                            .and_then(|v| value(&m.fields[f], v))
                            .unwrap_or(None);
                        update_plan(
                            &schema,
                            &c.model,
                            &Value::Int(c.id),
                            &Values::from([(f.clone(), current)]),
                            None,
                            &ctx,
                            Dialect::Sqlite,
                        )
                    }
                    (Action::Update, None) => update_plan(
                        &schema,
                        &c.model,
                        &Value::Int(c.id),
                        &Values::new(),
                        None,
                        &ctx,
                        Dialect::Sqlite,
                    ),
                    _ => delete_plan(
                        &schema,
                        &c.model,
                        &Value::Int(c.id),
                        None,
                        &ctx,
                        Dialect::Sqlite,
                    ),
                }
                .unwrap_or_else(|e| panic!("{example} case {i}: {e}"));
                let params: Vec<Sq> = plan
                    .binds
                    .iter()
                    .map(|b| match &b.value {
                        Some(Value::Int(i)) => Sq::Integer(*i),
                        Some(Value::Text(t)) => Sq::Text(t.clone()),
                        Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                        _ => Sq::Null,
                    })
                    .collect();
                sb.conn.execute_batch("SAVEPOINT w").unwrap();
                let wrote = {
                    let mut stmt = sb
                        .conn
                        .prepare(&plan.sql)
                        .unwrap_or_else(|e| panic!("{example} case {i}: {e}\n{}", plan.sql));
                    let rows = stmt
                        .query_map(rusqlite::params_from_iter(params), |_| Ok(()))
                        .unwrap();
                    rows.count() > 0
                };
                sb.conn.execute_batch("ROLLBACK TO w; RELEASE w").unwrap();
                assert_eq!(
                    wrote,
                    r.decision.allowed,
                    "{example} case {i}: {} {} {}#{}\n{}",
                    c.caller,
                    c.action.as_str(),
                    c.model,
                    c.id,
                    plan.sql
                );
                checked += 1;
            }
        }
        assert!(checked >= 5, "{checked}");
    }

    /// Connecting a device to a channel is adding a member to a set: an
    /// admin may, a device may not, and the connection is what lets the
    /// device publish, as a check plan says.
    #[test]
    fn adding_a_member_needs_the_right_to_update_and_shows_in_checks() {
        use proton_core::contract::{check_target_plan, AccessContext, Caller};
        use proton_core::list::Value;
        use proton_core::policy::Target;
        use proton_core::write::member_plan;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/device-fleets");
        let p = proton_core::project::load(&dir).unwrap();
        let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let ctx = |who: &str| {
            let req = cases::request(&schema, &suite.world, who, Some(1), suite.now).unwrap();
            let kind = schema.models[&req.caller.model]
                .principal
                .as_ref()
                .unwrap()
                .as_str()
                .to_string();
            AccessContext {
                caller: Caller {
                    kind,
                    id: Value::Int(req.caller.id),
                },
                tenant: Some(Value::Int(1)),
                member: req.member,
                roles: req.roles.clone(),
                scopes: None,
                scoped_records: Vec::new(),
                now: req.now,
                clock: req.clock,
                platform_roles: Default::default(),
                context: Default::default(),
            }
        };
        let run = |plan: proton_core::contract::Plan| -> usize {
            let params: Vec<Sq> = plan
                .binds
                .iter()
                .map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    _ => Sq::Null,
                })
                .collect();
            let mut stmt = sb
                .conn
                .prepare(&plan.sql)
                .unwrap_or_else(|e| panic!("{e}\n{}", plan.sql));
            stmt.query_map(rusqlite::params_from_iter(params), |_| Ok(()))
                .unwrap()
                .count()
        };
        let publish = |who: &str| {
            run(check_target_plan(
                &schema,
                "Channel",
                &Value::Int(40),
                &Target::Custom("publish".into()),
                &ctx(who),
                Dialect::Sqlite,
            )
            .unwrap())
                == 1
        };
        let connect = |who: &str, add: bool| {
            run(member_plan(
                &schema,
                "Channel",
                &Value::Int(40),
                "publishers",
                &Value::Int(30),
                add,
                &ctx(who),
                Dialect::Sqlite,
            )
            .unwrap())
        };
        assert!(!publish("device:30"), "the gateway is not connected");
        assert_eq!(
            connect("device:10", true),
            0,
            "a device may not connect another"
        );
        assert_eq!(connect("human:1", true), 1, "an admin connects the gateway");
        assert_eq!(connect("human:1", true), 0, "once");
        assert!(publish("device:30"), "and now it publishes");
        assert_eq!(connect("human:1", false), 1, "an admin disconnects it");
        assert!(!publish("device:30"));
    }

    /// Who may do an action on a record: exactly the members whose own check
    /// allows it, for every record and action of the device fleets.
    #[test]
    fn holders_are_the_members_whose_checks_pass() {
        use proton_core::contract::{check_plan, holders_plan, AccessContext, Caller};
        use proton_core::list::Value;
        use proton_core::policy::{Action, Target};
        use std::collections::BTreeSet;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/device-fleets");
        let p = proton_core::project::load(&dir).unwrap();
        let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let rows = |plan: &proton_core::contract::Plan| -> Vec<Vec<String>> {
            let params: Vec<Sq> = plan
                .binds
                .iter()
                .map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    _ => Sq::Null,
                })
                .collect();
            let mut stmt = sb
                .conn
                .prepare(&plan.sql)
                .unwrap_or_else(|e| panic!("{e}\n{}", plan.sql));
            let n = stmt.column_count();
            stmt.query_map(rusqlite::params_from_iter(params), |r| {
                Ok((0..n)
                    .map(|i| match r.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                        rusqlite::types::ValueRef::Text(t) => {
                            String::from_utf8_lossy(t).into_owned()
                        }
                        _ => String::new(),
                    })
                    .collect())
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        let (_, members) = sb.query("SELECT principal_kind, principal_id, roles FROM tenant_memberships WHERE tenant_id = 1 AND status = 'active'").unwrap();
        let sets: BTreeSet<BTreeSet<String>> = members
            .iter()
            .map(|m| serde_json::from_str::<BTreeSet<String>>(&m[2]).unwrap())
            .collect();
        let sets: Vec<BTreeSet<String>> = sets.into_iter().collect();
        let (mut compared, mut some, mut partial) = (0, 0, 0);
        for m in schema
            .models
            .values()
            .filter(|m| m.scope != proton_core::schema::Scope::Global && !m.membership)
        {
            let (_, ids) = sb
                .query(&format!("SELECT id FROM \"{}\"", m.table))
                .unwrap();
            for id in ids.iter().map(|r| Value::Int(r[0].parse().unwrap())) {
                for action in Action::ALL {
                    let plan = holders_plan(
                        &schema,
                        &m.name,
                        &id,
                        &Target::Action(action),
                        &Value::Int(1),
                        &sets,
                        None,
                        1000,
                        suite.now,
                        &proton_core::clock::Clock::at(suite.now, None),
                        Dialect::Sqlite,
                    )
                    .unwrap();
                    let got: BTreeSet<String> = rows(&plan)
                        .into_iter()
                        .map(|r| format!("{}:{}", r[0], r[1]))
                        .collect();
                    let want: BTreeSet<String> = members
                        .iter()
                        .filter(|w| {
                            let who = format!("{}:{}", w[0], w[1]);
                            let req =
                                cases::request(&schema, &suite.world, &who, Some(1), suite.now)
                                    .unwrap();
                            let ctx = AccessContext {
                                caller: Caller {
                                    kind: w[0].clone(),
                                    id: Value::Int(w[1].parse().unwrap()),
                                },
                                tenant: Some(Value::Int(1)),
                                member: req.member,
                                roles: req.roles.clone(),
                                scopes: None,
                                scoped_records: Vec::new(),
                                now: req.now,
                                clock: req.clock,
                                platform_roles: Default::default(),
                                context: Default::default(),
                            };
                            !rows(
                                &check_plan(&schema, &m.name, &id, action, &ctx, Dialect::Sqlite)
                                    .unwrap(),
                            )
                            .is_empty()
                        })
                        .map(|w| format!("{}:{}", w[0], w[1]))
                        .collect();
                    assert_eq!(
                        got,
                        want,
                        "{} {}#{id:?}: {}",
                        action.as_str(),
                        m.name,
                        plan.sql
                    );
                    compared += 1;
                    some += usize::from(!got.is_empty());
                    partial += usize::from(!got.is_empty() && got.len() < members.len());
                }
            }
        }
        assert!(
            compared >= 20 && some > 0 && partial > 0,
            "{compared} {some} {partial}"
        );
        // Paging: one at a time, in id order.
        let all = holders_plan(
            &schema,
            "Device",
            &Value::Int(10),
            &Target::Action(Action::Read),
            &Value::Int(1),
            &sets,
            None,
            1000,
            suite.now,
            &proton_core::clock::Clock::at(suite.now, None),
            Dialect::Sqlite,
        )
        .unwrap();
        let all = rows(&all);
        if let Some(first) = all.first() {
            let next = holders_plan(
                &schema,
                "Device",
                &Value::Int(10),
                &Target::Action(Action::Read),
                &Value::Int(1),
                &sets,
                Some(&Value::Int(first[1].parse().unwrap())),
                1000,
                suite.now,
                &proton_core::clock::Clock::at(suite.now, None),
                Dialect::Sqlite,
            )
            .unwrap();
            assert_eq!(rows(&next), all[1..].to_vec());
        }
    }

    /// The records a caller may act on are those it reads and whose own check
    /// allows the action, for every caller, model and action, page by page.
    #[test]
    fn allowed_records_are_those_whose_checks_pass() {
        use proton_core::contract::{
            allowed_each_plan, allowed_plan, check_target_plan, AccessContext, Caller, Plan,
        };
        use proton_core::list::Value;
        use proton_core::policy::{Action, Target};
        let d = Dialect::Sqlite;
        let read = Target::Action(Action::Read);
        let (mut some, mut narrowed) = (0, 0);
        for example in ["device-fleets", "projects"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(example);
            let p = proton_core::project::load(&dir).unwrap();
            let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
            let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.load(&schema, &suite).unwrap();
            let params = |plan: &Plan| {
                let values = plan.binds.iter().map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    _ => Sq::Null,
                });
                rusqlite::params_from_iter(values.collect::<Vec<_>>())
            };
            let ints = |plan: &Plan| -> Vec<i64> {
                let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
                stmt.query_map(params(plan), |r| r.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            };
            let pairs = |plan: &Plan| -> Vec<(i64, bool)> {
                let mut stmt = sb.conn.prepare(&plan.sql).unwrap();
                stmt.query_map(params(plan), |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            };
            let callers: std::collections::BTreeSet<_> = suite
                .cases
                .iter()
                .map(|c| (c.caller.clone(), c.tenant))
                .collect();
            for (who, tenant) in callers {
                let (kind, caller) = who.split_once(':').unwrap();
                let req = cases::request(&schema, &suite.world, &who, tenant, suite.now).unwrap();
                let ctx = AccessContext {
                    caller: Caller {
                        kind: kind.into(),
                        id: Value::Int(caller.parse().unwrap()),
                    },
                    tenant: tenant.map(Value::Int),
                    member: req.member,
                    roles: req.roles.clone(),
                    scopes: None,
                    scoped_records: Vec::new(),
                    now: req.now,
                    clock: req.clock,
                    platform_roles: Default::default(),
                    context: Default::default(),
                };
                for m in schema.models.values().filter(|m| !m.membership && !m.join) {
                    let (_, ids) = sb
                        .query(&format!("SELECT id FROM \"{}\" ORDER BY id", m.table))
                        .unwrap();
                    let ids: Vec<i64> = ids.iter().map(|r| r[0].parse().unwrap()).collect();
                    let targets = Action::ALL
                        .into_iter()
                        .map(Target::Action)
                        .chain(m.actions.iter().cloned().map(Target::Custom));
                    for target in targets {
                        let may = |id: i64, t: &Target| {
                            let id = Value::Int(id);
                            !ints(&check_target_plan(&schema, &m.name, &id, t, &ctx, d).unwrap())
                                .is_empty()
                        };
                        let readable = ids.iter().filter(|id| may(**id, &read)).count();
                        let want: Vec<i64> = ids
                            .iter()
                            .copied()
                            .filter(|id| may(*id, &read) && may(*id, &target))
                            .collect();
                        let page = |after: Option<i64>, limit: u32| {
                            let after = after.map(Value::Int);
                            ints(
                                &allowed_plan(
                                    &schema,
                                    &m.name,
                                    &target,
                                    &ctx,
                                    after.as_ref(),
                                    limit,
                                    d,
                                )
                                .unwrap(),
                            )
                        };
                        assert_eq!(page(None, 1000), want, "{who} {target:?} {}", m.name);
                        // What a list says of each record it has.
                        let each = std::slice::from_ref(&target);
                        let each = allowed_each_plan(&schema, &m.name, each, &ctx, d).unwrap();
                        let named: Vec<_> = ids.iter().map(|id| id.to_string().into()).collect();
                        let mut each = each.of(&named);
                        // Ids are numbers here.
                        let uuid = "unhex(replace(value, '-', ''))";
                        each.sql = each.sql.replace(uuid, "CAST(value AS integer)");
                        let mut each = pairs(&each);
                        each.sort();
                        let checked: Vec<_> =
                            ids.iter().map(|id| (*id, may(*id, &target))).collect();
                        assert_eq!(each, checked, "{who} {target:?} {}", m.name);
                        let (mut paged, mut after) = (Vec::new(), None);
                        while let [id] = page(after, 1)[..] {
                            paged.push(id);
                            after = Some(id);
                        }
                        assert_eq!(paged, want, "one at a time");
                        some += usize::from(!want.is_empty());
                        narrowed += usize::from(!want.is_empty() && want.len() < readable);
                    }
                }
            }
        }
        assert!(some > 0 && narrowed > 0, "{some} {narrowed}");
    }

    /// A token limited to single records lists, counts, checks and writes
    /// those only, and only for the actions it names.
    #[test]
    fn a_token_for_single_records_reaches_those_only() {
        use proton_core::contract::{
            check_plan, count_plan, list_plan, AccessContext, Caller, ScopedRecord,
        };
        use proton_core::list::{ListQuery, Value};
        use proton_core::policy::Action;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/device-fleets");
        let p = proton_core::project::load(&dir).unwrap();
        let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let req = cases::request(&schema, &suite.world, "human:1", Some(1), suite.now).unwrap();
        let ctx = AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Int(1),
            },
            tenant: Some(Value::Int(1)),
            member: req.member,
            roles: req.roles.clone(),
            scopes: Some(Default::default()),
            scoped_records: vec![ScopedRecord {
                model: "Device".into(),
                action: Target::Action(Action::Read),
                id: Value::Int(10),
            }],
            now: req.now,
            clock: req.clock,
            platform_roles: Default::default(),
            context: Default::default(),
        };
        let rows = |plan: proton_core::contract::Plan| -> Vec<Vec<String>> {
            let params: Vec<Sq> = plan
                .binds
                .iter()
                .map(|b| match &b.value {
                    Some(Value::Int(i)) => Sq::Integer(*i),
                    Some(Value::Text(t)) => Sq::Text(t.clone()),
                    _ => Sq::Null,
                })
                .collect();
            let mut stmt = sb
                .conn
                .prepare(&plan.sql)
                .unwrap_or_else(|e| panic!("{e}\n{}", plan.sql));
            let n = stmt.column_count();
            stmt.query_map(rusqlite::params_from_iter(params), |r| {
                Ok((0..n)
                    .map(|i| match r.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                        rusqlite::types::ValueRef::Text(t) => {
                            String::from_utf8_lossy(t).into_owned()
                        }
                        _ => String::new(),
                    })
                    .collect())
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        let q: ListQuery = serde_json::from_str(r#"{"model":"Device"}"#).unwrap();
        let mut open = ctx.clone();
        open.scopes = None;
        assert!(
            rows(list_plan(&schema, &q, &open, Dialect::Sqlite).unwrap()).len() > 1,
            "the admin sees more without the token"
        );
        let listed = rows(list_plan(&schema, &q, &ctx, Dialect::Sqlite).unwrap());
        assert_eq!(
            listed.iter().map(|r| r[0].clone()).collect::<Vec<_>>(),
            ["10"]
        );
        assert_eq!(
            rows(count_plan(&schema, &q, &ctx, Dialect::Sqlite).unwrap()),
            [["1"]]
        );
        let may = |id: i64, a: Action| {
            !rows(check_plan(&schema, "Device", &Value::Int(id), a, &ctx, Dialect::Sqlite).unwrap())
                .is_empty()
        };
        assert!(may(10, Action::Read) && !may(11, Action::Read) && !may(10, Action::Update));
        // A scope on a record of one model reaches none of another's, whatever
        // has that id.
        let mut other = ctx.clone();
        other.scoped_records[0].model = "Human".into();
        assert!(rows(list_plan(&schema, &q, &other, Dialect::Sqlite).unwrap()).is_empty());
        let rename = [("name".to_string(), Some(Value::Text("x".into())))]
            .into_iter()
            .collect();
        assert!(rows(
            proton_core::write::update_plan(
                &schema,
                "Device",
                &Value::Int(10),
                &rename,
                None,
                &ctx,
                Dialect::Sqlite
            )
            .unwrap()
        )
        .is_empty());
        let mut writer = ctx.clone();
        writer.scoped_records.push(ScopedRecord {
            model: "Device".into(),
            action: Target::Action(Action::Update),
            id: Value::Int(10),
        });
        assert_eq!(
            rows(
                proton_core::write::update_plan(
                    &schema,
                    "Device",
                    &Value::Int(10),
                    &rename,
                    None,
                    &writer,
                    Dialect::Sqlite
                )
                .unwrap()
            )
            .len(),
            1
        );
        assert!(rows(
            proton_core::write::update_plan(
                &schema,
                "Device",
                &Value::Int(11),
                &rename,
                None,
                &writer,
                Dialect::Sqlite
            )
            .unwrap()
        )
        .is_empty());
    }

    /// Explaining a decision: the guard, and each allow and deny that holds
    /// on the record. Together they give the evaluator's decision.
    #[test]
    fn explanations_add_up_to_the_decision() {
        use proton_core::contract::{explain_plans, AccessContext, Caller};
        use proton_core::list::Value;
        let mut checked = 0;
        for example in ["projects", "grants", "device-fleets"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(example);
            let p = proton_core::project::load(&dir).unwrap();
            let (schema, suite) = (p.schema.unwrap(), p.suite.unwrap());
            let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.load(&schema, &suite).unwrap();
            for (c, r) in suite.cases.iter().zip(cases::run(&schema, &suite)) {
                let req =
                    cases::request(&schema, &suite.world, &c.caller, c.tenant, suite.now).unwrap();
                let kind = schema.models[&req.caller.model]
                    .principal
                    .as_ref()
                    .unwrap()
                    .as_str()
                    .to_string();
                let ctx = AccessContext {
                    caller: Caller {
                        kind,
                        id: Value::Int(req.caller.id),
                    },
                    tenant: req.tenant.map(Value::Int),
                    member: req.member,
                    roles: req.roles.clone(),
                    scopes: None,
                    scoped_records: Vec::new(),
                    now: req.now,
                    clock: req.clock,
                    platform_roles: Default::default(),
                    context: Default::default(),
                };
                let steps = explain_plans(
                    &schema,
                    &c.model,
                    &Value::Int(c.id),
                    &cases::target(c),
                    &ctx,
                    Dialect::Sqlite,
                )
                .unwrap();
                let mut held = Vec::new();
                for step in &steps {
                    let params: Vec<Sq> = step
                        .plan
                        .binds
                        .iter()
                        .map(|b| match &b.value {
                            Some(Value::Int(i)) => Sq::Integer(*i),
                            Some(Value::Text(t)) => Sq::Text(t.clone()),
                            Some(Value::Bool(v)) => Sq::Integer(i64::from(*v)),
                            _ => Sq::Null,
                        })
                        .collect();
                    held.push(
                        sb.conn
                            .prepare(&step.plan.sql)
                            .unwrap()
                            .exists(rusqlite::params_from_iter(params))
                            .unwrap(),
                    );
                }
                assert_eq!(
                    proton_core::contract::verdict(steps.iter().zip(held.iter().copied())),
                    r.decision.allowed,
                    "{example}: {} {} {}#{}",
                    c.caller,
                    cases::target(c),
                    c.model,
                    c.id
                );
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked}");
    }

    #[test]
    fn materialized_lists_match_the_evaluator_and_follow_writes() {
        let (schema, suite) = materialized();
        assert!(schema.models["Task"].materialize);
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let lists = sb.lists(&schema, &suite).unwrap();
        assert!(lists.iter().any(|l| l.sql.contains("project_access")));
        for l in &lists {
            assert!(
                l.passed,
                "{} as {}: expected {:?}, listed {:?}",
                l.model, l.caller, l.expected, l.listed
            );
        }
        // user:12 reads Project#100 as a member; the trigger drops the access
        // when the membership goes.
        let count = |q: &str| sb.query(q).unwrap().1[0][0].clone();
        assert_eq!(
            count(
                "SELECT count(*) FROM project_access WHERE record_id = 100 AND principal_id = 12"
            ),
            "1"
        );
        sb.conn
            .execute_batch("DELETE FROM project_member WHERE project_id = 100 AND user_id = 12")
            .unwrap();
        assert_eq!(
            count(
                "SELECT count(*) FROM project_access WHERE record_id = 100 AND principal_id = 12"
            ),
            "0"
        );
    }

    /// The list query finds what `[[list]]` cases expect, searching as the
    /// evaluator does: text the caller may not read, and text its `unless`
    /// leaves out, is not searched.
    #[test]
    fn list_cases_find_in_sql_what_the_evaluator_finds() {
        let (schema, suite) = list_suite();
        let sb = Sandbox::with_tables(&sql::ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let checks = sb.list_cases(&schema, &suite).unwrap();
        assert_eq!(checks.len(), 19);
        for c in &checks {
            assert!(c.passed, "{:?} listed {:?}\n{}", c.search, c.listed, c.sql);
        }
    }

    /// The same on PostgreSQL. Needs Docker: `cargo test -p atom-cli -- --ignored`.
    #[test]
    #[ignore]
    fn list_cases_find_in_postgres_what_the_evaluator_finds() {
        let (schema, mut suite) = list_suite();
        let mut sb =
            crate::pg::PgSandbox::new(None, &sql::ddl(&schema, Dialect::Postgres)).unwrap();
        sb.load(&schema, &suite).unwrap();
        let checks = sb.list_cases(&schema, &suite).unwrap();
        assert_eq!(checks.len(), 19);
        for c in &checks {
            assert!(c.passed, "{:?} listed {:?}\n{}", c.search, c.listed, c.sql);
        }
        // With more records that a tag finds than a search has at hand, but
        // none that the rest of the words do.
        sb.batch(
            "INSERT INTO note (id, shop_id, owner_id, title, body, sealed)
             SELECT 1000 + n, 1, 7, 'More', 'none', FALSE FROM generate_series(1, 1500) n;
             INSERT INTO note_tag (id, shop_id, note_id, name)
             SELECT 1000 + n, 1, 1000 + n, 'urgent' FROM generate_series(1, 1500) n;",
        )
        .unwrap();
        suite.lists.retain(|c| c.search.is_some());
        let checks = sb.list_cases(&schema, &suite).unwrap();
        assert!(checks.iter().any(|c| c.sql.contains("found0")));
        for c in &checks {
            assert!(c.passed, "{:?} listed {:?}\n{}", c.search, c.listed, c.sql);
        }
    }

    /// Notes in folders, with labels and tags, and list cases that filter
    /// and search through them; the evaluator passes them all.
    fn list_suite() -> (Schema, Suite) {
        let sources = [
            proton_core::schema::Source {
                name: "schema.cedarschema".into(),
                text: r#"
                    @tenant entity Shop { name: String, member: Role };
                    entity User;
                    entity Folder in [Shop] { shop: Shop, owner: User, name: String };
                    entity Label in [Shop] { shop: Shop, owner: User, name: String };
                    entity NoteTag in [Shop] { shop: Shop, note: Note, name: String };
                    @search("tags.name")
                    entity Note in [Shop] {
                      shop: Shop, owner: User, folder?: Folder, labels: Set<Label>,
                      @reverse("note") tags: Set<NoteTag>, @search title: String,
                      @search("unless sealed") body: String, sealed: Bool,
                    };
                "#
                .into(),
            },
            proton_core::schema::Source {
                name: "policies.cedar".into(),
                text: r#"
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
                "#
                .into(),
            },
        ];
        let schema = proton_core::schema::compile(&sources).schema.unwrap();
        let tests = r#"
            [fixtures]
            Shop = [{ id = 1, name = "Acme" }]
            User = [{ id = 7 }, { id = 8 }]
            Membership = [
              { id = 1, shop = 1, principal = "user:7", roles = ["member"] },
              { id = 2, shop = 1, principal = "user:8", roles = ["member"] },
            ]
            Folder = [{ id = 10, shop = 1, owner = 7, name = "Work" }, { id = 11, shop = 1, owner = 8, name = "Work" }]
            Note = [
              { id = 1, shop = 1, owner = 7, folder = 10, labels = [20, 21], title = "Plan", body = "a word", sealed = false },
              { id = 2, shop = 1, owner = 7, title = "Other", body = "a word", sealed = true },
              { id = 3, shop = 1, owner = 8, folder = 11, labels = [21], title = "Third", body = "a word", sealed = false },
            ]
            Label = [{ id = 20, shop = 1, owner = 7, name = "red" }, { id = 21, shop = 1, owner = 8, name = "red" }]
            NoteTag = [{ id = 30, shop = 1, note = 1, name = "urgent" }, { id = 31, shop = 1, note = 3, name = "urgent" }]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            search = "WORD"
            expect = [1]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            search = "urgent plan"
            expect = [1]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            search = "urgent"
            expect = [3]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            search = "plan"
            expect = [1]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            expect = [1, 2, 3]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "sealed", op = "eq", value = true }]
            expect = [2]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "owner", op = "ne", value = 7 }, { field = "title", op = "in", values = ["Plan", "Third"] }]
            expect = [3]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            filters = [{ field = "body", op = "eq", value = "a word" }]
            expect = [3]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "folder.name", op = "eq", value = "Work" }]
            expect = [1]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "folder.owner", op = "eq", value = 7 }]
            expect = [1]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "folder.owner.id", op = "eq", value = 7 }]
            expect = []
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "labels", op = "eq", value = 21 }]
            expect = [1, 3]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "labels.name", op = "eq", value = "red" }]
            expect = [1]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            filters = [{ field = "labels.name", op = "eq", value = "red" }]
            expect = [1, 3]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "labels", op = "is_null" }]
            expect = [2]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "tags.name", op = "eq", value = "urgent" }]
            expect = [1]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            filters = [{ field = "tags.name", op = "eq", value = "urgent" }]
            expect = [3]
            [[list]]
            caller = "user:7"
            tenant = 1
            model = "Note"
            filters = [{ field = "tags", op = "is_null" }]
            expect = [2, 3]
            [[list]]
            caller = "user:8"
            tenant = 1
            model = "Note"
            filters = [{ field = "folder.id", op = "eq", value = 10 }]
            expect = []
        "#;
        let suite = cases::parse(&schema, "t", tests).unwrap();
        assert!(cases::run_lists(&schema, &suite).iter().all(|r| r.passed));
        (schema, suite)
    }
}

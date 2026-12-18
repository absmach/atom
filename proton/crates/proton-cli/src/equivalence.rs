//! Both list strategies return the same: for every caller and tenant of a
//! world, every model, and a spread of list requests (page sizes, sorts each
//! way on every column, filters on values the world holds), the rows of
//! every page, cursor by cursor, and the totals of [`Strategy::Plain`] and
//! [`Strategy::Candidates`] are compared.

use crate::sandbox::{Sandbox, V};
use anyhow::{Context, Result};
use proton_core::cases::{self, Suite};
use proton_core::list::{self, Cursor, Filter, ListQuery, ListSql, Op, Sort, Strategy, Value};
use proton_core::schema::{FieldType, Model, Schema};
use proton_core::sql::{ident, Dialect};
use rusqlite::types::Value as Sq;
use serde::Serialize;

/// Rows as a database returns them.
type Rows = Vec<Vec<V>>;

/// A request whose strategies disagree.
#[derive(Clone, Debug, Serialize)]
pub struct ListDiff {
    /// The world's seed, to run it again.
    pub seed: u64,
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub query: String,
    /// What differs: a page, or the total.
    pub what: String,
    pub plain: String,
    pub candidates: String,
}

/// A database the lists run on.
pub trait Db {
    fn dialect(&self) -> Dialect;
    /// The rows of `sql` with its `:name` parameters bound.
    fn rows(&mut self, sql: &str, params: &[(String, V)]) -> Result<Vec<Vec<V>>>;
}

impl Db for Sandbox {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn rows(&mut self, sql: &str, params: &[(String, V)]) -> Result<Vec<Vec<V>>> {
        let mut stmt = self
            .conn
            .prepare(sql)
            .with_context(|| format!("preparing\n{sql}"))?;
        let bound: Vec<(String, Sq)> = params
            .iter()
            .map(|(n, v)| (format!(":{n}"), to_sq(v)))
            .filter(|(n, _)| crate::sandbox::uses(sql, n))
            .collect();
        let refs: Vec<(&str, &dyn rusqlite::ToSql)> = bound
            .iter()
            .map(|(n, v)| (n.as_str(), v as &dyn rusqlite::ToSql))
            .collect();
        let width = stmt.column_count();
        let mut rows = stmt.query(refs.as_slice())?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let mut row = Vec::with_capacity(width);
            for i in 0..width {
                row.push(match r.get::<_, Sq>(i)? {
                    Sq::Null => V::Null,
                    Sq::Integer(n) => V::Int(n),
                    Sq::Real(f) => V::Text(f.to_string()),
                    Sq::Text(s) => V::Text(s),
                    Sq::Blob(b) => V::Text(format!("{b:?}")),
                });
            }
            out.push(row);
        }
        Ok(out)
    }
}

fn to_sq(v: &V) -> Sq {
    match v {
        V::Null => Sq::Null,
        V::Int(n) => Sq::Integer(*n),
        V::Bool(b) => Sq::Integer(i64::from(*b)),
        V::Text(s) => Sq::Text(s.clone()),
    }
}

fn to_value(v: &V) -> Option<Value> {
    match v {
        V::Null => None,
        V::Int(n) => Some(Value::Int(*n)),
        V::Bool(b) => Some(Value::Bool(*b)),
        V::Text(s) => Some(Value::Text(s.clone())),
    }
}

fn from_value(v: &Value) -> V {
    match v {
        Value::Bool(b) => V::Bool(*b),
        Value::Int(n) => V::Int(*n),
        Value::Text(s) => V::Text(s.clone()),
    }
}

/// The fields of `m` a list may filter and sort on: its own columns.
fn columns(m: &Model) -> Vec<&str> {
    m.fields
        .values()
        .filter(|f| !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles))
        .map(|f| f.name.as_str())
        .collect()
}

/// The requests tried on `m`: page sizes, each sort each way, and filters
/// on up to two values of each column found in `db`.
fn requests(db: &mut dyn Db, m: &Model) -> Result<Vec<ListQuery>> {
    let base = |limit: u32| ListQuery {
        model: m.name.clone(),
        limit: Some(limit),
        ..Default::default()
    };
    let mut out: Vec<ListQuery> = [1, 2, 3, list::MAX_LIMIT].into_iter().map(base).collect();
    for f in columns(m) {
        for desc in [false, true] {
            let mut q = base(2);
            q.sort = Some(Sort {
                field: f.into(),
                desc,
            });
            out.push(q);
        }
        for op in [Op::IsNull, Op::NotNull] {
            let mut q = base(2);
            q.filters.push(Filter {
                field: f.into(),
                op,
                value: None,
                values: Vec::new(),
            });
            out.push(q);
        }
        let column = &m.fields[f].column;
        let found = db.rows(
            &format!(
                "SELECT DISTINCT {c} FROM {t} WHERE {c} IS NOT NULL ORDER BY {c} LIMIT 2",
                c = ident(column),
                t = ident(&m.table)
            ),
            &[],
        )?;
        for v in found.iter().filter_map(|r| r.first().and_then(to_value)) {
            for op in [Op::Eq, Op::Ne, Op::Gt] {
                let mut q = base(2);
                q.filters.push(Filter {
                    field: f.into(),
                    op,
                    value: Some(v.clone()),
                    values: Vec::new(),
                });
                // Sorted on another column, so the filter and the sort meet.
                q.sort = columns(m).into_iter().find(|g| *g != f).map(|g| Sort {
                    field: g.into(),
                    desc: true,
                });
                out.push(q);
            }
        }
    }
    Ok(out)
}

/// Every page of `q` for the caller, by `strategy`, and the total.
#[allow(clippy::too_many_arguments)]
fn walk(
    db: &mut dyn Db,
    schema: &Schema,
    q: &ListQuery,
    roles: &std::collections::BTreeSet<String>,
    member: bool,
    caller: &[(String, V)],
    strategy: Strategy,
) -> Result<(Vec<Rows>, Rows)> {
    let d = db.dialect();
    let mut q = q.clone();
    let mut pages = Vec::new();
    let limit = q.limit.unwrap_or(list::DEFAULT_LIMIT) as usize;
    let mut count = None;
    // A world holds a few records: more pages than that is a loop.
    let mut ended = false;
    for _ in 0..200 {
        let l: ListSql = list::list_using(schema, &q, Some(roles), Some(member), d, strategy)
            .map_err(anyhow::Error::msg)?;
        let mut params: Vec<(String, V)> = caller.to_vec();
        params.extend(l.params.iter().map(|(n, v)| (n.clone(), from_value(v))));
        if count.is_none() {
            count = Some(db.rows(&l.count_sql, &params)?);
        }
        let rows = db.rows(&l.sql, &params)?;
        let full = rows.len() == limit;
        let next = rows.last().map(|last| {
            let sort = q.sort.as_ref().and_then(|s| {
                let i = l.columns.iter().position(|c| c.name == s.field)?;
                to_value(&last[i])
            });
            Cursor {
                sort,
                id: to_value(&last[0]).unwrap_or(Value::Int(0)),
            }
        });
        pages.push(rows);
        match next {
            Some(c) if full => q.after = Some(c),
            _ => {
                ended = true;
                break;
            }
        }
    }
    anyhow::ensure!(
        ended,
        "{strategy:?}: the pages of {} did not end after 200",
        serde_json::to_string(&q).unwrap_or_default()
    );
    Ok((pages, count.unwrap_or_default()))
}

/// How many requests were compared, how many of them the strategies run
/// differently (the rest fall back to the same SQL), and those whose results
/// differ.
#[derive(Debug, Default, Serialize)]
pub struct Compared {
    pub requests: usize,
    pub rewritten: usize,
    /// Rewritten requests that list something: agreeing on nothing is easy.
    pub rewritten_found: usize,
    pub differ: Vec<ListDiff>,
}

/// Compare the strategies over every caller and tenant of `suite`.
pub fn differences(db: &mut dyn Db, schema: &Schema, suite: &Suite) -> Result<Compared> {
    let mut who: Vec<(String, Option<i64>)> = suite
        .cases
        .iter()
        .map(|c| (c.caller.clone(), c.tenant))
        .collect();
    who.sort();
    who.dedup();
    let models: Vec<&Model> = schema
        .models
        .values()
        .filter(|m| !m.join && !m.materialize && suite.world.records.contains_key(&m.name))
        .collect();
    let mut asked = Vec::new();
    for m in &models {
        asked.push(requests(db, m)?);
    }
    let mut compared = Compared::default();
    let mut out = Vec::new();
    for (caller, tenant) in who {
        let Some(req) = cases::request(schema, &suite.world, &caller, tenant, suite.now) else {
            continue;
        };
        let roles = schema.role_closure(&req.roles.iter().cloned().collect::<Vec<_>>());
        let kind = schema
            .models
            .get(&req.caller.model)
            .and_then(|m| m.principal.as_ref())
            .map_or("user", |k| k.as_str());
        let params = vec![
            ("caller".to_string(), V::Int(req.caller.id)),
            ("caller_kind".to_string(), V::Text(kind.into())),
            ("tenant".to_string(), tenant.map_or(V::Null, V::Int)),
            ("now".to_string(), V::Int(suite.now)),
        ];
        for (m, qs) in models.iter().zip(&asked) {
            for q in qs {
                compared.requests += 1;
                let text = |s| {
                    list::list_using(schema, q, Some(&roles), Some(req.member), db.dialect(), s)
                        .map(|l| l.sql)
                };
                let rewritten = text(Strategy::Plain) != text(Strategy::Candidates);
                let plain = walk(db, schema, q, &roles, req.member, &params, Strategy::Plain)?;
                let cand = walk(
                    db,
                    schema,
                    q,
                    &roles,
                    req.member,
                    &params,
                    Strategy::Candidates,
                )?;
                if rewritten {
                    compared.rewritten += 1;
                    if plain.0.iter().any(|p| !p.is_empty()) {
                        compared.rewritten_found += 1;
                    }
                }
                let mut diff = |what: String, a: String, b: String| {
                    out.push(ListDiff {
                        seed: 0,
                        caller: caller.clone(),
                        tenant,
                        model: m.name.clone(),
                        query: serde_json::to_string(q).unwrap_or_default(),
                        what,
                        plain: a,
                        candidates: b,
                    })
                };
                if plain.1 != cand.1 {
                    diff(
                        "total".into(),
                        format!("{:?}", plain.1),
                        format!("{:?}", cand.1),
                    );
                }
                if plain.0 != cand.0 {
                    let n = plain
                        .0
                        .iter()
                        .zip(&cand.0)
                        .position(|(a, b)| a != b)
                        .unwrap_or(plain.0.len().min(cand.0.len()));
                    diff(
                        format!("page {}", n + 1),
                        format!("{:?}", plain.0.get(n)),
                        format!("{:?}", cand.0.get(n)),
                    );
                }
            }
        }
    }
    compared.differ = out;
    Ok(compared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{loose_ddl, Sandbox};

    /// Around the probe's cutoff (more than 10,000 held reads the tenant in
    /// order), both ways list and count the same: a caller owning 9,999,
    /// 10,000 or 10,001 projects in one workspace, beside another
    /// workspace's.
    #[test]
    fn both_ways_agree_around_the_probes_cutoff() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let roles = std::collections::BTreeSet::from(["nobody".to_string()]);
        let caller = vec![
            ("caller".to_string(), V::Int(10)),
            ("caller_kind".to_string(), V::Text("user".into())),
            ("tenant".to_string(), V::Int(1)),
            ("now".to_string(), V::Int(0)),
        ];
        for held in [9_999, 10_000, 10_001] {
            let mut sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.conn
                .execute_batch(&format!(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {held} + 20)
                     INSERT INTO project (id, workspace_id, name, owner_id, status)
                     SELECT i, CASE WHEN i % 2 = 0 OR i > {held} THEN 2 ELSE 1 END, 'p' || i,
                            CASE WHEN i <= {held} THEN 10 ELSE 11 END, 'active' FROM n;
                     UPDATE project SET workspace_id = 1 WHERE owner_id = 10;"
                ))
                .unwrap();
            let q = ListQuery {
                model: "Project".into(),
                limit: Some(list::MAX_LIMIT),
                ..Default::default()
            };
            let plain = walk(&mut sb, &schema, &q, &roles, true, &caller, Strategy::Plain).unwrap();
            let cand = walk(
                &mut sb,
                &schema,
                &q,
                &roles,
                true,
                &caller,
                Strategy::Candidates,
            )
            .unwrap();
            assert_eq!(plain.1, vec![vec![V::Int(held)]], "{held}: total");
            assert_eq!(plain, cand, "{held}");
        }
    }
}

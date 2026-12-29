//! Both list strategies return the same: for every caller and tenant of a
//! world, every model, and a spread of list requests (page sizes, sorts each
//! way on every column, filters on values the world holds), the rows of
//! every page, cursor by cursor, and the totals of [`Strategy::Plain`] and
//! [`Strategy::Candidates`] are compared. The related records of each record
//! are compared with a list of them on their own.

use crate::sandbox::{Sandbox, V};
use anyhow::{Context, Result};
use proton_core::cases::{self, Suite};
use proton_core::contract::{self, Bind, ColumnType, Plan};
use proton_core::list::{
    self, Cursor, Filter, ListQuery, ListSql, Op, Sort, Strategy, Summary, Value,
};
use proton_core::schema::{FieldType, Model, Scalar, Schema};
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
    /// Record `id` of a world, as a row gives its id.
    fn id(&self, id: i64) -> V;
    /// What an id is stored as.
    fn id_type(&self) -> &'static str;
    /// The rows of `plan`, with its values in place as literals.
    fn planned(&mut self, plan: &Plan) -> Result<Vec<Vec<V>>> {
        let sql = contract::placeholders(&plan.sql, plan.dialect, |n| {
            literal(&plan.binds[n - 1], self)
        });
        self.rows(&sql, &[])
    }
}

/// A bound value as a literal, of the type Atom binds it with.
fn literal(b: &Bind, db: &(impl Db + ?Sized)) -> String {
    let quoted = |t: &str| format!("'{}'", t.replace('\'', "''"));
    let text = match (&b.value, b.ty) {
        (Some(Value::Int(i)), ColumnType::Id) => match db.id(*i) {
            V::Text(id) => quoted(&id),
            _ => i.to_string(),
        },
        (None, _) => "NULL".into(),
        (Some(Value::Int(i)), _) => i.to_string(),
        (Some(Value::Bool(v)), _) => db.dialect().bool_lit(*v).into(),
        (Some(Value::Text(t)), _) => quoted(t),
    };
    if db.dialect() == Dialect::Sqlite {
        return text;
    }
    let ty = match b.ty {
        ColumnType::Id => db.id_type(),
        ColumnType::Scalar { scalar } => match scalar {
            Scalar::Bool => "boolean",
            Scalar::Uuid => "uuid",
            Scalar::Json => "jsonb",
            Scalar::Text => "text",
            _ => "bigint",
        },
        _ => "text",
    };
    format!("({text})::{ty}")
}

impl Db for Sandbox {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn id(&self, id: i64) -> V {
        V::Int(id)
    }

    fn id_type(&self) -> &'static str {
        "INTEGER"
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

/// Whether a list may be sorted on `field` of `m`: JSON has no order.
fn sorts(m: &Model, field: &str) -> bool {
    let json = FieldType::Scalar {
        scalar: Scalar::Json,
    };
    m.fields[field].ty != json
}

/// The fields of `m` a list may filter and sort on: its own columns.
fn columns(m: &Model) -> Vec<&str> {
    m.fields
        .values()
        .filter(|f| !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles))
        .map(|f| f.name.as_str())
        .collect()
}

/// The page sizes tried on the whole list, the largest last.
const SIZES: [u32; 4] = [1, 2, 3, list::MAX_LIMIT];

/// The requests tried on `m`: page sizes, each sort each way, and filters
/// on up to two values of each column found in `db`.
fn requests(db: &mut dyn Db, m: &Model) -> Result<Vec<ListQuery>> {
    let base = |limit: u32| ListQuery {
        model: m.name.clone(),
        limit: Some(limit),
        ..Default::default()
    };
    let mut out: Vec<ListQuery> = SIZES.into_iter().map(base).collect();
    for f in columns(m) {
        // Words the records have, over every field that is searched.
        if m.searched().any(|s| s.name == m.fields[f].name) {
            let column = ident(&m.fields[f].column);
            let found = db.rows(
                &format!(
                    "SELECT DISTINCT {column} FROM {} WHERE {column} IS NOT NULL ORDER BY {column} LIMIT 2",
                    ident(&m.table)
                ),
                &[],
            )?;
            for v in found.iter().filter_map(|r| r.first().and_then(to_value)) {
                if let Value::Text(text) = v {
                    let mut q = base(2);
                    let words: Vec<&str> = text.split_whitespace().take(3).collect();
                    q.search = Some(words.join(" ").to_uppercase());
                    out.push(q);
                }
            }
        }
        for desc in [false, true].into_iter().filter(|_| sorts(m, f)) {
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
                filters: Vec::new(),
            });
            out.push(q);
        }
        // What has no order is compared with nothing.
        if !sorts(m, f) {
            continue;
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
                    filters: Vec::new(),
                });
                // Sorted on another column, so the filter and the sort meet.
                q.sort = (columns(m).into_iter().find(|g| *g != f && sorts(m, g))).map(|g| Sort {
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
    grouped(db, schema, &q, roles, member, caller, strategy, &pages)?;
    Ok((pages, count.unwrap_or_default()))
}

/// The groups of `q` by each of its first fields are those of its `pages`.
#[allow(clippy::too_many_arguments)]
fn grouped(
    db: &mut dyn Db,
    schema: &Schema,
    q: &ListQuery,
    roles: &std::collections::BTreeSet<String>,
    member: bool,
    caller: &[(String, V)],
    strategy: Strategy,
    pages: &[Rows],
) -> Result<()> {
    // `id`, and the two after it.
    for (i, f) in schema.models[&q.model].fields.values().take(2).enumerate() {
        let of = Summary {
            model: q.model.clone(),
            filters: q.filters.clone(),
            search: q.search.clone(),
            by: vec![f.name.clone()],
            limit: Some(list::MAX_LIMIT),
            ..Summary::default()
        };
        // JSON and sets make no groups; the kind of a caller has a column.
        let Ok(l) = list::summary_using(
            schema,
            &of,
            Some(roles),
            Some(member),
            db.dialect(),
            strategy,
        ) else {
            return Ok(());
        };
        let mut params = caller.to_vec();
        params.extend(l.params.iter().map(|(n, v)| (n.clone(), from_value(v))));
        // PostgreSQL's come as text.
        let plain = |v: &V| match v {
            V::Null => "null".to_string(),
            V::Int(n) => n.to_string(),
            V::Text(t) => t.clone(),
            V::Bool(b) => b.to_string(),
        };
        let mut found: Vec<(String, String)> = (db.rows(&l.sql, &params)?.iter())
            .map(|r| (plain(&r[0]), plain(&r[1])))
            .collect();
        let mut expected = std::collections::BTreeMap::<String, i64>::new();
        for row in pages.iter().flatten() {
            *expected.entry(plain(&row[i + 1])).or_default() += 1;
        }
        let expected = expected.into_iter().map(|(of, n)| (of, n.to_string()));
        let expected: Vec<(String, String)> = expected.collect();
        found.sort();
        anyhow::ensure!(
            found == expected,
            "{strategy:?}: the groups of {} by {} are {found:?}, and its records make {expected:?}",
            serde_json::to_string(&q).unwrap_or_default(),
            f.name
        );
        if matches!(f.ty, FieldType::PrincipalRef) {
            return Ok(());
        }
    }
    Ok(())
}

/// The ids `q` gives in its order, asked at once: the list without a sort,
/// with one put around it. The pages of `q` have to give the same.
fn sorted(
    db: &mut dyn Db,
    schema: &Schema,
    q: &ListQuery,
    roles: &std::collections::BTreeSet<String>,
    member: bool,
    caller: &[(String, V)],
) -> Result<Option<Vec<V>>> {
    let Some(sort) = &q.sort else {
        return Ok(None);
    };
    let whole = ListQuery {
        sort: None,
        limit: Some(list::MAX_LIMIT),
        ..q.clone()
    };
    let d = db.dialect();
    let l = list::list_using(
        schema,
        &whole,
        Some(roles),
        Some(member),
        d,
        Strategy::Plain,
    )
    .map_err(anyhow::Error::msg)?;
    let mut params = caller.to_vec();
    params.extend(l.params.iter().map(|(n, v)| (n.clone(), from_value(v))));
    let (by, dir) = (ident(&sort.field), if sort.desc { " DESC" } else { "" });
    let rows = db.rows(
        &format!(
            "SELECT o.id FROM (\n{}\n) o ORDER BY (o.{by}) IS NULL, o.{by}{dir}, o.id{dir}",
            l.sql
        ),
        &params,
    )?;
    Ok(Some(rows.into_iter().filter_map(|mut r| r.pop()).collect()))
}

/// The related records of `m`'s records that differ from what lists of them
/// say, by `strategy`: for each set and reverse, the first two of each
/// record, in the order of a field. `None` for what the caller sees none of.
fn owned(
    db: &mut dyn Db,
    schema: &Schema,
    m: &Model,
    roles: &std::collections::BTreeSet<String>,
    member: bool,
    caller: &[(String, V)],
    strategy: Strategy,
) -> Result<Vec<(String, String, String)>> {
    let d = db.dialect();
    let (roles, member) = (Some(roles), Some(member));
    let ids = |rows: Rows| -> Vec<V> { rows.into_iter().map(|mut r| r.remove(0)).collect() };
    let run = |db: &mut dyn Db, l: ListSql, parents: &[V]| -> Result<Rows> {
        let mut params = caller.to_vec();
        params.extend(l.params.iter().map(|(n, v)| (n.clone(), from_value(v))));
        let text: Vec<_> = (parents.iter().filter_map(to_value))
            .map(|v| match v {
                Value::Int(i) => i.to_string(),
                Value::Text(t) => t,
                Value::Bool(b) => b.to_string(),
            })
            .collect();
        params.push(("parents".into(), V::Text(serde_json::to_string(&text)?)));
        db.rows(&l.sql, &params)
    };
    let one = |field: &str, op, value| Filter {
        field: field.into(),
        op,
        value,
        values: Vec::new(),
        filters: Vec::new(),
    };
    let all = |model: &str, filters| ListQuery {
        model: model.into(),
        filters,
        limit: Some(list::MAX_LIMIT),
        ..Default::default()
    };
    let list = |q: &ListQuery| {
        list::list_using(schema, q, roles, member, d, Strategy::Plain).map_err(anyhow::Error::msg)
    };
    let mut out = Vec::new();
    let sets = m.fields.values().filter_map(|f| match &f.ty {
        FieldType::Many { target, .. } => Some((&f.name, target)),
        _ => None,
    });
    let reverses = m.reverses.iter().map(|(n, r)| (n, &r.target));
    let fields: Vec<_> = sets.chain(reverses).collect();
    if fields.is_empty() {
        return Ok(out);
    }
    let owners = ids(run(db, list(&all(&m.name, Vec::new()))?, &[])?);
    if owners.is_empty() {
        return Ok(out);
    }
    // The worlds number their records, in an app for Atom too, whose own ids
    // are UUIDs.
    let mut numbered = schema.clone();
    if matches!(owners[0], V::Int(_)) {
        numbered.runtime = proton_core::Runtime::Proton;
    }
    for (field, target) in fields {
        let of = &schema.models[target];
        let sort = (columns(of).into_iter().find(|f| sorts(of, f))).map(|f| Sort {
            field: f.into(),
            desc: true,
        });
        let mut q = all(target, Vec::new());
        q.sort = sort;
        let mut two = q.clone();
        two.limit = Some(2);
        let l = list::related_using(&numbered, (m, field), &two, roles, member, d, strategy)
            .map_err(anyhow::Error::msg)?;
        let got = run(db, l, &owners)?;
        // Whose set the caller may see, and what is in it by its own table.
        let seen = match m.reverses.contains_key(field) {
            true => owners.clone(),
            false => {
                let filled = all(&m.name, vec![one(field, Op::NotNull, None)]);
                ids(run(db, list(&filled)?, &[])?)
            }
        };
        for owner in &owners {
            let its: Vec<V> = (got.iter().filter(|r| r[0] == *owner))
                .map(|r| r[1].clone())
                .collect();
            let mut right = q.clone();
            let mut members = None;
            match m.reverses.get(field) {
                Some(r) => right.filters.push(one(&r.field, Op::Eq, to_value(owner))),
                None => {
                    let FieldType::Many {
                        through,
                        self_column,
                        target_column,
                        ..
                    } = &m.fields[field].ty
                    else {
                        unreachable!("only sets are left")
                    };
                    let sql = format!(
                        "SELECT {} FROM {} WHERE {} = :own",
                        ident(target_column),
                        ident(&schema.models[through].table),
                        ident(self_column)
                    );
                    members = Some(ids(db.rows(&sql, &[("own".into(), owner.clone())])?));
                }
            }
            let mut right = ids(run(db, list(&right)?, &[])?);
            right.retain(|id| {
                seen.contains(owner) && members.as_ref().is_none_or(|of| of.contains(id))
            });
            right.truncate(2);
            if its != right {
                out.push((
                    format!("{field} of {owner:?}"),
                    format!("{right:?}"),
                    format!("{strategy:?}: {its:?}"),
                ));
            }
        }
    }
    Ok(out)
}

/// How many requests were compared, how many of them the strategies run
/// differently (the rest fall back to the same SQL), and those whose results
/// differ.
#[derive(Debug, Default, Serialize)]
pub struct Compared {
    pub requests: usize,
    /// Requests that list something.
    pub found: usize,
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
        let mut params = vec![
            ("caller".to_string(), V::Int(req.caller.id)),
            ("caller_kind".to_string(), V::Text(kind.into())),
            ("tenant".to_string(), tenant.map_or(V::Null, V::Int)),
            ("now".to_string(), V::Int(suite.now)),
        ];
        params.extend(req.clock.params().map(|(n, v)| (n, V::Int(v))));
        for (m, qs) in models.iter().zip(&asked) {
            // Filters and sorts only take away or reorder what the whole list
            // has: where that is empty, the page sizes say it all.
            let whole = &qs[SIZES.len() - 1];
            let some = walk(
                db,
                schema,
                whole,
                &roles,
                req.member,
                &params,
                Strategy::Plain,
            )?;
            let tried = match some.0.iter().any(|page| !page.is_empty()) {
                true => qs.len(),
                false => SIZES.len(),
            };
            for by in [Strategy::Plain, Strategy::Candidates] {
                for (what, a, b) in owned(db, schema, m, &roles, req.member, &params, by)? {
                    out.push(ListDiff {
                        seed: 0,
                        caller: caller.clone(),
                        tenant,
                        model: m.name.clone(),
                        query: String::new(),
                        what,
                        plain: a,
                        candidates: b,
                    });
                }
            }
            for q in &qs[..tried] {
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
                let found = plain.0.iter().any(|p| !p.is_empty());
                compared.found += usize::from(found);
                compared.rewritten += usize::from(rewritten);
                compared.rewritten_found += usize::from(rewritten && found);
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
                if let Some(right) = sorted(db, schema, q, &roles, req.member, &params)? {
                    let paged: Vec<V> = (plain.0.iter().flatten())
                        .filter_map(|row| row.first().cloned())
                        .collect();
                    if paged != right {
                        diff("order".into(), format!("{paged:?}"), format!("{right:?}"));
                    }
                }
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

    /// Docs that grants alone let through, and notes that are open or granted.
    fn shared() -> Schema {
        let c = proton_core::schema::compile(&[
            proton_core::Source {
                name: "schema/app.cedarschema".into(),
                text: "@tenant entity Shop { name: String, member: Role };
                    entity User;
                    entity Doc in [Shop] { shop: Shop };
                    entity Note in [Shop] { shop: Shop, open: Bool };"
                    .into(),
            },
            proton_core::Source {
                name: "schema/access.cedar".into(),
                text: "@grant(\"doc_viewer\")
                    permit (principal in ?principal, action == Action::\"read\", resource is Doc in ?resource);
                    @grant(\"note_viewer\")
                    permit (principal in ?principal, action == Action::\"read\", resource is Note in ?resource);
                    permit (principal, action == Action::\"read\", resource is Note) when { resource.open };"
                    .into(),
            },
        ]);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    /// 12,000 docs and notes in shop 1, a note in four open, and some in
    /// another. User 10 is granted 10,001 of each, user 11 three, 12 none.
    /// `ANALYZE` names its tables: alone, it locks those of the other tests in
    /// the same PostgreSQL database until the batch ends, and can deadlock.
    const SHARED: &str = "
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 12100)
        INSERT INTO doc (id, shop_id) SELECT i, CASE WHEN i > 12000 THEN 2 ELSE 1 END FROM n;
        INSERT INTO note (id, shop_id, open) SELECT id, shop_id, id % 4 = 0 FROM doc;
        INSERT INTO grants (id, tenant_id, \"grant\", principal_kind, principal_id, resource_type, resource_id)
        SELECT id, 1, 'doc_viewer', 'user', 10, 'Doc', id FROM doc WHERE id <= 10001
        UNION ALL SELECT 20000 + id, 1, 'note_viewer', 'user', 10, 'Note', id FROM doc WHERE id <= 10001
        UNION ALL SELECT 40000 + id, 1, 'doc_viewer', 'user', 11, 'Doc', id FROM doc WHERE id IN (7, 8, 9)
        UNION ALL SELECT 60000 + id, 1, 'note_viewer', 'user', 11, 'Note', id FROM doc WHERE id IN (7, 8, 9);
        CREATE INDEX doc_shop ON doc (shop_id);
        CREATE INDEX note_shop ON note (shop_id);
        CREATE INDEX grants_principal ON grants (principal_id);
        ANALYZE doc; ANALYZE note; ANALYZE grants;";

    fn shared_with(caller: i64) -> Vec<(String, V)> {
        vec![
            ("caller".to_string(), V::Int(caller)),
            ("caller_kind".to_string(), V::Text("user".into())),
            ("tenant".to_string(), V::Int(1)),
            ("now".to_string(), V::Int(0)),
        ]
    }

    /// Granted few records or most of them, both ways list and count the same.
    fn both_ways_agree_on_grants(db: &mut dyn Db, schema: &Schema) {
        let roles = std::collections::BTreeSet::from(["member".to_string()]);
        for (caller, model, total) in [
            (10, "Doc", 10_001),
            (11, "Doc", 3),
            (12, "Doc", 0),
            // Every fourth is open: 2,500 of those granted, 500 past them.
            (10, "Note", 10_501),
            (11, "Note", 3_002),
            (12, "Note", 3_000),
        ] {
            let q = ListQuery {
                model: model.into(),
                limit: Some(list::MAX_LIMIT),
                ..Default::default()
            };
            let mut by = |s| walk(db, schema, &q, &roles, true, &shared_with(caller), s).unwrap();
            let (plain, cand) = (by(Strategy::Plain), by(Strategy::Candidates));
            // PostgreSQL's values come back as text.
            let counted = match &cand.1[0][0] {
                V::Text(n) => n.parse().unwrap(),
                V::Int(n) => *n,
                other => panic!("{other:?}"),
            };
            assert_eq!(counted, total, "{caller} {model}: total");
            assert_eq!(plain, cand, "{caller} {model}");
        }
    }

    #[test]
    fn both_ways_agree_on_many_grants_on_sqlite() {
        let schema = shared();
        let mut sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.conn.execute_batch(SHARED).unwrap();
        both_ways_agree_on_grants(&mut sb, &schema);
    }

    /// And PostgreSQL hashes the granted ids where it reads the whole tenant,
    /// however many there are, but finds a few records by them: its plan of
    /// the total says so, however busy the machine.
    #[test]
    #[ignore = "needs Docker, or PROTON_TEST_PG with a Postgres address"]
    fn both_ways_agree_on_many_grants_on_postgres() {
        let schema = shared();
        let url = crate::pg::local_url().unwrap();
        let mut sb =
            crate::pg::PgSandbox::new(Some(&url), &loose_ddl(&schema, Dialect::Postgres)).unwrap();
        sb.batch(SHARED).unwrap();
        both_ways_agree_on_grants(&mut sb, &schema);

        let roles = std::collections::BTreeSet::from(["member".to_string()]);
        let mut plan = |caller: i64, model: &str| {
            let q = ListQuery {
                model: model.into(),
                ..Default::default()
            };
            let l = list::list(&schema, &q, Some(&roles), Dialect::Postgres).unwrap();
            let rows = sb
                .rows(
                    &format!("EXPLAIN (ANALYZE, TIMING OFF) {}", l.count_sql),
                    &shared_with(caller),
                )
                .unwrap();
            let lines = rows.iter().map(|r| format!("{:?}", r[0]));
            lines.collect::<Vec<_>>()
        };
        for model in ["Doc", "Note"] {
            let plan = plan(10, model);
            let hashed = plan.iter().any(|l| l.contains("(id = (hashed SubPlan"));
            assert!(hashed, "{}", plan.join("\n"));
        }
        // Three of 12,000: the shop's docs are not gone through.
        let few = plan(11, "Doc");
        let read = few.iter().filter_map(|line| {
            let actual = line.split("(actual rows=").nth(1)?;
            actual.split(['.', ' ']).next()?.parse::<i64>().ok()
        });
        assert!(
            read.max().is_some_and(|most| most < 100),
            "{}",
            few.join("\n")
        );
    }

    /// A rule of more alternatives than SQLite takes terms in one compound
    /// `SELECT` (500) is read in order: it lists, and lists the same.
    #[test]
    fn a_rule_of_many_alternatives_lists_on_sqlite() {
        let fields: Vec<String> = (0..501).map(|i| format!("u{i}: User")).collect();
        let alternatives: Vec<String> = (0..501)
            .map(|i| {
                format!(
                    "permit (principal, action == Action::\"read\", resource is Doc) when {{ resource.u{i} == principal }};"
                )
            })
            .collect();
        let c = proton_core::schema::compile(&[
            proton_core::Source {
                name: "schema/app.cedarschema".into(),
                text: format!(
                    "@tenant entity Shop {{ name: String, member: Role }};\nentity User;\nentity Doc in [Shop] {{ shop: Shop, {} }};",
                    fields.join(", ")
                ),
            },
            proton_core::Source {
                name: "schema/access.cedar".into(),
                text: alternatives.join("\n"),
            },
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let mut sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.conn
            .execute_batch(
                "INSERT INTO doc (id, shop_id, u7_id) VALUES (1, 1, 10), (2, 1, 11), (3, 2, 10);",
            )
            .unwrap();
        let roles = std::collections::BTreeSet::from(["member".to_string()]);
        let caller = vec![
            ("caller".to_string(), V::Int(10)),
            ("caller_kind".to_string(), V::Text("user".into())),
            ("tenant".to_string(), V::Int(1)),
            ("now".to_string(), V::Int(0)),
        ];
        let q = ListQuery {
            model: "Doc".into(),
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
        // Doc 1 alone: doc 2 is another's, doc 3 in another shop.
        assert_eq!(plain.0[0].len(), 1, "{:?}", plain.0);
        assert_eq!(plain.0[0][0][0], V::Int(1));
        assert_eq!(plain, cand);
    }

    /// On SQLite the half of a list that does not apply is not run: a caller
    /// holding nothing among 50,000 projects of its workspace costs far fewer
    /// steps than reading them (where the owner column is indexed, as the
    /// rule needs).
    #[test]
    fn sqlite_skips_the_half_that_does_not_apply() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.conn
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50000)
                 INSERT INTO project (id, workspace_id, name, owner_id, status)
                 SELECT i, 1, 'p' || i, 11, 'active' FROM n;
                 -- What the advice on indexes asks of the owner rule.
                 CREATE INDEX project_owner ON project (owner_id);",
            )
            .unwrap();
        let roles = std::collections::BTreeSet::from(["nobody".to_string()]);
        let q = ListQuery {
            model: "Project".into(),
            ..Default::default()
        };
        let l = list::list_using(
            &schema,
            &q,
            Some(&roles),
            Some(true),
            Dialect::Sqlite,
            Strategy::Candidates,
        )
        .unwrap();
        let mut stmt = sb.conn.prepare(&l.sql).unwrap();
        let params: Vec<(&str, Sq)> = vec![
            (":caller", Sq::Integer(10)),
            (":caller_kind", Sq::Text("user".into())),
            (":tenant", Sq::Integer(1)),
        ];
        let refs: Vec<(&str, &dyn rusqlite::ToSql)> = params
            .iter()
            .filter(|(n, _)| crate::sandbox::uses(&l.sql, n))
            .map(|(n, v)| (*n, v as &dyn rusqlite::ToSql))
            .collect();
        let found = stmt
            .query(refs.as_slice())
            .unwrap()
            .mapped(|_| Ok(()))
            .count();
        let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
        assert_eq!(found, 0);
        assert!(
            steps < 5_000,
            "{steps} steps: the half that does not apply ran"
        );
    }

    #[test]
    fn unassigned_devices_do_not_force_a_fleet_scan() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/device-fleets");
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
        sb.conn
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<50000)
             INSERT INTO device (id,tenant_id) SELECT i,1 FROM n;
             CREATE INDEX fleet_devices ON device(fleet_id);
             ANALYZE;",
            )
            .unwrap();
        let q = ListQuery {
            model: "Device".into(),
            ..Default::default()
        };
        let roles = std::collections::BTreeSet::from(["member".to_string()]);
        let l = list::list_using(
            &schema,
            &q,
            Some(&roles),
            Some(true),
            Dialect::Sqlite,
            Strategy::Candidates,
        )
        .unwrap();
        let mut stmt = sb.conn.prepare(&l.sql).unwrap();
        let params = rusqlite::named_params! {":tenant": 1, ":caller": 10, ":caller_kind":"human", ":now": 0};
        assert!(stmt.query(params).unwrap().next().unwrap().is_none());
        let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
        assert!(steps < 5000, "{steps} steps for a caller with no grants");
    }

    /// Pages of a sort by a field that may be empty, with an index on it and
    /// without: wherever a page ends, they are in the order of one query.
    #[test]
    fn a_sort_by_an_optional_field_keeps_its_order_over_pages() {
        for index in ["", "@indexes(\"shop, due\")"] {
            let source = |name: &str, text: String| proton_core::Source {
                name: name.into(),
                text,
            };
            let c = proton_core::schema::compile(&[
                source(
                    "schema/app.cedarschema",
                    format!(
                        "@tenant entity Shop {{ name: String, member: Role }};\nentity User;\n{index}\nentity Doc in [Shop] {{ shop: Shop, owner: User, due?: Long }};"
                    ),
                ),
                source(
                    "schema/access.cedar",
                    "permit (principal, action == Action::\"read\", resource is Doc) when { resource.owner == principal };".into(),
                ),
            ]);
            let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
            let mut sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
            // Twelve of the caller's: five without a value, and others twice.
            sb.conn
                .execute_batch(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 14)
                     INSERT INTO doc (id, shop_id, owner_id, due)
                     SELECT i, 1, CASE WHEN i > 12 THEN 11 ELSE 10 END,
                            CASE WHEN i % 5 IN (0, 3) OR i = 1 THEN NULL ELSE i % 4 END FROM n;",
                )
                .unwrap();
            let roles = std::collections::BTreeSet::from(["member".to_string()]);
            let caller = vec![
                ("caller".to_string(), V::Int(10)),
                ("caller_kind".to_string(), V::Text("user".into())),
                ("tenant".to_string(), V::Int(1)),
                ("now".to_string(), V::Int(0)),
            ];
            for (desc, limit) in [false, true]
                .into_iter()
                .flat_map(|d| (1..=13).map(move |l| (d, l)))
            {
                let q = ListQuery {
                    model: "Doc".into(),
                    limit: Some(limit),
                    sort: Some(Sort {
                        field: "due".into(),
                        desc,
                    }),
                    ..Default::default()
                };
                let right = sorted(&mut sb, &schema, &q, &roles, true, &caller)
                    .unwrap()
                    .unwrap();
                assert_eq!(right.len(), 12);
                for strategy in [Strategy::Plain, Strategy::Candidates] {
                    let (pages, _) =
                        walk(&mut sb, &schema, &q, &roles, true, &caller, strategy).unwrap();
                    let paged: Vec<V> = pages.concat().iter().map(|r| r[0].clone()).collect();
                    assert_eq!(
                        paged, right,
                        "{index} {strategy:?} desc {desc}, {limit} a page"
                    );
                }
            }
        }
    }

    /// On 100,000 records, the first page of a sorted list and one half way
    /// down are read off an index, not sorted: PostgreSQL's plan says so,
    /// however busy the machine. `ROWS` asks for more, and prints the times.
    #[test]
    #[ignore = "needs Docker, or PROTON_TEST_PG with a Postgres address"]
    fn a_sorted_list_reads_an_index() {
        let c = proton_core::schema::compile(&[
            proton_core::Source {
                name: "schema/app.cedarschema".into(),
                text: "@tenant entity Shop { name: String, member: Role };
                    entity User;
                    @indexes(\"shop, name; shop, due\")
                    entity Doc in [Shop] { shop: Shop, name: String, due?: Long };"
                    .into(),
            },
            proton_core::Source {
                name: "schema/access.cedar".into(),
                text: "permit (principal, action == Action::\"read\", resource is Doc)
                    when { principal in resource.shop.member };"
                    .into(),
            },
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let rows = std::env::var("ROWS").map_or(100_000, |n| n.parse::<i64>().expect("a number"));
        let url = crate::pg::local_url().unwrap();
        let mut sb =
            crate::pg::PgSandbox::new(Some(&url), &loose_ddl(&schema, Dialect::Postgres)).unwrap();
        sb.batch(&format!(
            "INSERT INTO doc (id, shop_id, name, due)
             SELECT i, 1, 'n' || lpad((i * 7919 % {rows})::text, 9, '0'),
                    CASE WHEN i % 3 = 0 THEN NULL ELSE i * 31 % {rows} END
             FROM generate_series(1::bigint, {rows}) i;
             CREATE INDEX ON doc (shop_id, name);
             CREATE INDEX ON doc (shop_id, due);
             ANALYZE doc;"
        ))
        .unwrap();
        let roles = std::collections::BTreeSet::from(["member".to_string()]);
        let half = Value::Text(format!("n{:09}", rows / 2));
        let after = |sort: Option<Value>| {
            Some(Cursor {
                sort,
                id: Value::Int(rows / 2),
            })
        };
        for (field, after) in [
            ("name", None),
            ("name", after(Some(half))),
            ("due", None),
            ("due", after(Some(Value::Int(rows / 2)))),
            ("due", after(None)),
        ] {
            for desc in [false, true] {
                let q = ListQuery {
                    model: "Doc".into(),
                    limit: Some(50),
                    after: after.clone(),
                    sort: Some(Sort {
                        field: field.into(),
                        desc,
                    }),
                    ..Default::default()
                };
                let l = list::list(&schema, &q, Some(&roles), Dialect::Postgres).unwrap();
                let sql =
                    list::inline(&l.sql, &l.params, Dialect::Postgres).replace(":tenant", "1");
                let plan = sb
                    .rows(&format!("EXPLAIN (ANALYZE, TIMING OFF) {sql}"), &[])
                    .unwrap();
                let plan: Vec<String> = plan.iter().map(|r| format!("{:?}", r[0])).collect();
                let read = plan.iter().filter_map(|line| {
                    let actual = line.split("(actual rows=").nth(1)?;
                    actual.split(['.', ' ']).next()?.parse::<i64>().ok()
                });
                assert!(
                    read.max().is_some_and(|most| most < 1_000),
                    "{field} desc {desc} after {after:?}\n{}",
                    plan.join("\n")
                );
                println!(
                    "{field} desc {desc} after {after:?}: {}",
                    plan.last().unwrap()
                );
            }
        }
    }
}

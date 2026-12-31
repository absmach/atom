//! List queries: the records of a model a caller may read, filtered,
//! sorted, paged and joined without revealing what the caller may not read.
//!
//! - Only records the read rule allows are listed (the same filter as for
//!   one record).
//! - A field with a read rule of its own comes back only where that rule
//!   allows (NULL elsewhere), and filters and sorts on it only see those
//!   values, so neither can be used to learn a hidden value.
//! - A joined record comes along only where its own read rule allows.
//! - Pages follow a keyset cursor (the last row's sort value and id), so
//!   they stay stable as rows are added.

use crate::api::{self, Kind};
use crate::policy::{Action, Target};
use crate::schema::{FieldType, Model, Schema, EXACT};
use crate::sql::{self, ident, kind_column, Dialect};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::BTreeSet;

pub const DEFAULT_LIMIT: u32 = 50;

/// How a list finds the records the caller may read. Both return the same
/// rows, page by page, and the same totals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// Start from what the caller holds (grants, sets, own columns) and check
    /// the read rule on those records; read the tenant's records in order
    /// only where the caller may read the whole tenant. Falls back to
    /// [`Strategy::Plain`] where some part of the rule has no such start.
    #[default]
    Candidates,
    /// Check the read rule on the records in order until the page is full.
    Plain,
}
pub const MAX_LIMIT: u32 = 1000;

/// How many related records come with each record, unless the query says.
pub const RELATED_LIMIT: u32 = 10;
/// The most records one query may ask for, its related ones included.
pub const MAX_RECORDS: u64 = 10_000;
/// How many references a field may follow, and how deep related records nest.
pub const MAX_STEPS: usize = 4;
/// How many times one query may ask for related records, at all its levels.
pub const MAX_RELATED: usize = 20;
/// How many ids of a set come with each record. A set with as many may hold
/// more: `/app/members` pages through them.
pub const SET_LIMIT: u64 = 100;
/// The most ids of sets one query may ask for.
pub const MAX_SET_IDS: u64 = 100_000;
/// The column that says whose a related record is: no field has such a name.
pub const PARENT: &str = "#parent";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ListQuery {
    pub model: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// Words to find: each must be in some text field the caller may read,
    /// in capitals or not.
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub sort: Option<Sort>,
    /// Reference fields whose records come along, `service.owner` over two.
    #[serde(default)]
    pub joins: Vec<String>,
    /// The fields to return, another record's as `service.name`, which joins
    /// it; none for all. The id and the field of the sort always come, for the next page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// Records that belong to each record, a few of each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Related>,
    /// Sets whose members come with each record, by id: the first
    /// [`SET_LIMIT`], or null where the caller may not read the set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub after: Option<Cursor>,
}

/// Records that belong to each record of a list: those in a set of it, or
/// those that reference it. What is asked of them holds for each record on
/// its own: the first three of each, say.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Related {
    /// The set or the reverse: `tags`, or `service.staff` where a reference
    /// leads to the record that has it.
    pub field: String,
    /// What the answer calls them; `field` without it.
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Sort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Related>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<String>,
    /// How many for each record: [`RELATED_LIMIT`] without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl Related {
    /// Its name in the answer.
    pub fn called(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.field)
    }

    /// Where the ids of the records that have it are, in the rows of a list.
    pub fn owners(&self) -> String {
        match self.field.rsplit_once('.') {
            Some((path, _)) => format!("{path}.id"),
            None => "id".into(),
        }
    }

    /// The model of the records that have it, for a list of `model`, and that
    /// of those it brings.
    pub fn models<'a>(
        &self,
        schema: &'a Schema,
        model: &str,
    ) -> Result<(&'a Model, &'a Model), String> {
        let mut at =
            (schema.models.get(model)).ok_or_else(|| format!("unknown model `{model}`"))?;
        let (path, field) = match self.field.rsplit_once('.') {
            Some((path, field)) => (Some(path), field),
            None => (None, self.field.as_str()),
        };
        for step in path.into_iter().flat_map(|p| p.split('.')) {
            at = &schema.models[referenced(at, step)?];
        }
        let brings = match (at.reverses.get(field), at.fields.get(field).map(|f| &f.ty)) {
            (Some(r), _) => &r.target,
            (_, Some(FieldType::Many { target, .. })) => target,
            (_, None) => return Err(format!("{} has no field `{field}`", at.name)),
            _ => {
                return Err(format!(
                    "{}.{field} is no set and no reverse: `related` brings the records of one",
                    at.name
                ))
            }
        };
        Ok((at, &schema.models[brings]))
    }

    /// What it asks of the records of `model`.
    pub fn of(&self, model: &str) -> ListQuery {
        ListQuery {
            model: model.into(),
            filters: self.filters.clone(),
            search: self.search.clone(),
            sort: self.sort.clone(),
            joins: self.joins.clone(),
            fields: self.fields.clone(),
            related: self.related.clone(),
            sets: self.sets.clone(),
            limit: Some(self.limit.unwrap_or(RELATED_LIMIT)),
            after: None,
        }
    }
}

/// How many records `related` may bring for one record, itself included, how
/// deep they nest, and how many times they are asked for.
fn size(related: &[Related]) -> (u64, usize, usize) {
    let (mut most, mut deep, mut times) = (1u64, 0, related.len());
    for r in related {
        let limit = r.limit.unwrap_or(RELATED_LIMIT).clamp(1, MAX_LIMIT);
        let (each, under, more) = size(&r.related);
        most = most.saturating_add(each.saturating_mul(limit.into()));
        deep = deep.max(under + 1);
        times += more;
    }
    (most, deep, times)
}

/// How many ids of sets come with one record, those of the records that
/// `related` brings included, and how many sets are asked for.
fn members(sets: &[String], related: &[Related]) -> (u64, usize) {
    let (mut ids, mut times) = (SET_LIMIT.saturating_mul(sets.len() as u64), sets.len());
    for r in related {
        let limit = r.limit.unwrap_or(RELATED_LIMIT).clamp(1, MAX_LIMIT);
        let (each, more) = members(&r.sets, &r.related);
        ids = ids.saturating_add(each.saturating_mul(limit.into()));
        times += more;
    }
    (ids, times)
}

/// The records a caller may read, in groups and added up: how many, and of
/// the values they may read the sum, the average, the least and the most.
/// Hidden values are in no sum, and their records in the group of those
/// without one.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Summary {
    pub model: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub search: Option<String>,
    /// One group for each of their values, `service.name` through a
    /// reference; none for one group of all.
    #[serde(default)]
    pub by: Vec<String>,
    #[serde(default)]
    pub sum: Vec<String>,
    #[serde(default)]
    pub avg: Vec<String>,
    #[serde(default)]
    pub min: Vec<String>,
    #[serde(default)]
    pub max: Vec<String>,
    /// `count`, `sum.price`, or a field of `by`. By those in turn without it.
    #[serde(default)]
    pub sort: Option<Sort>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// In place of a field, for what a summary counts or adds up.
pub(crate) const COUNTED: &str = "()";

impl Summary {
    /// The records it is of, with the references its fields go through.
    pub fn records(&self) -> ListQuery {
        let fields = [&self.by, &self.sum, &self.avg, &self.min, &self.max];
        let through = fields
            .into_iter()
            .flatten()
            .filter_map(|f| f.split_once('.'));
        let joins: BTreeSet<&str> = through.map(|(reference, _)| reference).collect();
        ListQuery {
            model: self.model.clone(),
            filters: self.filters.clone(),
            search: self.search.clone(),
            joins: joins.into_iter().map(String::from).collect(),
            ..ListQuery::default()
        }
    }

    /// What it selects of `cols`, the columns of its records. An average is
    /// a sum and a number of values, for a runtime to divide: databases
    /// differ in what they make of it.
    fn select(
        &self,
        schema: &Schema,
        cols: &[(String, Column)],
        d: Dialect,
    ) -> Result<Vec<(String, Column)>, String> {
        let find = |name: &str| {
            let found = cols.iter().find(|(_, c)| c.name == name);
            let (sql, c) = found.ok_or_else(|| format!("{} has no field `{name}`", self.model))?;
            let expr = sql.strip_suffix(&format!(" AS {}", ident(name)));
            Ok::<_, String>((expr.unwrap_or(sql).to_string(), c))
        };
        // None is a record's id.
        let kind = |c: &Column| {
            let field = schema.models[&c.model].fields.get(&c.field);
            field.map_or(Some(Kind::Id(None)), |f| api::kind(f, true))
        };
        let mut out = Vec::new();
        let mut add = |expr: String, name: String, field: String, c: &Column| {
            let (model, masked) = (c.model.clone(), c.masked);
            out.push((
                expr,
                Column {
                    name,
                    model,
                    field,
                    masked,
                },
            ));
        };
        for name in &self.by {
            let (expr, c) = find(name)?;
            if !kind(c).is_some_and(Kind::compares) {
                return Err(format!("`{name}` is JSON, which makes no groups"));
            }
            add(expr, format!("by.{name}"), c.field.clone(), c);
        }
        let every = Column {
            name: String::new(),
            model: self.model.clone(),
            field: String::new(),
            masked: false,
        };
        add("count(*)".into(), "count".into(), COUNTED.into(), &every);
        let sum = |expr: &str| match d {
            Dialect::Postgres => format!("CAST(sum({expr}) AS bigint)"),
            Dialect::Sqlite => format!("sum({expr})"),
        };
        for (what, names) in [("sum", &self.sum), ("avg", &self.avg)] {
            for name in names {
                let (expr, c) = find(name)?;
                if !kind(c).is_some_and(Kind::sums) {
                    return Err(format!("`{name}` is no number to add up"));
                }
                add(sum(&expr), format!("{what}.{name}"), COUNTED.into(), c);
                if what == "avg" {
                    let of = format!("count({expr})");
                    add(of, format!("of.{name}"), COUNTED.into(), c);
                }
            }
        }
        for (what, names) in [("min", &self.min), ("max", &self.max)] {
            for name in names {
                let (expr, c) = find(name)?;
                if !kind(c).is_some_and(Kind::ranks) {
                    return Err(format!("`{name}` is no number or time"));
                }
                let expr = format!("{what}({expr})");
                add(expr, format!("{what}.{name}"), c.field.clone(), c);
            }
        }
        Ok(out)
    }

    /// The groups of the records that each of `ways` finds, one of which
    /// applies.
    fn sql(
        &self,
        select: &[(String, Column)],
        ways: &[(String, Vec<String>)],
        from: &str,
        d: Dialect,
    ) -> Result<String, String> {
        let columns: Vec<String> = select
            .iter()
            .map(|(expr, c)| format!("{expr} AS {}", ident(&c.name)))
            .collect();
        let columns = columns.join(",\n  ");
        let keys: Vec<String> = (1..=self.by.len()).map(|n| n.to_string()).collect();
        let group = match keys.is_empty() {
            true => String::new(),
            false => format!("\nGROUP BY {}", keys.join(", ")),
        };
        let each: Vec<String> = (ways.iter().enumerate())
            .map(|(i, (when, wh))| {
                let mut wh: Vec<String> = wh.iter().map(|w| format!("({w})")).collect();
                // SQLite runs a subquery whatever is asked of it outside.
                if !when.is_empty() && d == Dialect::Sqlite {
                    wh.insert(0, format!("({when})"));
                }
                let wh = wh.join("\n  AND ");
                let when = match when.as_str() {
                    "" => String::new(),
                    when => format!(" WHERE {when}"),
                };
                let groups = format!("SELECT {columns}\nFROM {from}\nWHERE {wh}{group}");
                format!("SELECT * FROM (\n{groups}\n) way{i}{when}")
            })
            .collect();
        let by = |name: &str, desc: bool| {
            let f = format!("x.{}", ident(name));
            let dir = if desc { " DESC" } else { "" };
            format!("({f}) IS NULL, {f}{dir}")
        };
        let mut order = Vec::new();
        if let Some(s) = &self.sort {
            let named = |c: &&(String, Column)| {
                c.1.name == s.field || c.1.name.strip_prefix("by.") == Some(&s.field)
            };
            let (_, c) = (select.iter().find(named))
                .ok_or_else(|| format!("`{}` is not in the summary to sort by", s.field))?;
            order.push(by(&c.name, s.desc));
        }
        order.extend(self.by.iter().map(|name| by(&format!("by.{name}"), false)));
        let order = match order.is_empty() {
            true => String::new(),
            false => format!("\nORDER BY {}", order.join(", ")),
        };
        let limit = self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let each = each.join("\nUNION ALL\n");
        Ok(format!("SELECT * FROM ({each}) x{order}\nLIMIT {limit}"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub field: String,
    pub op: Op,
    /// The value for comparisons; `values` for `in`.
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub values: Vec<Value>,
    /// For `has`: what one and the same related record must be, all of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// There is a record at the end of the path that the caller may read and
    /// that passes `filters`.
    Has,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    IsNull,
    NotNull,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Text(String),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub desc: bool,
}

/// Where the previous page ended: its last row's sort value (none when it
/// was NULL or there is no sort) and id.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    #[serde(default)]
    pub sort: Option<Value>,
    pub id: Value,
}

impl ListQuery {
    /// How many records a page holds.
    fn page(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    /// The most records it can bring, its related ones included.
    pub fn most(&self) -> u64 {
        size(&self.related).0.saturating_mul(self.page().into())
    }

    /// Refuses more related records than one query may ask for, before any is
    /// read.
    fn bounded(&self) -> Result<(), String> {
        let (_, deep, times) = size(&self.related);
        let (ids, sets) = members(&self.sets, &self.related);
        let times = times + sets;
        if deep > MAX_STEPS {
            return Err(format!("related records nest {MAX_STEPS} deep at most"));
        }
        if times > MAX_RELATED {
            return Err(format!(
                "a query asks for related records and sets {MAX_RELATED} times at most, not {times}"
            ));
        }
        let most = self.most();
        if times > 0 && most > MAX_RECORDS {
            return Err(format!(
                "this may bring {most} records, and {MAX_RECORDS} is the most: ask for smaller limits"
            ));
        }
        let ids = ids.saturating_mul(self.page().into());
        if ids > MAX_SET_IDS {
            return Err(format!(
                "this may bring {ids} ids of sets, and {MAX_SET_IDS} is the most: ask for a smaller limit"
            ));
        }
        Ok(())
    }

    /// What `after` holds for the page that follows `items`: none when they
    /// are the last ones.
    pub fn next(&self, items: &[Map<String, Json>]) -> Option<Json> {
        let last = items
            .last()
            .filter(|_| items.len() >= self.page() as usize)?;
        let mut next = Map::from_iter([("id".to_string(), last.get("id")?.clone())]);
        if let Some(sort) = self.sort.as_ref().filter(|s| s.field != "id") {
            // JavaScript rounds a number this large, and would come back to
            // the same record.
            let value = match last.get(&sort.field)? {
                Json::Number(n) if n.as_i64().is_some_and(|n| n.unsigned_abs() > EXACT as u64) => {
                    n.to_string().into()
                }
                value => value.clone(),
            };
            next.insert("sort".into(), value);
        }
        Some(Json::Object(next))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Column {
    /// The column's name in the result.
    pub name: String,
    pub model: String,
    pub field: String,
    /// NULL where the caller may not read the field.
    pub masked: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ListSql {
    pub sql: String,
    /// How many records the caller may read in all (filters applied, no
    /// page): the same rows as `sql`, counted.
    pub count_sql: String,
    /// The query's own parameters (`:f0`, `:after_id`, …); the caller's
    /// (`:caller`, `:caller_kind`, `:tenant`, `:now`, `:role_*`) come on top.
    pub params: Vec<(String, Value)>,
    pub columns: Vec<Column>,
    /// The column each filter parameter is compared with (`:f2` → the
    /// field at the end of its path; a member's id for a set or reverse),
    /// so a runtime binds it as that column's type.
    pub compared: Vec<(String, Column)>,
    /// The models the query reads besides its own: those its filter and
    /// search paths go through, and the records of a reverse it compares.
    /// A token that may not read one may not list this way.
    pub reached: BTreeSet<String>,
}

/// The model that the reference `field` of `m` leads to.
fn referenced<'a>(m: &'a Model, field: &str) -> Result<&'a str, String> {
    match &column_of(m, field)?.ty {
        FieldType::Ref { target } => Ok(target),
        _ => Err(format!("{}.{field} is not a reference to join", m.name)),
    }
}

/// A field with a column of its own (lists live in join tables).
fn column_of<'a>(m: &'a Model, field: &str) -> Result<&'a crate::schema::Field, String> {
    let f = m
        .fields
        .get(field)
        .ok_or_else(|| format!("{} has no field `{field}`", m.name))?;
    if matches!(f.ty, FieldType::Many { .. } | FieldType::Roles) {
        return Err(format!(
            "{}.{field} is a list; filter or sort on a column",
            m.name
        ));
    }
    Ok(f)
}

/// The records of a reverse (`tags`) the caller may read, as `a`, by a
/// reference they may read: `SELECT 1 FROM … WHERE …`.
fn children<'a>(
    schema: &'a Schema,
    r: &crate::schema::Reverse,
    a: &str,
    parent: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    outsider: &dyn Fn(&Model) -> bool,
) -> (&'a Model, String) {
    let n = &schema.models[&r.target];
    let mut read = sql::filter_on(
        schema,
        &r.target,
        &Target::Action(Action::Read),
        roles,
        d,
        a,
    );
    if outsider(n) {
        read = format!("1 = 0 AND ({read})");
    }
    if let Some(g) = sql::field_guard(schema, &r.target, &r.field, roles, d, a) {
        read = format!("({read}) AND ({g})");
    }
    let col = ident(&n.fields[&r.field].column);
    (
        n,
        format!(
            "SELECT 1 FROM {} {a} WHERE {a}.{col} = {parent}.id AND ({read})",
            ident(&n.table)
        ),
    )
}

/// The lookups from `m` (as the alias `from`) along `hops`, each into the records the
/// caller may read, by a field they may read: references, sets (some
/// member) and reverses (some record that references this one). Each is
/// `(guard, "EXISTS (SELECT … AND (read)")`, which `close` ends; with the
/// model reached and its alias.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn walk<'a>(
    schema: &'a Schema,
    (m, from): (&'a Model, &str),
    hops: &[&str],
    tag: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    outsider: &dyn Fn(&Model) -> bool,
    reached: &mut BTreeSet<String>,
) -> Result<(Vec<(Option<String>, String)>, &'a Model, String), String> {
    let (mut at, mut alias) = (m, from.to_string());
    let mut opens: Vec<(Option<String>, String)> = Vec::new();
    for (k, seg) in hops.iter().enumerate() {
        let next = format!("{tag}_{k}");
        if let Some(r) = at.reverses.get(*seg) {
            let (n, link) = children(schema, r, &next, &alias, roles, d, outsider);
            reached.insert(n.name.clone());
            opens.push((None, format!("EXISTS ({link}")));
            (at, alias) = (n, next);
            continue;
        }
        let rf = at
            .fields
            .get(*seg)
            .ok_or_else(|| format!("{} has no field `{seg}`", at.name))?;
        let target = match &rf.ty {
            FieldType::Ref { target } | FieldType::Many { target, .. } => target,
            _ => return Err(format!("{}.{seg} is no reference to follow", at.name)),
        };
        let n = &schema.models[target];
        reached.insert(n.name.clone());
        let mut read = sql::filter_on(
            schema,
            target,
            &Target::Action(Action::Read),
            roles,
            d,
            &next,
        );
        if outsider(n) {
            read = format!("1 = 0 AND ({read})");
        }
        // Through a set, some member: by the set's join table.
        let open = match &rf.ty {
                FieldType::Many {
                    through,
                    self_column,
                    target_column,
                    ..
                } => format!(
                    "EXISTS (SELECT 1 FROM {} {next}_j JOIN {} {next} ON {next}.id = {next}_j.{} WHERE {next}_j.{} = {alias}.id AND ({read})",
                    ident(&schema.models[through].table),
                    ident(&n.table),
                    ident(target_column),
                    ident(self_column)
                ),
                _ => format!(
                    "EXISTS (SELECT 1 FROM {} {next} WHERE {next}.id = {alias}.{} AND ({read})",
                    ident(&n.table),
                    ident(&rf.column)
                ),
            };
        opens.push((
            sql::field_guard(schema, &at.name, seg, roles, d, &alias),
            open,
        ));
        (at, alias) = (n, next);
    }
    Ok((opens, at, alias))
}

/// `cond` inside the lookups `walk` opened.
fn close(opens: Vec<(Option<String>, String)>, mut cond: String) -> String {
    for (guard, open) in opens.into_iter().rev() {
        cond = match guard {
            Some(g) => format!("({g}) AND {open} AND ({cond}))"),
            None => format!("{open} AND ({cond}))"),
        };
    }
    cond
}

/// How many words one search takes.
const MAX_WORDS: usize = 10;

/// Up to this many records found through related ones, a search has their ids
/// at hand; past it, each record is looked at in turn.
const FEW: usize = 1000;

/// What a search asks of each record.
struct Search {
    /// For each word, wherever it is found.
    conds: Vec<String>,
    few: Option<Few>,
}

/// The same search where related records find few, on PostgreSQL. Beside a
/// lookup for each record no index finds the text, and beside the ids of what
/// was found every record is compared with each of them: the first is slow
/// where little is found, the second where much is. Which it is shows only as
/// the search runs, by a probe that stops past [`FEW`].
struct Few {
    /// `WITH` for the ids each word found.
    with: String,
    /// Whether some word found more.
    more: String,
    /// In place of `Search::conds` otherwise.
    conds: Vec<String>,
}

/// The records whose `@search` text has every word of `words`, each in any
/// field, whatever its case. A field the caller may not read is not searched:
/// finding a record by it would tell what it says. PostgreSQL finds a word of
/// three characters or more by the fields' trigram indexes.
#[allow(clippy::too_many_arguments)]
fn search(
    schema: &Schema,
    m: &Model,
    words: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    params: &mut Vec<(String, Value)>,
    outsider: &dyn Fn(&Model) -> bool,
    reached: &mut BTreeSet<String>,
) -> Result<Search, String> {
    let text: Vec<_> = m.searched().collect();
    if text.is_empty() && m.searches.is_empty() {
        return Err(format!(
            "{} has nothing to search: mark the text to search with @search",
            m.name
        ));
    }
    let words: Vec<&str> = words.split_whitespace().collect();
    if words.len() > MAX_WORDS {
        return Err(format!("a search takes at most {MAX_WORDS} words"));
    }
    let (mut all, mut few) = (Vec::new(), Vec::new());
    let (mut with, mut more) = (Vec::new(), Vec::new());
    for (i, word) in words.iter().enumerate() {
        params.push((format!("s{i}"), Value::Text(pattern(word, d))));
        // `@search("tags.name")`: in related records too, as a filter
        // reaches them.
        let mut far = Vec::new();
        for (k, p) in m.searches.iter().enumerate() {
            let segs: Vec<&str> = p.split('.').collect();
            let (last, hops) = segs.split_last().expect("split gives one at least");
            let (opens, at, alias) = walk(
                schema,
                (m, "t"),
                hops,
                &format!("s{i}_{k}"),
                roles,
                d,
                outsider,
                reached,
            )?;
            let f = &at.fields[*last];
            let col = format!("{alias}.{}", ident(&f.column));
            let mut conds = vec![match d {
                Dialect::Postgres => format!("{col} ILIKE :s{i} ESCAPE '!'"),
                Dialect::Sqlite => format!("{col} REGEXP :s{i}"),
            }];
            conds.extend(sql::searched_while(at, f, &format!("{alias}.")));
            if let Some(g) = sql::field_guard(schema, &at.name, last, roles, d, &alias) {
                conds.insert(0, format!("({g})"));
            }
            far.push(close(opens, conds.join(" AND ")));
        }
        let own: Vec<String> = text
            .iter()
            .map(|f| {
                let col = format!("t.{}", ident(&f.column));
                let mut conds = vec![match d {
                    Dialect::Postgres => format!("{col} ILIKE :s{i} ESCAPE '!'"),
                    Dialect::Sqlite => format!("{col} REGEXP :s{i}"),
                }];
                conds.extend(sql::searched_while(m, f, "t."));
                if let Some(g) = sql::field_guard(schema, &m.name, &f.name, roles, d, "t") {
                    conds.insert(0, format!("({g})"));
                }
                format!("({})", conds.join(" AND "))
            })
            .collect();
        let or = |far: &[String]| [&own, far].concat().join(" OR ");
        let each: Vec<String> = far.iter().map(|cond| format!("({cond})")).collect();
        all.push(or(&each));
        // The indexes know three characters in a row: a shorter word has all
        // the text read in any case.
        if d == Dialect::Sqlite || far.is_empty() || word.chars().count() < 3 {
            few.push(or(&each));
            continue;
        }
        let ids: Vec<String> = far
            .iter()
            .map(|cond| format!("SELECT t.id FROM {} t WHERE {cond}", ident(&m.table)))
            .collect();
        with.push(format!(
            "found{i} AS MATERIALIZED (SELECT ARRAY({} LIMIT {}) AS ids)",
            ids.join(" UNION ALL "),
            FEW + 1
        ));
        more.push(format!("(SELECT cardinality(ids) > {FEW} FROM found{i})"));
        few.push(or(&[format!(
            "(t.id = ANY(ARRAY(SELECT unnest(ids) FROM found{i})))"
        )]));
    }
    Ok(Search {
        conds: all,
        few: (!with.is_empty()).then(|| Few {
            with: with.join(",\n"),
            more: format!("({})", more.join(" OR ")),
            conds: few,
        }),
    })
}

/// What finds `word` anywhere in a text. SQLite's `LIKE` knows the case of
/// ASCII letters only, so there it is a regular expression, which the
/// runtime registers (see `@pattern`).
fn pattern(word: &str, d: Dialect) -> String {
    let (start, special, escape, end) = match d {
        Dialect::Postgres => ("%", "%_!", '!', "%"),
        Dialect::Sqlite => ("(?i)", r"\.+*?()|[]{}^$#&-~", '\\', ""),
    };
    let mut out = String::from(start);
    for c in word.chars() {
        if special.contains(c) {
            out.push(escape);
        }
        out.push(c);
    }
    out + end
}

/// `expr`, or NULL where the caller may not read the field.
fn guarded(
    schema: &Schema,
    m: &Model,
    field: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
    expr: &str,
) -> (String, bool) {
    match sql::field_guard(schema, &m.name, field, roles, d, alias) {
        Some(g) => (format!("CASE WHEN {g} THEN {expr} END"), true),
        None => (expr.to_string(), false),
    }
}

/// The columns of `m` from `alias`, hidden where unreadable.
fn columns(
    schema: &Schema,
    m: &Model,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
    prefix: &str,
    out: &mut Vec<(String, Column)>,
) {
    out.push((
        format!("{alias}.id AS {}", ident(&format!("{prefix}id"))),
        Column {
            name: format!("{prefix}id"),
            model: m.name.clone(),
            field: "id".into(),
            masked: false,
        },
    ));
    for f in m.fields.values() {
        if matches!(f.ty, FieldType::Many { .. }) {
            continue;
        }
        let mut cols = vec![(f.column.clone(), f.name.clone())];
        if matches!(f.ty, FieldType::PrincipalRef) {
            cols.push((kind_column(&f.column), format!("{}_kind", f.name)));
        }
        for (col, name) in cols {
            let (expr, masked) = guarded(
                schema,
                m,
                &f.name,
                roles,
                d,
                alias,
                &format!("{alias}.{}", ident(&col)),
            );
            let name = format!("{prefix}{name}");
            out.push((
                format!("{expr} AS {}", ident(&name)),
                Column {
                    name,
                    model: m.name.clone(),
                    field: f.name.clone(),
                    masked,
                },
            ));
        }
    }
}

/// The columns of `m` as its table names them, from alias `t`, hidden where
/// unreadable: a SELECT list, and the names.
pub(crate) fn table_columns(
    schema: &Schema,
    m: &Model,
    roles: &BTreeSet<String>,
    d: Dialect,
) -> (String, Vec<Column>) {
    let mut out = vec![(
        "t.id AS \"id\"".to_string(),
        Column {
            name: "id".into(),
            model: m.name.clone(),
            field: "id".into(),
            masked: false,
        },
    )];
    for f in m.fields.values() {
        let mut names = match f.ty {
            FieldType::Many { .. } => continue,
            _ => vec![f.column.clone()],
        };
        if matches!(f.ty, FieldType::PrincipalRef) {
            names.push(kind_column(&f.column));
        }
        for name in names {
            let col = ident(&name);
            let of = format!("t.{col}");
            let (expr, masked) = guarded(schema, m, &f.name, Some(roles), d, "t", &of);
            out.push((
                format!("{expr} AS {col}"),
                Column {
                    name,
                    model: m.name.clone(),
                    field: f.name.clone(),
                    masked,
                },
            ));
        }
    }
    let (sql, columns): (Vec<String>, _) = out.into_iter().unzip();
    (sql.join(", "), columns)
}

/// The SQL of a list query for a caller (with `roles` folded in, or read
/// from `:role_*` parameters). Tenant membership is left to the caller.
pub fn list(
    schema: &Schema,
    q: &ListQuery,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
) -> Result<ListSql, String> {
    list_as(schema, q, roles, None, d)
}

/// The records of `m` the caller may read, as a condition on alias `t`. A
/// materialized model keeps who may read each record in its access table: one
/// indexed lookup instead of the rule's paths. `every` where the tenant's
/// records are all read to check it (see [`sql::row_filter`]).
pub(crate) fn readable(
    schema: &Schema,
    m: &Model,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    every: bool,
) -> sql::RowFilter {
    match (&m.materialize, &m.scope) {
        (true, crate::schema::Scope::Tenant { field }) => sql::RowFilter { reads_grants: false, sql: format!(
            "(t.{} = :tenant) AND EXISTS (SELECT 1 FROM {} x WHERE x.record_id = t.id AND x.principal_kind = :caller_kind AND x.principal_id = :caller)",
            ident(&m.fields[field].column),
            ident(&crate::materialize::access_table(m))
        ) },
        _ => sql::row_filter(schema, &m.name, &Target::Action(Action::Read), roles, d, "t", every),
    }
}

/// [`list`], with tenant membership folded in when `member` is known: a
/// non-member sees no record of a model inside a tenant, listed or joined.
pub fn list_as(
    schema: &Schema,
    q: &ListQuery,
    roles: Option<&BTreeSet<String>>,
    member: Option<bool>,
    d: Dialect,
) -> Result<ListSql, String> {
    list_using(schema, q, roles, member, d, Strategy::default())
}

/// [`list_as`], finding the records by `strategy`.
pub fn list_using(
    schema: &Schema,
    q: &ListQuery,
    roles: Option<&BTreeSet<String>>,
    member: Option<bool>,
    d: Dialect,
    strategy: Strategy,
) -> Result<ListSql, String> {
    q.bounded()?;
    build(schema, q, None, None, roles, member, d, strategy)
}

/// The records that `r` brings for each of the records of `owner` whose ids
/// are in the parameter `parents`, a JSON array: as a list of them, each with
/// the id of the record it belongs to as [`PARENT`].
#[allow(clippy::too_many_arguments)]
pub fn related_using(
    schema: &Schema,
    (owner, field): (&Model, &str),
    q: &ListQuery,
    roles: Option<&BTreeSet<String>>,
    member: Option<bool>,
    d: Dialect,
    strategy: Strategy,
) -> Result<ListSql, String> {
    let under = Some((owner, field));
    build(schema, q, None, under, roles, member, d, strategy)
}

/// The groups of `of`, as `sql`, found as a list finds its records.
pub fn summary_using(
    schema: &Schema,
    of: &Summary,
    roles: Option<&BTreeSet<String>>,
    member: Option<bool>,
    d: Dialect,
    strategy: Strategy,
) -> Result<ListSql, String> {
    build(
        schema,
        &of.records(),
        Some(of),
        None,
        roles,
        member,
        d,
        strategy,
    )
}

/// What makes a record of `m` one of those in `field` of `owner`, whose id
/// is `own_p.id`; and what the caller must be allowed to see of the owner, as
/// `own_r`, for a set that only some may read.
fn belongs(
    schema: &Schema,
    (owner, field): (&Model, &str),
    m: &Model,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
) -> (String, Option<String>) {
    if let Some(r) = owner.reverses.get(field) {
        let link = format!("t.{} = own_p.id", ident(&m.fields[&r.field].column));
        return match sql::field_guard(schema, &m.name, &r.field, roles, d, "t") {
            Some(g) => (format!("{link} AND ({g})"), None),
            None => (link, None),
        };
    }
    let FieldType::Many {
        through,
        self_column,
        target_column,
        ..
    } = &owner.fields[field].ty
    else {
        unreachable!("`Related::models` finds sets and reverses only")
    };
    let (table, own, its) = (
        ident(&schema.models[through].table),
        ident(self_column),
        ident(target_column),
    );
    let link = match d {
        Dialect::Postgres => format!(
            "EXISTS (SELECT 1 FROM {table} own_s WHERE own_s.{own} = own_p.id AND own_s.{its} = t.id)"
        ),
        // From the set to its members: SQLite would try every record.
        Dialect::Sqlite => {
            format!("t.id IN (SELECT own_s.{its} FROM {table} own_s WHERE own_s.{own} = own_p.id)")
        }
    };
    let guard = sql::field_guard(schema, &owner.name, field, roles, d, "own_r");
    (link, guard)
}

#[allow(clippy::too_many_arguments)]
fn build(
    schema: &Schema,
    q: &ListQuery,
    summary: Option<&Summary>,
    under: Option<(&Model, &str)>,
    roles: Option<&BTreeSet<String>>,
    member: Option<bool>,
    d: Dialect,
    strategy: Strategy,
) -> Result<ListSql, String> {
    let m = schema
        .models
        .get(&q.model)
        .ok_or_else(|| format!("unknown model `{}`", q.model))?;
    let outsider = |m: &Model| member == Some(false) && m.scope != crate::schema::Scope::Global;
    let mut params = Vec::new();
    let mut cols: Vec<(String, Column)> = Vec::new();
    let mut compared = Vec::new();
    let mut reached = BTreeSet::new();
    columns(schema, m, roles, d, "t", "", &mut cols);

    // A field of another record brings that record: nobody says it twice. So
    // does a related record of another one, which is found by that one's id.
    let owners: Vec<String> = q.related.iter().map(Related::owners).collect();
    let mut followed: Vec<&str> = Vec::new();
    let paths = |of: &'_ [String]| -> Vec<String> {
        (of.iter().filter_map(|f| f.rsplit_once('.')))
            .map(|(path, _)| path.to_string())
            .collect()
    };
    let (asked, owned) = (paths(&q.fields), paths(&owners));
    for path in q.joins.iter().chain(&asked).chain(&owned) {
        // Each record on the way comes before the one it leads to.
        for end in path.match_indices('.').map(|(i, _)| i).chain([path.len()]) {
            if !followed.contains(&&path[..end]) {
                followed.push(&path[..end]);
            }
        }
    }
    let mut joins = String::new();
    let mut joined: IndexMap<&str, (&Model, String, bool)> = IndexMap::new();
    joined.insert("", (m, "t".into(), false));
    for (i, path) in followed.into_iter().enumerate() {
        if path.split('.').count() > MAX_STEPS {
            return Err(format!("`{path}` follows more than {MAX_STEPS} references"));
        }
        let (before, j) = path.rsplit_once('.').unwrap_or(("", path));
        let (from, parent, unsure) = joined[before].clone();
        let n = &schema.models[referenced(from, j)?];
        reached.insert(n.name.clone());
        let a = format!("j{}", i + 1);
        let read = Target::Action(Action::Read);
        let mut read = sql::filter_on(schema, &n.name, &read, roles, d, &a);
        if outsider(n) {
            read = format!("1 = 0 AND ({read})");
        }
        // Hidden, a reference leads nowhere: else the record would say it.
        let hidden = sql::field_guard(schema, &from.name, j, roles, d, &parent);
        if let Some(g) = &hidden {
            read = format!("({g}) AND ({read})");
        }
        joins.push_str(&format!(
            "\nLEFT JOIN {} {a} ON {a}.id = {parent}.{} AND ({read})",
            ident(&n.table),
            ident(&from.fields[j].column)
        ));
        let unsure = unsure || hidden.is_some();
        let own = cols.len();
        columns(schema, n, roles, d, &a, &format!("{path}."), &mut cols);
        for (_, c) in &mut cols[own..] {
            c.masked |= unsure;
        }
        joined.insert(path, (n, a, unsure));
    }

    for name in &q.fields {
        if !cols.iter().any(|(_, c)| c.name == *name) {
            return Err(format!("{} has no field `{name}` to return", m.name));
        }
    }
    let sorted = q.sort.as_ref().map(|s| &s.field);
    // Whether the record at `path`, or one it leads to, is asked for whole.
    let in_full = |path: &str| {
        let on = |j: &String| {
            j.strip_prefix(path)
                .is_some_and(|r| r.is_empty() || r.starts_with('.'))
        };
        path.is_empty() || q.joins.iter().any(on)
    };
    cols.retain(|(_, c)| {
        let asked = |f: &String| c.name == *f || c.name.strip_suffix("_kind") == Some(f);
        c.name == "id"
            || Some(&c.name) == sorted
            || owners.contains(&c.name)
            || match q.fields.is_empty() {
                true => in_full(c.name.rsplit_once('.').map_or("", |(path, _)| path)),
                false => q.fields.iter().any(asked),
            }
    });
    for (i, r) in q.related.iter().enumerate() {
        r.models(schema, &m.name)?;
        let name = r.called();
        let taken =
            q.related[..i].iter().any(|o| o.called() == name) || q.sets.iter().any(|s| s == name);
        if name.is_empty() || taken || cols.iter().any(|(_, c)| c.name == name) {
            return Err(format!(
                "`{name}` would name two things in a {}: give the related records another name with `as`",
                m.name
            ));
        }
    }

    // Beside the read rule, which goes in where the records are found.
    let mut wh = Vec::new();
    let mut asking = Asking {
        schema,
        roles,
        d,
        outsider: &outsider,
        params: &mut params,
        compared: &mut compared,
        reached: &mut reached,
    };
    let belongs = under.map(|of| belongs(schema, of, m, roles, d));
    if let Some((link, _)) = &belongs {
        wh.push(link.clone());
    }
    for (i, f) in q.filters.iter().enumerate() {
        wh.push(asking.condition((m, "t"), f, &format!("f{i}"), 0)?);
    }

    // The conditions where a search finds few through related records.
    let mut few = None;
    if let Some(words) = &q.search {
        let found = search(
            schema,
            m,
            words,
            roles,
            d,
            &mut params,
            &outsider,
            &mut reached,
        )?;
        few = found.few.map(|f| Few {
            conds: [wh.clone(), f.conds].concat(),
            ..f
        });
        wh.extend(found.conds);
    }

    // Where every record a caller reads is its own, an index can hold them in
    // the order of the sort: a page is read from it, however many there are.
    // A summary reads them all, in any order.
    let sorted = q.sort.as_ref().map(|s| s.field.as_str());
    let in_order = under.is_none()
        && (sorted.is_some() || summary.is_some())
        && sql::held_in(m, roles).is_some_and(|own| crate::advise::orders_held(m, &own, sorted));

    // The records of one owner are found by the reference to it and then
    // sorted, unless an index has them in that order. Otherwise a database may
    // walk an index of all records in the order of the sort, looking for the
    // few of this owner, and again for the next one.
    let by_owner = under.is_some_and(|(owner, field)| {
        let to = owner.reverses.get(field).map(|r| r.field.as_str());
        !matches!((to, sorted), (Some(to), Some(by)) if crate::advise::orders_held(m, to, Some(by)))
    });
    let key = |expr: &str| match (by_owner, d) {
        (false, _) => expr.to_string(),
        (true, Dialect::Postgres) => format!("GREATEST({expr})"),
        (true, Dialect::Sqlite) => format!("+({expr})"),
    };

    // What a sort by an optional field that an index holds is read in: the
    // records with a value, then those without (see [`Part`]).
    let mut parts = None;
    let (order, cursor) = match &q.sort {
        // No field, and the order there is without a sort.
        Some(s) if s.field == "id" => {
            let (dir, cmp) = if s.desc { (" DESC", "<") } else { ("", ">") };
            let cursor = q.after.as_ref();
            (
                format!("{}{dir}", key("t.id")),
                cursor.map(|_| format!("t.id {cmp} :after_id")),
            )
        }
        Some(s) => {
            let field = column_of(m, &s.field)?;
            // Databases order it as they like, and no page could go on from it.
            if !api::kind(field, true).is_some_and(Kind::compares) {
                return Err(format!(
                    "{}.{} is JSON, which has no order",
                    m.name, s.field
                ));
            }
            let (expr, masked) = guarded(
                schema,
                m,
                &s.field,
                roles,
                d,
                "t",
                &format!("t.{}", ident(&field.column)),
            );
            let (dir, cmp) = if s.desc { (" DESC", "<") } else { ("", ">") };
            // Unreadable (NULL) values sort last, in either direction.
            // A column that always has a value needs no such test, and an
            // index on it then gives the order.
            let always = !masked && !field.optional;
            let order = match always {
                true => format!("{}{dir}, t.id{dir}", key(&expr)),
                false => format!("({expr}) IS NULL, {}{dir}, t.id{dir}", key(&expr)),
            };
            if !masked
                && field.optional
                && !by_owner
                && (in_order || crate::advise::orders(m, &s.field))
            {
                let after = |on: String, cursor: Option<String>| match cursor {
                    Some(c) => vec![on, c],
                    None => vec![on],
                };
                let some = |cursor| Part {
                    conds: after(format!("{expr} IS NOT NULL"), cursor),
                    order: format!("{expr}{dir}, t.id{dir}"),
                };
                let none = |cursor| Part {
                    conds: after(format!("{expr} IS NULL"), cursor),
                    order: format!("t.id{dir}"),
                };
                parts = Some(match q.after.as_ref().map(|c| &c.sort) {
                    None => vec![some(None), none(None)],
                    Some(Some(_)) => vec![
                        some(Some(format!(
                            "({expr}, t.id) {cmp} (:after_sort, :after_id)"
                        ))),
                        none(None),
                    ],
                    Some(None) => vec![none(Some(format!("t.id {cmp} :after_id")))],
                });
            }
            let number = api::kind(field, true).is_some_and(Kind::ranks);
            // A large number comes back as text (see [`ListQuery::next`]).
            let from = match q.after.as_ref().and_then(|c| c.sort.clone()) {
                Some(Value::Text(t)) if number => match t.parse() {
                    Ok(n) => Some(Value::Int(n)),
                    Err(_) => return Err(format!("`after`: `{}` is a number", s.field)),
                },
                from => from,
            };
            let cursor = q.after.as_ref().map(|_| match &from {
                Some(v) if always => {
                    params.push(("after_sort".into(), v.clone()));
                    format!("({expr}, t.id) {cmp} (:after_sort, :after_id)")
                }
                Some(v) => {
                    params.push(("after_sort".into(), v.clone()));
                    format!("(({expr}) IS NULL OR {expr} {cmp} :after_sort OR ({expr} = :after_sort AND t.id {cmp} :after_id))")
                }
                None => format!("(({expr}) IS NULL AND t.id {cmp} :after_id)"),
            });
            (order, cursor)
        }
        None => (
            key("t.id"),
            q.after.as_ref().map(|_| "t.id > :after_id".to_string()),
        ),
    };
    // Records named by their ids are there to check: looking for what the
    // caller holds would only add to it.
    let named = |f: &Filter| f.field == "id" && matches!(f.op, Op::Eq | Op::In);
    let strategy = match in_order || q.filters.iter().any(named) {
        true => Strategy::Plain,
        false => strategy,
    };
    // Where the caller's records are, when the rule says without reading
    // every record (see `Strategy::Candidates`).
    let paths = match strategy {
        Strategy::Candidates if !m.materialize => sql::read_paths(schema, &m.name, roles, d),
        _ => None,
    };
    let conds = |wh: &[String]| {
        wh.iter()
            .map(|w| format!("({w})"))
            .collect::<Vec<_>>()
            .join("\n  AND ")
    };
    // Where to look: the whole tenant in order where the caller may read all
    // of it, what it holds otherwise. Each with when to.
    let mut with: Vec<String> = few.iter().map(|f| f.with.clone()).collect();
    let whole = paths.as_ref().and_then(|p| whole(p, d)).map(|w| {
        // Asked for each way, and worked out once.
        with.extend(w);
        "(SELECT it FROM wide)".to_string()
    });
    let rule = |every| {
        let mut wh = vec![readable(schema, m, roles, d, every).sql];
        if outsider(m) {
            wh.insert(0, "1 = 0".into());
        }
        wh
    };
    let mut places: Vec<(Option<String>, Vec<String>)> = Vec::new();
    if paths.is_none() || whole.is_some() {
        let every = strategy == Strategy::Candidates;
        places.push((whole.clone(), rule(every)));
    }
    if let Some(p) = &paths {
        let when = whole.map(|w| format!("NOT {w}"));
        places.push((when, [vec![held(p, d)], rule(false)].concat()));
    }
    // What to look for: a search has two forms.
    let forms = match few {
        Some(f) => vec![
            (Some(format!("NOT {}", f.more)), f.conds),
            (Some(f.more), wh),
        ],
        None => vec![(None, wh)],
    };
    // Each place with each form: just one applies, the last when no other.
    let mut ways: Vec<(String, Vec<String>)> = Vec::new();
    for (here, found) in &places {
        for (so, wh) in &forms {
            let when: Vec<&str> = [here, so]
                .into_iter()
                .flatten()
                .map(|s| s.as_str())
                .collect();
            let wh = found.iter().chain(wh).cloned().collect();
            ways.push((when.join(" AND "), wh));
        }
    }
    let with = match with.as_slice() {
        [] => String::new(),
        with => format!("WITH {}\n", with.join(",\n")),
    };
    let table = ident(&m.table);
    if let Some(of) = summary {
        let select = of.select(schema, &cols, d)?;
        let from = format!("{table} t{joins}");
        return Ok(ListSql {
            sql: with + &of.sql(&select, &ways, &from, d)?,
            count_sql: String::new(),
            params,
            columns: select.into_iter().map(|c| c.1).collect(),
            compared,
            reached,
        });
    }
    let count = |wh: &[String]| {
        format!(
            "SELECT count(*)\nFROM {table} t{joins}\nWHERE {}",
            conds(wh)
        )
    };
    let count_sql = match ways.split_last().expect("there is one way at least") {
        ((_, wh), []) => count(wh),
        ((_, last), others) => {
            let when: Vec<String> = others
                .iter()
                .map(|(when, wh)| format!("WHEN {when}\nTHEN ({})", count(wh)))
                .collect();
            format!(
                "{with}SELECT CASE {}\nELSE ({}) END",
                when.join("\n"),
                count(last)
            )
        }
    };
    if cursor.is_some() {
        params.push((
            "after_id".into(),
            q.after.as_ref().map_or(Value::Int(0), |a| a.id.clone()),
        ));
    }
    let parts = parts.unwrap_or_else(|| {
        vec![Part {
            conds: cursor.into_iter().collect(),
            order,
        }]
    });
    // Each way through each part: as many of them fill the page as it takes.
    let ways: Vec<(String, Vec<String>, &str)> = ways
        .iter()
        .flat_map(|(when, wh)| {
            parts.iter().map(move |p| {
                let wh = wh.iter().chain(&p.conds).cloned().collect();
                (when.clone(), wh, p.order.as_str())
            })
        })
        .collect();
    let limit = q.page();
    let select = |of: &dyn Fn(&Column) -> bool| {
        (cols.iter().filter(|(_, c)| of(c)))
            .map(|c| c.0.clone())
            .collect::<Vec<_>>()
            .join(",\n  ")
    };
    // SQLite finds the ids of related records first, then reads them.
    let (of_page, from) = match (&under, d) {
        (Some(_), Dialect::Sqlite) => (
            select(&|c| c.name == "id" || Some(c.name.as_str()) == sorted),
            format!("{table} t"),
        ),
        _ => (select(&|_| true), format!("{table} t{joins}")),
    };
    let page = |wh: &[String], order: &str, limit: &str| {
        format!(
            "SELECT {of_page}\nFROM {from}\nWHERE {}\nORDER BY {order}\nLIMIT {limit}",
            conds(wh)
        )
    };
    // The order of a page, by the columns of `x`.
    let outer = match &q.sort {
        Some(s) if s.field == "id" => {
            format!("x.\"id\"{}", if s.desc { " DESC" } else { "" })
        }
        Some(s) => {
            let f = format!("x.{}", ident(&s.field));
            let dir = if s.desc { " DESC" } else { "" };
            format!("({f}) IS NULL, {f}{dir}, x.\"id\"{dir}")
        }
        None => "x.\"id\"".into(),
    };
    let sql = match ways.as_slice() {
        [(_, wh, order)] => page(wh, order, &limit.to_string()),
        // Each way is checked outside its limited page: a database does not
        // move a condition into a subquery with a limit, so a way that does
        // not apply is skipped whole (a condition inside would still have
        // Postgres plan and start it).
        ways => {
            let each: Vec<String> = ways
                .iter()
                .enumerate()
                .map(|(i, (when, wh, order))| match d {
                    _ if when.is_empty() => {
                        let page = page(wh, order, &limit.to_string());
                        format!("SELECT * FROM (\n{page}\n) way{i}")
                    }
                    Dialect::Postgres => {
                        let page = page(wh, order, &limit.to_string());
                        format!("SELECT * FROM (\n{page}\n) way{i} WHERE {when}")
                    }
                    // SQLite runs a subquery whatever the condition outside
                    // it: there each is limited to no rows where it does not
                    // apply, and so not read. The limits already say; each
                    // copy of the condition would be counted again.
                    Dialect::Sqlite => {
                        let n = format!("CASE WHEN {when} THEN {limit} ELSE 0 END");
                        format!("SELECT * FROM (\n{}\n) way{i}", page(wh, order, &n))
                    }
                })
                .collect();
            // Both parts may fill the page.
            let limit = match parts.len() {
                1 => String::new(),
                _ => format!("\nLIMIT {limit}"),
            };
            format!(
                "SELECT * FROM ({}) x\nORDER BY {outer}{limit}",
                each.join("\nUNION ALL\n")
            )
        }
    };
    // The page of each owner in turn: what belongs to one is found by an
    // index, and reading stops at its limit.
    let sql = match belongs {
        None => sql,
        Some((_, guard)) => {
            let owners = owners_sql(schema, d);
            let seen = match (guard, under) {
                (Some(g), Some((owner, _))) => format!(
                    "\nJOIN {} own_r ON own_r.id = own_p.id AND ({g})",
                    ident(&owner.table)
                ),
                _ => String::new(),
            };
            let parent = ident(PARENT);
            match d {
                Dialect::Postgres => format!(
                    "SELECT own_p.id AS {parent}, x.*\nFROM {owners} own_p{seen}\nCROSS JOIN LATERAL (\n{sql}\n) x\nORDER BY own_p.id, {outer}"
                ),
                Dialect::Sqlite => format!(
                    "SELECT x.* FROM (\nSELECT own_p.id AS {parent}, {}\nFROM {owners} own_p{seen}\nCROSS JOIN {table} t{joins}\nWHERE t.id IN (SELECT \"id\" FROM (\n{sql}\n))\n) x\nORDER BY x.{parent}, {outer}",
                    select(&|_| true)
                ),
            }
        }
    };
    if under.is_some() {
        let own = Column {
            name: PARENT.into(),
            model: m.name.clone(),
            field: "id".into(),
            masked: false,
        };
        cols.insert(0, (String::new(), own));
    }
    let sql = with + &sql;
    Ok(ListSql {
        sql,
        count_sql,
        params,
        columns: cols.into_iter().map(|c| c.1).collect(),
        compared,
        reached,
    })
}

/// The ids in the parameter `parents`, a JSON array of them as text, as a
/// table of one column `id`.
pub(crate) fn owners_sql(schema: &Schema, d: Dialect) -> String {
    use crate::schema::Runtime;
    let (id, from) = match (schema.runtime, d) {
        (Runtime::Atom, Dialect::Postgres) => ("CAST(v AS uuid)", PG_IDS),
        (Runtime::Proton, Dialect::Postgres) => ("CAST(v AS bigint)", PG_IDS),
        (Runtime::Atom, Dialect::Sqlite) => ("unhex(replace(value, '-', ''))", LITE_IDS),
        (Runtime::Proton, Dialect::Sqlite) => ("CAST(value AS integer)", LITE_IDS),
    };
    format!("(SELECT {id} AS id FROM {from})")
}
const PG_IDS: &str = "json_array_elements_text(CAST(:parents AS json)) v";
const LITE_IDS: &str = "json_each(:parents)";

/// What a query asks of records, and what it takes to ask it.
struct Asking<'a, 'q> {
    schema: &'a Schema,
    roles: Option<&'q BTreeSet<String>>,
    d: Dialect,
    outsider: &'q dyn Fn(&Model) -> bool,
    params: &'q mut Vec<(String, Value)>,
    compared: &'q mut Vec<(String, Column)>,
    reached: &'q mut BTreeSet<String>,
}

impl<'a> Asking<'a, '_> {
    /// `f` as a condition on a record of `m.0` under the alias `m.1`. Its
    /// parameters and aliases begin with `tag`; `deep` is how many `has` it
    /// is in.
    fn condition(
        &mut self,
        m: (&'a Model, &str),
        f: &Filter,
        tag: &str,
        deep: usize,
    ) -> Result<String, String> {
        let (schema, roles, d) = (self.schema, self.roles, self.d);
        // A path (`customer.region`) follows references: each to a record the
        // caller may read, by a field they may read.
        let segs: Vec<&str> = f.field.split('.').collect();
        if f.op == Op::Has {
            if deep == MAX_STEPS {
                return Err(format!("`has` nests {MAX_STEPS} deep at most"));
            }
            let (opens, at, alias) =
                walk(schema, m, &segs, tag, roles, d, self.outsider, self.reached)?;
            let mut all = vec!["1 = 1".to_string()];
            for (k, one) in f.filters.iter().enumerate() {
                let tag = format!("{tag}h{k}");
                all.push(self.condition((at, &alias), one, &tag, deep + 1)?);
            }
            return Ok(close(opens, all.join(" AND ")));
        }
        let (last, hops) = segs.split_last().expect("split gives one at least");
        let (opens, at, alias) = walk(schema, m, hops, tag, roles, d, self.outsider, self.reached)?;
        // A set's members are compared by id, in its join table: `members`
        // with `eq` has the member, `is_null` has none.
        let set = match at.fields.get(*last).map(|f| &f.ty) {
            Some(FieldType::Many {
                through,
                self_column,
                target_column,
                ..
            }) => Some((
                format!(
                    "SELECT 1 FROM {} {tag}_set WHERE {tag}_set.{} = {alias}.id",
                    ident(&schema.models[through].table),
                    ident(self_column)
                ),
                format!("{tag}_set.{}", ident(target_column)),
            )),
            // A reverse is compared by the ids of the records the caller may
            // read in it.
            _ => at.reverses.get(*last).map(|r| {
                self.reached.insert(r.target.clone());
                (
                    children(
                        schema,
                        r,
                        &format!("{tag}_set"),
                        &alias,
                        roles,
                        d,
                        self.outsider,
                    )
                    .1,
                    format!("{tag}_set.id"),
                )
            }),
        };
        // A record's id is no field, and anyone who reads the record reads it.
        let col = match &set {
            Some((_, col)) => col.clone(),
            None if *last == "id" => format!("{alias}.id"),
            None => {
                let field = column_of(at, last)?;
                let compares = api::kind(field, true).is_some_and(Kind::compares);
                if !compares && !matches!(f.op, Op::IsNull | Op::NotNull) {
                    return Err(format!(
                        "{}.{last} is JSON, which is compared with nothing: ask whether it is_null",
                        at.name
                    ));
                }
                format!("{alias}.{}", ident(&field.column))
            }
        };
        // What the value is compared with: the field, or a member's id.
        let target = match (&set, at.fields.get(*last).map(|f| &f.ty)) {
            (Some(_), Some(FieldType::Many { target, .. })) => target.clone(),
            (Some(_), _) => at.reverses[*last].target.clone(),
            (None, _) => at.name.clone(),
        };
        let column = Column {
            name: tag.into(),
            model: target,
            field: if set.is_some() {
                "id".into()
            } else {
                last.to_string()
            },
            masked: false,
        };
        let mut one = |v: &Value, name: String| {
            self.compared.push((name.clone(), column.clone()));
            self.params.push((name.clone(), v.clone()));
            format!(":{name}")
        };
        let need = |v: &Option<Value>| {
            v.clone()
                .ok_or_else(|| format!("the filter on `{}` needs a value", f.field))
        };
        let cond = match f.op {
            Op::IsNull => format!("{col} IS NULL"),
            Op::NotNull => format!("{col} IS NOT NULL"),
            Op::In => {
                if f.values.is_empty() {
                    "1 = 0".to_string()
                } else {
                    let ps: Vec<String> = f
                        .values
                        .iter()
                        .enumerate()
                        .map(|(k, v)| one(v, format!("{tag}_{k}")))
                        .collect();
                    format!("{col} IN ({})", ps.join(", "))
                }
            }
            op => {
                let v = need(&f.value)?;
                let sym = match op {
                    Op::Eq => "=",
                    Op::Ne => "<>",
                    Op::Lt => "<",
                    Op::Le => "<=",
                    Op::Gt => ">",
                    _ => ">=",
                };
                format!("{col} {sym} {}", one(&v, tag.into()))
            }
        };
        let cond = match (&set, f.op) {
            (None, _) => cond,
            (Some((link, _)), Op::IsNull) => format!("NOT EXISTS ({link})"),
            (Some((link, _)), Op::NotNull) => format!("EXISTS ({link})"),
            (Some((link, _)), _) => format!("EXISTS ({link} AND {cond})"),
        };
        // Only where the caller may read the field: otherwise the filter
        // would tell them something about the hidden value.
        let cond = match sql::field_guard(schema, &at.name, last, roles, d, &alias) {
            Some(g) => format!("({g}) AND ({cond})"),
            None => cond,
        };
        Ok(close(opens, cond))
    }
}

/// A part of a sorted list, in an order that an index gives.
struct Part {
    conds: Vec<String>,
    order: String,
}

/// When a list reads the tenant in order: the request-wide conditions of
/// `p` (the caller may read the whole tenant), as `it` of `wide`, never NULL;
/// none when it never does. What the caller holds comes before it, as `mine`.
///
/// A caller holding more than [`MANY`] records takes the same way: gathering
/// them all costs more than reading the tenant in order (about a second for
/// a million), and a probe that stops at `MANY + 1` tells.
fn whole(p: &sql::ReadPaths, d: Dialect) -> Option<Vec<String>> {
    let mut gate = p.whole.clone();
    let mut with = Vec::new();
    if !p.sources.is_empty() {
        with.push(format!(
            "mine(id) AS MATERIALIZED (SELECT * FROM ({}) held LIMIT {})",
            p.sources.join("\n  UNION ALL "),
            MANY + 1
        ));
        gate.push(format!("(SELECT count(*) FROM mine) > {MANY}"));
    }
    if gate.is_empty() {
        return None;
    }
    with.push(format!(
        "wide AS MATERIALIZED (SELECT COALESCE(({}), {}) AS it)",
        gate.join(") OR ("),
        d.bool_lit(false)
    ));
    Some(with)
}

/// Past this many records held, a list reads the tenant in order instead.
const MANY: u32 = 10_000;

/// The record is among those the sources of `p` find: all of them, where the
/// tenant is not read in order (see [`whole`]).
fn held(p: &sql::ReadPaths, d: Dialect) -> String {
    if p.sources.is_empty() {
        return "1 = 0".into();
    }
    match d {
        Dialect::Postgres => "t.id = ANY(ARRAY(SELECT id FROM mine))",
        Dialect::Sqlite => "t.id IN (SELECT id FROM mine)",
    }
    .into()
}

/// `sql` with `:name` parameters replaced by literals (outside quoted
/// strings), to read, try or `EXPLAIN` it.
pub fn inline(sql: &str, params: &[(String, Value)], d: Dialect) -> String {
    let lit = |v: &Value| match v {
        Value::Bool(b) => d.bool_lit(*b).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Text(s) => format!("'{}'", s.replace('\'', "''")),
    };
    substitute(sql, |name| {
        params.iter().find(|(n, _)| n == name).map(|(_, v)| lit(v))
    })
}

/// `sql` with each `:name` parameter (outside quoted strings) replaced by
/// what `with` gives for it; parameters it gives nothing for stay.
pub fn substitute(sql: &str, with: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.char_indices().peekable();
    let mut quoted = false;
    while let Some((i, c)) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        if c == ':'
            && !quoted
            && !sql[..i].ends_with(':')
            && chars
                .peek()
                .is_some_and(|(_, n)| n.is_ascii_alphabetic() || *n == '_')
        {
            let start = i + 1;
            let mut end = start;
            while let Some((j, n)) = chars.peek() {
                if n.is_ascii_alphanumeric() || *n == '_' {
                    end = j + n.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let name = &sql[start..end];
            match with(name) {
                Some(v) => out.push_str(&v),
                None => {
                    out.push(':');
                    out.push_str(name);
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Schema {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        crate::project::load(&dir).unwrap().schema.unwrap()
    }

    fn q(json: &str) -> ListQuery {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn hides_unreadable_fields_in_columns_filters_and_sorts() {
        let s = schema();
        let l = list(&s, &q(r#"{"model":"Project","filters":[{"field":"budget","op":"gt","value":1000}],"sort":{"field":"budget","desc":true}}"#), None, Dialect::Postgres).unwrap();
        let budget = l.columns.iter().find(|c| c.name == "budget").unwrap();
        assert!(budget.masked);
        assert!(l.sql.contains("CASE WHEN"), "{}", l.sql);
        // The filter only applies where budget is readable.
        assert!(l.sql.contains(") AND (t.\"budget\" > :f0)"), "{}", l.sql);
        assert!(l.sql.contains("ORDER BY (CASE WHEN"), "{}", l.sql);
        assert_eq!(l.params, [("f0".to_string(), Value::Int(1000))]);
    }

    #[test]
    fn a_search_reads_only_what_the_caller_may() {
        let s = schema();
        let l = list(
            &s,
            &q(r#"{"model":"Task","search":"50%  plan"}"#),
            None,
            Dialect::Postgres,
        )
        .unwrap();
        let text = |s: &str| Value::Text(s.into());
        assert_eq!(
            l.params,
            [
                ("s0".to_string(), text("%50!%%")),
                ("s1".to_string(), text("%plan%"))
            ]
        );
        for sql in [&l.sql, &l.count_sql] {
            assert!(sql.contains(r#"t."title" ILIKE :s0 ESCAPE '!'"#), "{sql}");
            assert!(sql.contains(r#"t."title" ILIKE :s1 ESCAPE '!'"#), "{sql}");
        }
        let many = format!(r#"{{"model":"Task","search":"{}"}}"#, "a ".repeat(11));
        assert!(list(&s, &q(&many), None, Dialect::Sqlite).is_err());

        // A text field with a read rule of its own is searched behind it.
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = crate::schema::compile(&[
            source(
                "a.cedarschema",
                "@tenant entity Shop { admin: Role }; entity Item { shop: Shop, @search name: String, @search secret: String, @search(\"unless sealed\") body: String, sealed: Bool, other: String };",
            ),
            source(
                "a.cedar",
                r#"permit (principal, action == Action::"read", resource is Item);
                   permit (principal, action == Action::"read.secret", resource is Item)
                   when { principal in resource.shop.admin };"#,
            ),
        ]);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let l = list(
            &s,
            &q(r#"{"model":"Item","search":"x"}"#),
            None,
            Dialect::Sqlite,
        )
        .unwrap();
        assert!(l.sql.contains(r#"(t."name" REGEXP :s0)"#), "{}", l.sql);
        assert!(
            l.sql.contains(r#") AND t."secret" REGEXP :s0)"#),
            "{}",
            l.sql
        );
        assert!(!l.sql.contains(r#"(t."secret" REGEXP"#), "{}", l.sql);
        // PostgreSQL has the ids of what related records find at hand while
        // they are few, so that its indexes find the record's own.
        let c = crate::schema::compile(&[
            source(
                "a.cedarschema",
                "@tenant entity Shop { admin: Role }; entity Tag { shop: Shop, @search name: String }; @search(\"tag.name\") entity Item { shop: Shop, @search name: String, tag: Tag };",
            ),
            source(
                "a.cedar",
                r#"permit (principal, action == Action::"read", resource is Item);
                   permit (principal, action == Action::"read", resource is Tag)
                   when { principal in resource.shop.admin };"#,
            ),
        ]);
        let tagged = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let of = |words: &str, d| {
            let q = q(&format!(r#"{{"model":"Item","search":"{words}"}}"#));
            list(&tagged, &q, None, d).unwrap()
        };
        let long = of("xy abc", Dialect::Postgres);
        let probe = r#"WITH found1 AS MATERIALIZED (SELECT ARRAY(SELECT t.id FROM "item" t WHERE EXISTS (SELECT 1 FROM "tag""#;
        let few = "(t.id = ANY(ARRAY(SELECT unnest(ids) FROM found1)))";
        let more = "((SELECT cardinality(ids) > 1000 FROM found1))";
        for sql in [&long.sql, &long.count_sql] {
            assert!(sql.starts_with(probe), "{sql}");
            assert_eq!(sql.matches(few).count(), 1, "{sql}");
            assert!(sql.contains(&format!("NOT {more}")), "{sql}");
            // The short word in both ways, the long one in the probe and
            // where it finds more.
            assert_eq!(sql.matches("ILIKE :s0 ").count(), 4, "{sql}");
        }
        // A word no index finds has every record looked at in any case.
        assert!(!of("xy", Dialect::Postgres).sql.contains("ARRAY("));
        assert!(!of("abc", Dialect::Sqlite).sql.contains("ARRAY("));
        let open = r#"(t."body" REGEXP :s0 AND t."sealed" IS NOT TRUE)"#;
        assert!(l.sql.contains(open), "{}", l.sql);
        assert!(!l.sql.contains(r#""other" REGEXP"#), "{}", l.sql);
        assert_eq!(pattern("a.b", Dialect::Sqlite), r"(?i)a\.b");

        // Each has an index of its own, on PostgreSQL.
        let sql = sql::ddl(&s, Dialect::Postgres);
        assert!(
            sql.starts_with("CREATE EXTENSION IF NOT EXISTS pg_trgm"),
            "{sql}"
        );
        let index = r#"CREATE INDEX "item_body_search" ON "item" USING gin ("body" public.gin_trgm_ops) WHERE "sealed" IS NOT TRUE;"#;
        assert!(sql.contains(index), "{sql}");
        assert!(!sql::ddl(&s, Dialect::Sqlite).contains("_search"));
    }

    #[test]
    fn joins_bring_only_readable_records() {
        let s = schema();
        let l = list(
            &s,
            &q(r#"{"model":"Task","joins":["project"],"limit":10}"#),
            None,
            Dialect::Sqlite,
        )
        .unwrap();
        assert!(
            l.sql
                .contains("LEFT JOIN \"project\" j1 ON j1.id = t.\"project_id\" AND ("),
            "{}",
            l.sql
        );
        assert!(l.columns.iter().any(|c| c.name == "project.name"));
        // The page's limit, or on SQLite each half's.
        assert!(
            l.sql.contains("\nLIMIT 10\n")
                || l.sql.ends_with("LIMIT 10")
                || l.sql.contains("THEN 10 ELSE 0 END"),
            "{}",
            l.sql
        );
        assert!(list(
            &s,
            &q(r#"{"model":"Task","joins":["title"]}"#),
            None,
            Dialect::Sqlite
        )
        .is_err());
        assert!(list(
            &s,
            &q(r#"{"model":"Project","sort":{"field":"members"}}"#),
            None,
            Dialect::Sqlite
        )
        .is_err());
    }

    /// A reference with a read rule of its own is asked for it before the
    /// record it leads to comes along, and JSON is no order for a page.
    #[test]
    fn a_hidden_reference_brings_nothing() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            source(
                "a.cedarschema",
                r#"@tenant entity Shop { name: String, @creator admin: Role, member: Role };
                entity Room in [Shop] { shop: Shop, name: String };
                entity Stay in [Shop] { shop: Shop, guest: Human, room: Room, cleaner?: Room, @type("json") extra?: String };"#,
            ),
            source(
                "a.cedar",
                r#"permit (principal, action == Action::"read", resource is Room) when { principal in resource.shop.member };
                permit (principal, action == Action::"read", resource is Stay) when { principal in resource.shop.member };
                permit (principal, action == Action::"read.cleaner", resource is Stay) when { resource.guest == principal };"#,
            ),
        ];
        let made = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        let s = made
            .schema
            .unwrap_or_else(|| panic!("{:?}", made.diagnostics));
        let of = |ask: &str| list(&s, &q(ask), None, Dialect::Sqlite);
        for (field, hidden) in [("cleaner", true), ("room", false)] {
            let l = of(&format!(r#"{{"model":"Stay","joins":["{field}"]}}"#)).unwrap();
            let (_, on) = l.sql.split_once("LEFT JOIN").expect("a join");
            let on = on.lines().next().unwrap();
            assert_eq!(on.contains("t.\"guest_id\" = "), hidden, "{on}");
            let name = format!("{field}.name");
            let name = l.columns.iter().find(|c| c.name == name).unwrap();
            assert_eq!(name.masked, hidden, "{field}");
        }
        let sorted = of(r#"{"model":"Stay","sort":{"field":"extra"}}"#).unwrap_err();
        assert_eq!(sorted, "Stay.extra is JSON, which has no order");
    }

    /// Where a caller's records are looked for, and counted for the probe,
    /// is the request's tenant: another tenant's records neither fill the
    /// candidates nor tip the probe.
    #[test]
    fn candidates_are_looked_for_in_the_request_tenant() {
        let s = schema();
        let nobody = BTreeSet::from(["nobody".to_string()]);
        let l = list(
            &s,
            &q(r#"{"model":"Project"}"#),
            Some(&nobody),
            Dialect::Sqlite,
        )
        .unwrap();
        let sources = l
            .sql
            .matches(r#"SELECT t.id FROM "project" t WHERE"#)
            .count();
        let guarded = l
            .sql
            .matches(r#") AND (t."workspace_id" = :tenant)"#)
            .count();
        // Owned and member-of, once: the probe and the candidates share them.
        assert_eq!(sources, 2, "{}", l.sql);
        assert_eq!(sources, guarded, "{}", l.sql);
    }

    /// Where the tenant is read whole, granted ids are hashed; where they say
    /// which records to read, an index finds those. And a record is looked
    /// for among them last.
    #[test]
    fn granted_ids_are_hashed_where_the_tenant_is_read_whole() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = crate::schema::compile(&[
            source(
                "a.cedarschema",
                "@tenant entity Shop { admin: Role }; entity User; entity Doc in [Shop] { shop: Shop }; entity Note in [Shop] { shop: Shop, open: Bool };",
            ),
            source(
                "a.cedar",
                r#"@grant("doc") permit (principal in ?principal, action == Action::"read", resource is Doc in ?resource);
                   @grant("note") permit (principal in ?principal, action == Action::"read", resource is Note in ?resource);
                   permit (principal, action == Action::"read", resource is Note) when { resource.open };"#,
            ),
        ]);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let of = |model: &str, d, strategy| {
            let q = q(&format!(r#"{{"model":"{model}"}}"#));
            list_using(&s, &q, Some(&BTreeSet::new()), None, d, strategy).unwrap()
        };
        let (hashed, listed) = ("(t.id IN (SELECT ", "(t.id = ANY(ARRAY(SELECT ");
        let l = of("Doc", Dialect::Postgres, Strategy::Candidates);
        for sql in [&l.sql, &l.count_sql] {
            let (all, held) = match sql == &l.sql {
                true => sql.split_once("UNION ALL\nSELECT * FROM").unwrap(),
                false => sql.split_once("\nELSE (").unwrap(),
            };
            assert!(all.contains(hashed), "{sql}");
            assert!(held.contains(listed) && !held.contains(hashed), "{sql}");
        }
        // Read in order whoever asks: an open note is anyone's.
        let l = of("Note", Dialect::Postgres, Strategy::Candidates);
        let open = l.count_sql.find(r#"t."open""#).unwrap();
        assert!(open < l.count_sql.find(hashed).unwrap(), "{}", l.count_sql);
        assert!(!l.count_sql.contains(listed), "{}", l.count_sql);
        let l = of("Note", Dialect::Postgres, Strategy::Plain);
        assert!(!l.count_sql.contains(hashed), "{}", l.count_sql);
        let l = of("Doc", Dialect::Sqlite, Strategy::Candidates);
        assert!(!l.count_sql.contains("ANY("), "{}", l.count_sql);
        // One record is only checked.
        let one = q(r#"{"model":"Doc","filters":[{"field":"id","op":"eq","value":"a"}]}"#);
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let l = list(&s, &one, Some(&BTreeSet::new()), d).unwrap();
            assert!(!l.sql.contains("UNION ALL"), "{}", l.sql);
        }
    }

    #[test]
    fn pages_by_keyset() {
        let s = schema();
        let l = list(
            &s,
            &q(r#"{"model":"Project","sort":{"field":"name"},"after":{"sort":"Launch","id":100}}"#),
            None,
            Dialect::Sqlite,
        )
        .unwrap();
        // The order of an index on it: a name is always there.
        assert!(
            l.sql
                .contains("(t.\"name\", t.id) > (:after_sort, :after_id)")
                && l.sql.contains("ORDER BY t.\"name\", t.id"),
            "{}",
            l.sql
        );
        let inlined = inline(&l.sql, &l.params, Dialect::Sqlite);
        assert!(inlined.contains("> ('Launch', 100)"), "{inlined}");
        assert!(inlined.contains(":tenant"), "caller parameters stay");
    }

    #[test]
    fn returns_only_the_fields_asked_for() {
        let s = schema();
        let all = list(
            &s,
            &q(r#"{"model": "Task", "joins": ["project"]}"#),
            None,
            Dialect::Sqlite,
        );
        let of = q(
            r#"{"model": "Task", "joins": ["project"], "fields": ["title", "project.name"],
            "sort": {"field": "done"}}"#,
        );
        let some = list(&s, &of, None, Dialect::Sqlite).unwrap();
        let names: Vec<&str> = some.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "done", "title", "project.name"]);
        assert!(some.sql.len() < all.unwrap().sql.len());
        // The field alone joins its record.
        let by_itself = ListQuery {
            joins: Vec::new(),
            ..of
        };
        let by_itself = list(&s, &by_itself, None, Dialect::Sqlite).unwrap();
        assert_eq!(by_itself.sql, some.sql);
        let no = list(
            &s,
            &q(r#"{"model": "Task", "fields": ["nope"]}"#),
            None,
            Dialect::Sqlite,
        );
        assert!(no.unwrap_err().contains("no field `nope`"));
    }

    #[test]
    fn a_full_page_says_where_the_next_one_begins() {
        let row = |json: Json| json.as_object().unwrap().clone();
        let rows = [
            row(serde_json::json!({"id": "a", "title": "One"})),
            row(serde_json::json!({"id": "b", "title": null})),
        ];
        fn of(json: &str, rows: &[Map<String, Json>]) -> Option<Json> {
            q(json).next(rows)
        }
        let sorted = r#"{"model": "Task", "sort": {"field": "title"}, "limit": 2}"#;
        let next = of(sorted, &rows).unwrap();
        assert_eq!(next, serde_json::json!({"id": "b", "sort": null}));
        let after = serde_json::json!({"model": "Task", "after": next});
        serde_json::from_value::<ListQuery>(after).unwrap();
        assert_eq!(
            of(r#"{"model": "Task", "limit": 2}"#, &rows),
            Some(serde_json::json!({"id": "b"}))
        );
        assert_eq!(of(sorted, &rows[..1]), None, "not full");

        // A number that JavaScript would round comes and goes as text.
        let s = schema();
        for (n, sort) in [
            (
                9_007_199_254_740_991_i64,
                serde_json::json!(9_007_199_254_740_991_i64),
            ),
            (9_007_199_254_740_993, serde_json::json!("9007199254740993")),
            (i64::MIN, serde_json::json!("-9223372036854775808")),
        ] {
            let rows = [row(serde_json::json!({"id": "a", "budget": n}))];
            let query = r#"{"model": "Project", "sort": {"field": "budget"}, "limit": 1}"#;
            let next = of(query, &rows).unwrap();
            assert_eq!(next["sort"], sort);
            let mut query = q(query);
            query.after = serde_json::from_value(next).unwrap();
            let sql = list(&s, &query, None, Dialect::Sqlite).unwrap();
            assert!(sql.params.contains(&("after_sort".into(), Value::Int(n))));
            query.after = serde_json::from_str(r#"{"id": "a", "sort": "many"}"#).unwrap();
            let no = list(&s, &query, None, Dialect::Sqlite).unwrap_err();
            assert!(no.contains("`budget` is a number"), "{no}");
        }
        assert_eq!(of(r#"{"model": "Task", "limit": 2}"#, &[]), None);
    }

    #[test]
    fn a_summary_adds_up_only_numbers_that_are_there() {
        let s = schema();
        let of = |json: &str| {
            let of: Summary = serde_json::from_str(json).unwrap();
            summary_using(&s, &of, None, None, Dialect::Postgres, Strategy::default())
        };
        let groups = of(r#"{"model": "Task", "by": ["done", "project.name"]}"#).unwrap();
        assert!(groups.sql.contains("GROUP BY 1, 2"), "{}", groups.sql);
        assert!(groups.reached.contains("Project"));
        for (json, why) in [
            (
                r#"{"model": "Task", "sum": ["title"]}"#,
                "no number to add up",
            ),
            (
                r#"{"model": "Task", "min": ["title"]}"#,
                "no number or time",
            ),
            (r#"{"model": "Task", "by": ["nope"]}"#, "no field `nope`"),
            (
                r#"{"model": "Task", "by": ["done"], "sort": {"field": "sum.x"}}"#,
                "not in the summary",
            ),
        ] {
            assert!(of(json).unwrap_err().contains(why), "{json}");
        }
    }

    #[test]
    fn a_callers_own_records_come_in_the_order_of_an_index() {
        let sources = |index: &str, rule: &str| {
            let models = format!(
                "@tenant entity Shop {{ name: String, member: Role }};\n\
                 entity User {{ nick: String }};\n@indexes(\"{index}\")\n\
                 entity Note in [Shop] {{ shop: Shop, owner: User, made: Long, open: Bool }};"
            );
            let rules = format!(
                "permit (principal, action == Action::\"read\", resource is Note) when {{ {rule} }};"
            );
            let of = |name: &str, text: String| crate::Source {
                name: name.into(),
                text,
            };
            let files = [of("a.cedarschema", models), of("a.cedar", rules)];
            let compiled = crate::schema::compile(&files);
            let s = (compiled.schema).unwrap_or_else(|| panic!("{:?}", compiled.diagnostics));
            let q = q(r#"{"model": "Note", "sort": {"field": "made", "desc": true}}"#);
            let l = list(&s, &q, Some(&BTreeSet::new()), Dialect::Sqlite).unwrap();
            l.sql.contains("UNION ALL")
        };
        let own = "resource.owner == principal";
        for index in ["shop, owner, made", "owner, shop, made", "owner, made"] {
            assert!(!sources(index, own), "{index} has them in order");
        }
        assert!(!sources(
            "owner, made",
            "resource.open && resource.owner == principal"
        ));
        // With any other index they are gathered.
        for index in ["owner", "shop, made", "made, owner", "owner, made, shop"] {
            assert!(sources(index, own), "{index} does not");
        }
    }
}

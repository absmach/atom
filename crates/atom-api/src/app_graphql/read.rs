//! A selection of nested records as one list or get of the engine, and what
//! that answers as the records GraphQL picks from. No field of a record asks
//! the database: all of a request's records are read by its root fields.

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::dynamic::{FieldValue, ResolverContext};
use async_graphql::{Error, Name, SelectionField, Value as Gql};
use atom_app::{Filter, ListQuery, Op, Related, Sort};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::names::{By, Catalog, Of, Out};
use crate::app::{self, GetRequest, ListRequest};
use crate::error::AppError;
use crate::graphql::auth::gql_error;
use crate::state::AppState;
use atom_domain::auth::AuthContext;

/// What the lists that come with a record are called in the engine's answer:
/// no field begins with it.
const LIST: char = '@';

/// A record as the engine answered it, with the lists that came with it.
pub struct Row {
    values: Map<String, Value>,
    lists: HashMap<String, Vec<Arc<Row>>>,
}

impl Row {
    fn new(record: Value) -> Arc<Self> {
        let Value::Object(record) = record else {
            return Arc::new(Self {
                values: Map::new(),
                lists: HashMap::new(),
            });
        };
        let (mut values, mut lists) = (Map::new(), HashMap::new());
        for (name, value) in record {
            match value {
                Value::Array(of) if name.starts_with(LIST) => {
                    lists.insert(name, of.into_iter().map(Row::new).collect());
                }
                value => {
                    values.insert(name, value);
                }
            }
        }
        Arc::new(Self { values, lists })
    }
}

/// A record in the answer: one of the engine's, or one that a reference of it
/// leads to, whose values are under `at` (`shelf.room.`). Its lists are under
/// what the answer calls that, `called`: two aliases each have their own.
pub struct Node {
    row: Arc<Row>,
    at: String,
    called: String,
}

impl Node {
    fn first(row: &Arc<Row>, called: String) -> FieldValue<'static> {
        FieldValue::owned_any(Self {
            row: row.clone(),
            at: String::new(),
            called,
        })
    }

    /// The value of a field.
    pub fn value(&self, field: &str) -> Option<Gql> {
        let value = self.row.values.get(&format!("{}{field}", self.at))?;
        match value {
            Value::Null => None,
            value => Gql::from_json(value.clone()).ok(),
        }
    }

    /// The record that a reference leads to, as the field `key` of the answer;
    /// none that the caller may not read.
    pub fn one(&self, field: &str, key: &str) -> Option<FieldValue<'static>> {
        let at = format!("{}{field}.", self.at);
        let id = self.row.values.get(&format!("{at}id"))?;
        (!id.is_null()).then(|| {
            FieldValue::owned_any(Self {
                row: self.row.clone(),
                at,
                called: format!("{}{key}.", self.called),
            })
        })
    }

    /// The records of a set or a reverse, as the field `key` of the answer
    /// asked for them.
    pub fn many(&self, key: &str) -> FieldValue<'static> {
        let its = self.row.lists.get(&format!("{LIST}{}{key}", self.called));
        FieldValue::list(
            its.into_iter()
                .flatten()
                .map(|r| Self::first(r, String::new())),
        )
    }
}

/// A page of a list.
pub struct Page {
    rows: Vec<Arc<Row>>,
    pub next: Option<String>,
    pub total: Option<i64>,
}

impl Page {
    /// Its records, as the field `key` of the answer.
    pub fn nodes(&self, key: &str) -> FieldValue<'static> {
        FieldValue::list(self.rows.iter().map(|r| Node::first(r, format!("{key}."))))
    }
}

/// The name of a field in the answer.
pub fn key<'a>(field: &SelectionField<'a>) -> &'a str {
    field.alias().unwrap_or_else(|| field.name())
}

/// What is asked of one record: fields of it and of those it leads to, and
/// the records that belong to them.
#[derive(Default)]
struct Want {
    fields: Vec<String>,
    related: Vec<Related>,
}

/// Fields that are one in the answer, such as from two fragments, by what
/// they are and what they are called there.
type Grouped<'a> = IndexMap<(&'a str, &'a str), Vec<SelectionField<'a>>>;

fn grouped<'a>(fields: impl IntoIterator<Item = SelectionField<'a>>) -> Grouped<'a> {
    let mut out = Grouped::new();
    for field in fields {
        out.entry((field.name(), key(&field)))
            .or_default()
            .push(field);
    }
    out
}

fn under<'a>(fields: &[SelectionField<'a>]) -> Vec<SelectionField<'a>> {
    fields.iter().flat_map(|f| f.selection_set()).collect()
}

impl Want {
    /// Everything `fields` ask of a record of `of`.
    fn new<'a>(catalog: &Catalog, of: &Of, fields: Vec<SelectionField<'a>>) -> Result<Self, Error> {
        let mut want = Self::default();
        want.add(catalog, of, fields, "", "")?;
        Ok(want)
    }

    /// The same of the record that is `at` in the engine's answer, and `called`
    /// so in ours.
    fn add<'a>(
        &mut self,
        catalog: &Catalog,
        of: &Of,
        fields: Vec<SelectionField<'a>>,
        at: &str,
        called: &str,
    ) -> Result<(), Error> {
        self.value(format!("{at}id"));
        for ((name, key), same) in grouped(fields) {
            match of.out.get(name) {
                // `__typename`.
                None => {}
                Some(Out::Value(field)) => self.value(format!("{at}{field}")),
                Some(Out::One { field, target }) => {
                    let at = format!("{at}{field}.");
                    let called = format!("{called}{key}.");
                    self.add(catalog, &catalog.models[target], under(&same), &at, &called)?;
                }
                Some(Out::Many { field, target }) => {
                    let target = &catalog.models[target];
                    let want = Self::new(catalog, target, under(&same))?;
                    let args = Args::of(&same[0])?;
                    for other in &same[1..] {
                        if Args::of(other)? != args {
                            return Err(two_ways(key));
                        }
                    }
                    self.related.push(Related {
                        field: format!("{at}{field}"),
                        name: Some(format!("{LIST}{called}{key}")),
                        filters: args.filters(catalog, target)?,
                        search: args.text("search")?,
                        sort: args.sort(target)?,
                        joins: Vec::new(),
                        fields: want.fields,
                        related: want.related,
                        limit: args.first()?,
                    });
                }
            }
        }
        Ok(())
    }

    fn value(&mut self, field: String) {
        if !self.fields.contains(&field) {
            self.fields.push(field);
        }
    }
}

/// One field of the answer cannot be both.
pub fn two_ways(key: &str) -> Error {
    Error::new(format!(
        "`{key}` is asked for in two ways: give one of them another alias"
    ))
}

/// The arguments of a field, as JSON.
#[derive(Clone, PartialEq)]
pub struct Args(Map<String, Value>);

impl Args {
    pub fn of(field: &SelectionField) -> Result<Self, Error> {
        let mut args = Map::new();
        for (name, value) in field.arguments()? {
            args.insert(name.to_string(), value.into_json()?);
        }
        Ok(Self(args))
    }

    /// The arguments of a write. Where a variable stands that was not sent,
    /// nothing was said, and [`Args::of`] has a null: that would clear a value.
    pub fn sent(ctx: &ResolverContext<'_>) -> Result<Self, Error> {
        let (field, asked) = (&ctx.ctx.item.node, ctx.ctx.query_env);
        let mut args = Map::new();
        for (name, value) in &field.arguments {
            let value = value.node.clone().into_const_with(|name| {
                if let Some(sent) = asked.variables.get(&name) {
                    return Ok(sent.clone());
                }
                let mut all = asked.operation.node.variable_definitions.iter();
                match all.find(|d| d.node.name.node == name).map(|d| &d.node) {
                    Some(d) if d.default_value.is_some() || !d.var_type.node.nullable => d
                        .default_value()
                        .cloned()
                        .ok_or_else(|| Error::new(format!("`${name}` is needed"))),
                    _ => Ok(unsent()),
                }
            })?;
            if value != unsent() {
                args.insert(name.node.to_string(), said(value).into_json()?);
            }
        }
        Ok(Self(args))
    }

    /// An argument that was given, and not as null.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name).filter(|v| !v.is_null())
    }

    pub fn text(&self, name: &str) -> Result<Option<String>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(t)) => Ok(Some(t.clone())),
            Some(_) => Err(Error::new(format!("`{name}` is a text"))),
        }
    }

    pub fn long(&self, name: &str) -> Result<Option<i64>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => (v.as_i64().map(Some))
                .ok_or_else(|| Error::new(format!("`{name}` is a whole number"))),
        }
    }

    pub fn id(&self, name: &str) -> Result<Option<Uuid>, Error> {
        let Some(text) = self.text(name)? else {
            return Ok(None);
        };
        (Uuid::parse_str(&text).map(Some))
            .map_err(|_| Error::new(format!("`{name}` is the id of no record")))
    }

    pub fn needed(&self, name: &str) -> Result<Uuid, Error> {
        self.id(name)?
            .ok_or_else(|| Error::new(format!("`{name}` is needed")))
    }

    pub fn object(&self, name: &str) -> Map<String, Value> {
        match self.get(name) {
            Some(Value::Object(of)) => of.clone(),
            _ => Map::new(),
        }
    }

    fn first(&self) -> Result<Option<u32>, Error> {
        let Some(n) = self.long("first")? else {
            return Ok(None);
        };
        match u32::try_from(n) {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(Error::new("`first` is 1 or more")),
        }
    }

    fn sort(&self, of: &Of) -> Result<Option<Sort>, Error> {
        let Some(sort) = self.get("sort") else {
            return Ok(None);
        };
        let field = sort["field"].as_str().and_then(|f| of.sorts.get(f));
        Ok(Some(Sort {
            field: (field.cloned())
                .ok_or_else(|| Error::new(format!("a sort of {} names a field of it", of.ty)))?,
            desc: sort["desc"].as_bool().unwrap_or(false),
        }))
    }

    fn filters(&self, catalog: &Catalog, of: &Of) -> Result<Vec<Filter>, Error> {
        match self.get("filter") {
            None => Ok(Vec::new()),
            Some(filter) => filters(catalog, of, filter),
        }
    }
}

/// In place of a variable that was not sent: no name of an enum is empty.
fn unsent() -> Gql {
    Gql::Enum(Name::new(""))
}

/// `value` without the fields that were not sent. An item of a list keeps its
/// place, as null.
fn said(value: Gql) -> Gql {
    match value {
        Gql::Object(of) => Gql::Object(
            of.into_iter()
                .filter(|(_, v)| *v != unsent())
                .map(|(k, v)| (k, said(v)))
                .collect(),
        ),
        Gql::List(of) => Gql::List(of.into_iter().map(said).collect()),
        value if value == unsent() => Gql::Null,
        value => value,
    }
}

/// What `filter` asks of a record of `of`, all of it. A null is refused where
/// a value belongs, and so is a variable that was not sent: left out by
/// mistake, it would find more, and not less.
fn filters(catalog: &Catalog, of: &Of, filter: &Value) -> Result<Vec<Filter>, Error> {
    let none = |name: &str| {
        Error::new(format!(
            "`{name}` in a filter of {} is null: leave it out, or ask whether it `isNull`",
            of.ty
        ))
    };
    let one = |field: &str, op, value| Filter {
        field: field.into(),
        op,
        value,
        values: Vec::new(),
        filters: Vec::new(),
    };
    let mut out = Vec::new();
    for (name, asked) in filter.as_object().into_iter().flatten() {
        let Some(asked) = asked.as_object() else {
            return Err(none(name));
        };
        let field = match of.filters.get(name) {
            None => return Err(Error::new(format!("{} has no `{name}`", of.ty))),
            Some(By::Value(field)) => field,
            Some(By::Has { field, target }) => {
                let its = Value::Object(asked.clone());
                out.push(Filter {
                    filters: filters(catalog, &catalog.models[target], &its)?,
                    ..one(field, Op::Has, None)
                });
                continue;
            }
        };
        for (op, value) in asked {
            if value.is_null() {
                return Err(none(&format!("{name}.{op}")));
            }
            let op = match op.as_str() {
                "eq" => Op::Eq,
                "ne" => Op::Ne,
                "lt" => Op::Lt,
                "le" => Op::Le,
                "gt" => Op::Gt,
                "ge" => Op::Ge,
                "in" => Op::In,
                _ if *value == true => Op::IsNull,
                _ => Op::NotNull,
            };
            let wrong = |_| Error::new(format!("`{name}` is not compared with {value}"));
            let mut f = one(field, op, None);
            match op {
                Op::IsNull | Op::NotNull => {}
                Op::In => {
                    f.values = serde_json::from_value(listed(value.clone())).map_err(wrong)?
                }
                _ => f.value = Some(serde_json::from_value(value.clone()).map_err(wrong)?),
            }
            out.push(f);
        }
    }
    Ok(out)
}

/// GraphQL takes one value for a list of one.
pub fn listed(value: Value) -> Value {
    match value {
        Value::Array(_) => value,
        one => Value::Array(vec![one]),
    }
}

/// Who asks, and of what Atom.
pub fn caller<'a>(ctx: &'a ResolverContext<'_>) -> Result<(&'a AppState, &'a AuthContext), Error> {
    let auth = ctx.data_opt::<AuthContext>();
    Ok((
        ctx.data::<AppState>()?,
        auth.ok_or_else(|| gql_error(AppError::unauthorized("sign in first")))?,
    ))
}

/// `items(filter, search, sort, first, after)`.
pub async fn many(
    catalog: &Catalog<'_>,
    of: &Of<'_>,
    ctx: ResolverContext<'_>,
) -> Result<Option<FieldValue<'static>>, Error> {
    let (state, auth) = caller(&ctx)?;
    let req = {
        let field = ctx.field();
        let args = Args::of(&field)?;
        let page: Vec<SelectionField> = field.selection_set().collect();
        let asked = |name: &str| page.iter().any(|f| f.name() == name);
        let mut want = Want::default();
        for ((name, key), same) in grouped(page.iter().cloned()) {
            if name == "nodes" {
                want.add(catalog, of, under(&same), "", &format!("{key}."))?;
            }
        }
        let after = match args.text("after")? {
            None => None,
            Some(text) => {
                let read = URL_SAFE_NO_PAD.decode(text).ok();
                let cursor = read.and_then(|t| serde_json::from_slice(&t).ok());
                Some(cursor.ok_or_else(|| Error::new("`after` is the `next` of a page before"))?)
            }
        };
        // Only the total is wanted: one record is read beside it.
        let first = match (args.first()?, asked("nodes") || asked("next")) {
            (first, true) => first,
            (_, false) => Some(1),
        };
        ListRequest {
            tenant_id: args.id("tenantId")?,
            total: asked("total"),
            query: ListQuery {
                model: of.model().into(),
                filters: args.filters(catalog, of)?,
                search: args.text("search")?,
                sort: args.sort(of)?,
                joins: Vec::new(),
                fields: want.fields,
                related: want.related,
                limit: first,
                after,
            },
        }
    };
    let mut page = app::list(state, auth, req).await.map_err(gql_error)?;
    let rows = match page["items"].take() {
        Value::Array(items) => items.into_iter().map(Row::new).collect(),
        _ => Vec::new(),
    };
    let next = page.get("next").filter(|n| !n.is_null());
    Ok(Some(FieldValue::owned_any(Page {
        rows,
        next: next.map(|n| URL_SAFE_NO_PAD.encode(n.to_string())),
        total: page["total"].as_i64(),
    })))
}

/// `item(id)`: null for one that is not there or not theirs to read.
pub async fn one(
    catalog: &Catalog<'_>,
    of: &Of<'_>,
    ctx: ResolverContext<'_>,
) -> Result<Option<FieldValue<'static>>, Error> {
    let (state, auth) = caller(&ctx)?;
    let req = {
        let field = ctx.field();
        let args = Args::of(&field)?;
        let (id, tenant) = (args.needed("id")?, args.id("tenantId")?);
        record(catalog, of, field.selection_set().collect(), id, tenant)?
    };
    read(state, auth, req).await
}

/// What reads record `id` with everything `fields` ask of it.
pub fn record(
    catalog: &Catalog,
    of: &Of,
    fields: Vec<SelectionField>,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<GetRequest, Error> {
    let want = Want::new(catalog, of, fields)?;
    Ok(GetRequest {
        tenant_id,
        model: of.model().into(),
        id,
        joins: Vec::new(),
        fields: want.fields,
        related: want.related,
    })
}

pub async fn read(
    state: &AppState,
    auth: &AuthContext,
    req: GetRequest,
) -> Result<Option<FieldValue<'static>>, Error> {
    match app::get(state, auth, req).await {
        Ok(record) => Ok(Some(Node::first(&Row::new(record), String::new()))),
        Err(AppError::NotFound(_)) => Ok(None),
        Err(e) => Err(gql_error(e)),
    }
}

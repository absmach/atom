//! A selection of nested records as one list or get of the engine, and what
//! that answers as the records GraphQL picks from. No field of a record asks
//! the database: all of a request's records are read by its root fields.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_graphql::dynamic::{FieldValue, ResolverContext};
use async_graphql::{Error, SelectionField, Value as Gql};
use atom_app::{Allowed, Asked, Filter, ListQuery, Op, Related, Sort, MAX_RECORDS};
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
    fn new(record: Map<String, Value>) -> Arc<Self> {
        let (mut values, mut lists) = (Map::new(), HashMap::new());
        for (name, value) in record {
            match value {
                Value::Array(of) if name.starts_with(LIST) => {
                    let its = of.into_iter().filter_map(|r| match r {
                        Value::Object(r) => Some(Row::new(r)),
                        _ => None,
                    });
                    lists.insert(name, its.collect());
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
    /// What the caller may do with the records of the whole answer.
    allowed: Arc<Allowed>,
    at: String,
    called: String,
}

impl Node {
    fn first(row: &Arc<Row>, allowed: &Arc<Allowed>, called: String) -> FieldValue<'static> {
        FieldValue::owned_any(Self {
            row: row.clone(),
            allowed: allowed.clone(),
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
                allowed: self.allowed.clone(),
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
                .map(|r| Self::first(r, &self.allowed, String::new())),
        )
    }

    /// Those of the actions in `args` that the caller may do with it, a record
    /// of `of`: each once.
    pub fn allowed(&self, of: &Of, args: &Args) -> Result<Gql, Error> {
        let id = self.value("id").and_then(|id| match id {
            Gql::String(id) => Some(id),
            _ => None,
        });
        let its = id.and_then(|id| self.allowed.get(of.model())?.get(&id)?.as_array());
        let may = |action: &str| its.is_some_and(|its| its.iter().any(|a| a == action));
        let mut out = Vec::new();
        for (name, action) in args.actions(of)? {
            let name = Gql::from(name.as_str());
            if may(action) && !out.contains(&name) {
                out.push(name);
            }
        }
        Ok(Gql::List(out))
    }
}

/// A page of a list.
pub struct Page {
    rows: Vec<Arc<Row>>,
    allowed: Arc<Allowed>,
    pub next: Option<String>,
    pub total: Option<i64>,
}

impl Page {
    /// Its records, as the field `key` of the answer.
    pub fn nodes(&self, key: &str) -> FieldValue<'static> {
        let node = |r| Node::first(r, &self.allowed, format!("{key}."));
        FieldValue::list(self.rows.iter().map(node))
    }
}

/// The name of a field in the answer.
pub fn key<'a>(field: &SelectionField<'a>) -> &'a str {
    field.alias().unwrap_or_else(|| field.name())
}

/// What is asked of one record: fields of it and of those it leads to, the
/// records that belong to them, and what may be done with each.
#[derive(Default)]
struct Want {
    fields: Vec<String>,
    related: Vec<Related>,
    asked: Vec<Asked>,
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

/// The arguments of `same`, fields that are one in the answer, as `key`.
fn args_of(key: &str, same: &[SelectionField]) -> Result<Args, Error> {
    let args = Args::of(&same[0])?;
    for other in &same[1..] {
        if Args::of(other)? != args {
            return Err(Error::new(format!(
                "`{key}` is asked for in two ways: give one of them another alias"
            )));
        }
    }
    Ok(args)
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
                    let args = args_of(key, &same)?;
                    let list = format!("{LIST}{called}{key}");
                    self.asked.extend(want.asked.into_iter().map(|mut its| {
                        its.under.insert(0, list.clone());
                        its
                    }));
                    self.related.push(Related {
                        field: format!("{at}{field}"),
                        name: Some(list),
                        filters: args.filters(catalog, target)?,
                        search: args.text("search")?,
                        sort: args.sort(target)?,
                        joins: Vec::new(),
                        fields: want.fields,
                        related: want.related,
                        sets: Vec::new(),
                        limit: args.first()?,
                    });
                }
                Some(Out::Allowed) => {
                    let named = args_of(key, &same)?.actions(of)?;
                    if !named.is_empty() {
                        self.asked.push(Asked {
                            model: of.model().into(),
                            actions: named.into_iter().map(|(_, a)| a.clone()).collect(),
                            under: Vec::new(),
                            id: format!("{at}id"),
                        });
                    }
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

/// The arguments of a field, as JSON.
#[derive(PartialEq)]
pub struct Args(Map<String, Value>);

impl Args {
    pub fn of(field: &SelectionField) -> Result<Self, Error> {
        let mut args = Map::new();
        for (name, value) in field.arguments()? {
            args.insert(name.to_string(), value.into_json()?);
        }
        Ok(Self(args))
    }

    /// An argument that was given, perhaps as null.
    pub fn given(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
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

    /// The actions named, by what GraphQL calls each.
    fn actions<'a>(&self, of: &'a Of) -> Result<Vec<(&'a String, &'a String)>, Error> {
        let named = listed(self.get("actions").cloned().unwrap_or_default());
        let known = |name: &Value| {
            (name.as_str().and_then(|n| of.actions.get_key_value(n)))
                .ok_or_else(|| Error::new(format!("{} has no action {name}", of.ty)))
        };
        named.as_array().into_iter().flatten().map(known).collect()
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

/// What `filter` asks of a record of `of`, all of it. A null is refused where
/// a value belongs, and a query has one for a variable that was not sent: left
/// out by mistake, it would find more, and not less.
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

/// The records that a request may still bring, over all of its root fields: a
/// list on its own is held to the same number.
pub struct Left(Mutex<u64>);

impl Default for Left {
    fn default() -> Self {
        Self(Mutex::new(MAX_RECORDS))
    }
}

impl Left {
    fn take(ctx: &ResolverContext<'_>, of: &ListQuery) -> Result<(), Error> {
        let left = &ctx.data::<Self>()?.0;
        let mut left = left.lock().unwrap_or_else(|e| e.into_inner());
        *left = left.checked_sub(of.most()).ok_or_else(|| {
            Error::new(format!(
                "{MAX_RECORDS} is the most records that one request may bring, all its fields together: ask for smaller limits"
            ))
        })?;
        Ok(())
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
            actions: None,
            asked: want.asked,
            query: ListQuery {
                model: of.model().into(),
                filters: args.filters(catalog, of)?,
                search: args.text("search")?,
                sort: args.sort(of)?,
                joins: Vec::new(),
                fields: want.fields,
                related: want.related,
                sets: Vec::new(),
                limit: first,
                after,
            },
        }
    };
    Left::take(&ctx, &req.query)?;
    let page = app::list_page(state, auth, &req).await.map_err(gql_error)?;
    let next = req.query.next(&page.items);
    Ok(Some(FieldValue::owned_any(Page {
        rows: page.items.into_iter().map(Row::new).collect(),
        allowed: Arc::new(page.allowed),
        next: next.map(|n| URL_SAFE_NO_PAD.encode(n.to_string())),
        total: page.total,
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
    read(&ctx, state, auth, req).await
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
        sets: Vec::new(),
        asked: want.asked,
    })
}

pub async fn read(
    ctx: &ResolverContext<'_>,
    state: &AppState,
    auth: &AuthContext,
    req: GetRequest,
) -> Result<Option<FieldValue<'static>>, Error> {
    let of = ListQuery {
        related: req.related,
        limit: Some(1),
        ..ListQuery::default()
    };
    Left::take(ctx, &of)?;
    let req = GetRequest {
        related: of.related,
        ..req
    };
    let mut page = app::get_page(state, auth, req).await.map_err(gql_error)?;
    let allowed = Arc::new(page.allowed);
    let record = page.items.pop().map(Row::new);
    Ok(record.map(|row| Node::first(&row, &allowed, String::new())))
}

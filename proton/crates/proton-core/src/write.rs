//! Writes as plans: create, update, delete, and adding or removing a member
//! of a set field. Each plan writes only where the caller's rules allow it,
//! in one statement, and returns the id of what it wrote: no row back means
//! the write was refused (or there was nothing to write). Checking and
//! writing at once leaves no window between the two.
//!
//! The rules are the ones lists and checks use: `create` holds on the new
//! record, `update` and every touched field's update rule on the record as it
//! is, `delete` on the record, and a set field's update rule for a member
//! added or removed. What an update leaves is checked too: see
//! [`update_result_plan`].
//!
//! An update never moves a record to another tenant: the rules speak for the
//! request's tenant only. On Atom, what Atom keeps of a caller or a tenant
//! (its status, who manages it, its revision) is not written here at all, and
//! one its bootstrap configuration manages is not written, as Atom's own API
//! has it. Nor is a caller or a tenant deleted here: that ends its sessions
//! and revokes its credentials, which Atom's own API does.

use crate::contract::{bind, column_type, missing, AccessContext, Bind, ColumnType, Plan, Source};
use crate::list::{self, Value};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{Field, FieldType, Lit, Model, Runtime, Schema, Scope, Stamp, EXACT};
use crate::sql::{self, ident, kind_column, Dialect};
use std::collections::{BTreeMap, BTreeSet};

/// Field values to write, by field name; `None` writes NULL.
pub type Values = BTreeMap<String, Option<Value>>;

/// A value bound to the plan, with its type.
struct Param {
    value: Option<Value>,
    ty: ColumnType,
}

fn model<'a>(schema: &'a Schema, name: &str) -> Result<&'a Model, String> {
    schema
        .models
        .get(name)
        .ok_or_else(|| format!("unknown model `{name}`"))
}

/// The row filter for `target` on alias `t`, with the caller's roles folded
/// in; nothing passes for a non-member inside a tenant.
fn filter(
    schema: &Schema,
    m: &Model,
    target: Target,
    ctx: &AccessContext,
    d: Dialect,
    t: &str,
) -> String {
    if !ctx.admitted(schema) && m.scope != Scope::Global {
        return "1 = 0".into();
    }
    let roles = ctx.plan_roles(schema);
    let rule = sql::filter_on(schema, &m.name, &target, Some(&roles), d, t);
    match ctx.reach_sql(&m.name, &target, t, d) {
        Some(c) => format!("({c}) AND ({rule})"),
        None => rule,
    }
}

/// Whether `m` holds Atom's own objects: its callers, or its tenants. They
/// are made and deleted through Atom's own API.
pub fn atoms_own(schema: &Schema, m: &Model) -> bool {
    schema.runtime == Runtime::Atom
        && (m.principal.is_some() || schema.tenant.as_ref() == Some(&m.name))
}

/// Whether Atom keeps field `f` of its callers and tenants: changing one
/// takes more than writing it (sessions, caches, who may).
pub fn kept(schema: &Schema, m: &Model, f: &Field) -> bool {
    atoms_own(schema, m)
        && match f.column.as_str() {
            "status" | "managed_by" => true,
            "revision" => m.principal.is_some(),
            _ => false,
        }
}

/// Refused when `values` name a field Atom keeps.
fn refuse_kept(schema: &Schema, m: &Model, values: &Values) -> Result<(), String> {
    let kept = |f: &&String| m.fields.get(*f).is_some_and(|f| kept(schema, m, f));
    match values.keys().find(kept) {
        Some(f) => Err(format!(
            "{}.{f} is kept by Atom: change it through Atom's own API",
            m.name
        )),
        None => Ok(()),
    }
}

/// Refused when `values` give the tenant a time zone the time zone
/// database does not know: the clock rules read would be UTC's.
fn refuse_unknown_zone(schema: &Schema, m: &Model, values: &Values) -> Result<(), String> {
    if schema.tenant.as_deref() != Some(m.name.as_str()) {
        return Ok(());
    }
    match values.get(crate::schema::TIME_ZONE) {
        Some(Some(Value::Text(z))) if !crate::clock::known(z) => Err(format!(
            "`{}` must name a time zone, such as Europe/Belgrade: {z:?} is none",
            crate::schema::TIME_ZONE
        )),
        _ => Ok(()),
    }
}

/// `values` with the times the runtime sets: on a new record its
/// `@created` and `@updated` fields, on a change its `@updated` ones. A
/// client never gives one: a time it chose would let it past a rule that
/// reads the time.
fn stamped(m: &Model, values: &Values, ctx: &AccessContext, new: bool) -> Result<Values, String> {
    if let Some(f) = values
        .keys()
        .find(|f| m.fields.get(*f).is_some_and(|f| f.stamp.is_some()))
    {
        return Err(match m.fields[f].stamp {
            Some(Stamp::Revision) => format!(
                "{}.{f} counts the writes to the record: leave it out, and send the one you \
                 changed as expected_revision",
                m.name
            ),
            Some(Stamp::Deleted) => format!(
                "{}.{f} is set when the record is deleted: leave it out",
                m.name
            ),
            _ => format!(
                "{}.{f} is set when the record is written: leave it out",
                m.name
            ),
        });
    }
    let mut values = values.clone();
    for f in m.fields.values() {
        if f.stamp == Some(Stamp::Updated) || (new && f.stamp == Some(Stamp::Created)) {
            values.insert(f.name.clone(), Some(Value::Int(ctx.now)));
        }
    }
    Ok(values)
}

/// The condition that nobody wrote record `t` since the caller read it, and
/// what to set to count this write. A model with a `@revision` takes the one
/// that was read with every change; another has none to compare.
fn unmoved(
    m: &Model,
    expected: Option<i64>,
    params: &mut BTreeMap<String, Param>,
) -> Result<Option<(String, String)>, String> {
    let (f, expected) = match (m.revision(), expected) {
        (Some(f), Some(expected)) => (f, expected),
        (Some(f), None) => {
            return Err(format!(
                "`{}` counts its writes: send the `{}` you read as expected_revision",
                m.name, f.name
            ))
        }
        (None, Some(_)) => {
            return Err(format!(
                "`{}` keeps no revision: leave out expected_revision",
                m.name
            ))
        }
        (None, None) => return Ok(None),
    };
    params.insert(
        "expected".into(),
        Param {
            value: Some(Value::Int(expected)),
            ty: ColumnType::Scalar {
                scalar: crate::schema::Scalar::BigInt,
            },
        },
    );
    let c = ident(&f.column);
    Ok(Some((
        format!("t.{c} = :expected"),
        format!("{c} = t.{c} + 1"),
    )))
}

/// Refused when a text in `values` does not have its field's `@pattern`,
/// or has what the field rejects. PostgreSQL checks this again in the
/// table; SQLite, which has no regular expressions, only here.
fn refuse_unmatched(m: &Model, values: &Values) -> Result<(), String> {
    for (name, v) in values {
        let (Some(f), Some(Value::Text(t))) = (m.fields.get(name), v) else {
            continue;
        };
        let has = |p: &str| {
            regex::Regex::new(p)
                .map(|r| r.is_match(t))
                .map_err(|e| format!("{}.{name}: pattern {p:?}: {e}", m.name))
        };
        if let Some(p) = &f.pattern {
            if !has(p)? {
                return Err(format!("`{name}` must match {p}"));
            }
        }
        if let Some(p) = &f.reject {
            if has(p)? {
                return Err(format!("`{name}` must not match {p}"));
            }
        }
    }
    Ok(())
}

/// Refused when a number in `values` is beyond what its field holds, or what a
/// rule can add up.
fn refuse_beyond(schema: &Schema, m: &Model, values: &Values) -> Result<(), String> {
    for (name, v) in values {
        if let (Some(f), Some(Value::Int(i))) = (m.fields.get(name), v) {
            beyond(schema, m, f, *i).map_or(Ok(()), Err)?;
        }
    }
    Ok(())
}

/// Why field `f` of `m` does not take the number `i`, if it does not: it is
/// beyond what the field holds, or what a rule can add up. The database holds
/// any of 64 bits, so whoever writes one asks this.
pub fn beyond(schema: &Schema, m: &Model, f: &Field, i: i64) -> Option<String> {
    let holds = number(f)?.most();
    let rule = schema.limits.get(&(m.name.clone(), f.name.clone()));
    let most = rule.map_or(holds, |l| holds.min(*l));
    let more = match most == EXACT {
        true => ". A field of @type(\"bigint\") holds more",
        false => "",
    };
    let why = format!("`{}` must be between -{most} and {most}{more}", f.name);
    (i.unsigned_abs() > most as u64).then_some(why)
}

/// What kind of number `f` is, if it is one.
fn number(f: &Field) -> Option<crate::schema::Scalar> {
    match f.ty {
        FieldType::Scalar { scalar } if scalar.is_numeric() => Some(scalar),
        _ => None,
    }
}

/// Whether a change of `f` may be an amount to add: it is a number that is
/// always there, and that no rule or lock works with as it was sent.
pub fn adds(schema: &Schema, m: &Model, f: &Field) -> bool {
    let taken = (m.no_overlap.as_ref()).is_some_and(|o| o.start == f.name || o.end == f.name);
    let limited = || {
        let of = (m.name.clone(), f.name.clone());
        schema.limits.contains_key(&of)
    };
    number(f).is_some() && !f.optional && !taken && !limited()
}

/// What to add to each column, where `added` names its field, and the most it
/// holds.
fn amounts(
    schema: &Schema,
    m: &Model,
    values: &Values,
    added: &BTreeSet<String>,
) -> Result<BTreeMap<String, (i64, i64)>, String> {
    let amount = |name: &String| {
        let f = (m.fields.get(name)).filter(|f| adds(schema, m, f));
        match (f.and_then(|f| Some((f, number(f)?))), values.get(name)) {
            (Some((f, scalar)), Some(Some(Value::Int(n)))) => {
                Ok((f.column.clone(), (*n, scalar.most())))
            }
            _ => Err(format!(
                "{}.{name} takes a value, not an amount to add",
                m.name
            )),
        }
    };
    added.iter().map(amount).collect()
}

/// Refused when `values` put the record in a tenant other than the request's.
fn refuse_move(
    schema: &Schema,
    m: &Model,
    values: &Values,
    ctx: &AccessContext,
) -> Result<(), String> {
    match schema.tenant_field(m).and_then(|f| values.get_key_value(f)) {
        Some((f, to)) if *to != ctx.tenant => Err(format!(
            "{}.{f}: an update does not move a record to another tenant",
            m.name
        )),
        _ => Ok(()),
    }
}

/// `rule` on alias `t`, and that Atom's bootstrap configuration does not
/// manage the record.
fn unless_managed(schema: &Schema, m: &Model, rule: String, t: &str) -> String {
    match atoms_own(schema, m) {
        true => format!("({rule}) AND COALESCE({t}.\"managed_by\", '') <> 'config'"),
        false => rule,
    }
}

/// Bind `text`: the caller's context, the record, and the plan's own values.
fn finish(
    text: &str,
    params: &BTreeMap<String, Param>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let (sql, binds) = bind(text, d, |name| {
        let (source, value, ty) = match name {
            "caller" => (Source::Caller, Some(ctx.caller.id.clone()), ColumnType::Id),
            "caller_kind" => (
                Source::CallerKind,
                Some(Value::Text(ctx.caller.kind.clone())),
                ColumnType::PrincipalKind,
            ),
            "tenant" => (Source::Tenant, ctx.tenant.clone(), ColumnType::Id),
            n if n.starts_with("clock_") => crate::contract::clock_bind(n, &ctx.clock)?,
            "now" => (
                Source::Now,
                Some(Value::Int(ctx.now)),
                ColumnType::Scalar {
                    scalar: crate::schema::Scalar::Timestamp,
                },
            ),
            other => {
                let p = params.get(other).ok_or_else(|| missing(other))?;
                (Source::Query { name: other.into() }, p.value.clone(), p.ty)
            }
        };
        Ok(Bind { source, value, ty })
    })?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: Vec::new(),
    })
}

fn column(schema: &Schema, m: &Model, field: &str, name: &str) -> Result<ColumnType, String> {
    column_type(
        schema,
        &list::Column {
            name: name.into(),
            model: m.name.clone(),
            field: field.into(),
            masked: false,
        },
    )
}

/// Whether field `f` puts its record in another one that is not a caller: a
/// note in a collection, an app in a project. Its update rule speaks for both
/// ends of a move, the record left and the record entered. A reference to a
/// caller (an owner, an assignee) is handed over by whoever holds it, so its
/// rule speaks for the record as it was.
pub(crate) fn moves(schema: &Schema, f: &Field) -> bool {
    matches!(&f.ty, FieldType::Ref { target } if schema.models[target].principal.is_none())
}

fn lit(l: &Lit) -> Value {
    match l {
        Lit::Bool(b) => Value::Bool(*b),
        Lit::Int(i) => Value::Int(*i),
        Lit::Str(s) => Value::Text(s.clone()),
    }
}

/// The columns and parameters writing `values` to fields of `m` takes: a
/// reference to a principal is `"kind:id"`, and writes its kind column too.
fn assignments(
    schema: &Schema,
    m: &Model,
    values: &Values,
    params: &mut BTreeMap<String, Param>,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (i, (name, value)) in values.iter().enumerate() {
        let f = m
            .fields
            .get(name)
            .ok_or_else(|| format!("`{}` has no field `{name}`", m.name))?;
        let p = format!("w{i}");
        match &f.ty {
            FieldType::Many { .. } => {
                return Err(format!(
                    "{}.{name} is a set: add and remove its members",
                    m.name
                ))
            }
            FieldType::PrincipalRef => {
                let (kind, id) = match value {
                    Some(Value::Text(s)) => {
                        let (k, id) = s
                            .split_once(':')
                            .ok_or_else(|| format!("{name} is \"kind:id\""))?;
                        let id = id
                            .parse::<i64>()
                            .map_or_else(|_| Value::Text(id.into()), Value::Int);
                        (Some(Value::Text(k.into())), Some(id))
                    }
                    None => (None, None),
                    Some(_) => return Err(format!("{name} is \"kind:id\"")),
                };
                params.insert(
                    format!("{p}k"),
                    Param {
                        value: kind,
                        ty: ColumnType::PrincipalKind,
                    },
                );
                params.insert(
                    p.clone(),
                    Param {
                        value: id,
                        ty: ColumnType::Id,
                    },
                );
                out.push((kind_column(&f.column), format!(":{p}k")));
                out.push((f.column.clone(), format!(":{p}")));
            }
            _ => {
                if value.is_none() && !f.optional {
                    return Err(format!("{}.{name} is required", m.name));
                }
                params.insert(
                    p.clone(),
                    Param {
                        value: value.clone(),
                        ty: column(schema, m, name, name)?,
                    },
                );
                out.push((f.column.clone(), format!(":{p}")));
            }
        }
    }
    Ok(out)
}

/// Create a record of `model` with `values`, where the caller's create rule
/// holds on it. Fields left out take their default, or NULL; the tenant
/// reference defaults to the request tenant. Returns the new id. On Atom the
/// id is made here: one a caller chose could be that of a deleted record, with
/// whatever still names it. Atom's callers and tenants are refused: there is
/// more to one than its row.
pub fn create_plan(
    schema: &Schema,
    model_name: &str,
    values: &Values,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    refuse_kept(schema, m, values)?;
    if atoms_own(schema, m) {
        return Err(format!(
            "{model_name} is Atom's own: make it through Atom's own API"
        ));
    }
    let mut values = stamped(m, values, ctx, true)?;
    let tenant_field = schema.tenant_field(m).filter(|f| matches!(&m.fields[*f].ty, FieldType::Ref { target } if Some(target) == schema.tenant.as_ref()));
    if let (Some(f), Some(t)) = (tenant_field, &ctx.tenant) {
        values
            .entry(f.to_string())
            .or_insert_with(|| Some(t.clone()));
    }
    for f in m.fields.values() {
        if values.contains_key(&f.name) || matches!(f.ty, FieldType::Many { .. }) {
            continue;
        }
        match &f.default {
            Some(l) => {
                values.insert(f.name.clone(), Some(lit(l)));
            }
            // The rule may read it: the new record has the column, as NULL.
            None if f.optional => {
                values.insert(f.name.clone(), None);
            }
            // In a request with none, no record has the tenant that the
            // schema gives this one: the rule refuses it.
            None if tenant_field == Some(f.name.as_str()) && f.implicit => {
                values.insert(f.name.clone(), None);
            }
            None if f.implicit => {}
            None => return Err(format!("{model_name}.{} is required", f.name)),
        }
    }
    refuse_unmatched(m, &values)?;
    refuse_beyond(schema, m, &values)?;
    refuse_unknown_zone(schema, m, &values)?;
    let id = values.remove("id").flatten();
    let mut params = BTreeMap::new();
    let mut cols = assignments(schema, m, &values, &mut params)?;
    // The id: given (Proton's own runtime), or made here (Atom's UUIDs).
    let id_expr = match (id, schema.runtime, d) {
        (Some(_), Runtime::Atom, _) => {
            return Err(format!("{model_name}.id is made by Atom: leave it out"))
        }
        (Some(v), Runtime::Proton, _) => {
            params.insert(
                "record".into(),
                Param {
                    value: Some(v),
                    ty: ColumnType::Id,
                },
            );
            ":record".to_string()
        }
        (None, Runtime::Atom, Dialect::Postgres) => "gen_random_uuid()".into(),
        (None, Runtime::Atom, Dialect::Sqlite) => format!("({})", sql::sqlite_uuid()),
        (None, Runtime::Proton, _) => return Err(format!("{model_name} needs an id")),
    };
    cols.insert(0, ("id".into(), id_expr));
    if let (Runtime::Atom, Some(c), None) = (schema.runtime, &m.soft_delete, m.deleted()) {
        cols.push((c.clone(), "NULL".into()));
    }
    let select = cols
        .iter()
        .map(|(c, v)| format!("{v} AS {}", ident(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let names = cols
        .iter()
        .map(|(c, _)| ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let rule = filter(schema, m, Target::Action(Action::Create), ctx, d, "t");
    let text = format!(
        "INSERT INTO {table} ({names}) SELECT {names} FROM (SELECT {select}) t WHERE {rule} RETURNING id",
        table = ident(&m.table)
    );
    finish(&text, &params, ctx, d)
}

/// Wait for the others who write a record of `model` with the same fields that
/// its `@no_overlap` compares: a new one, or record `id`. To run before the
/// write, in its transaction. The constraint alone keeps two from having the
/// same time, but PostgreSQL adds each row before it looks at the others: many
/// at once would each wait for the rest, and all be undone. `None` where there
/// is nothing to wait for; SQLite's writers take turns already. Those of other
/// tenants never overlap, and are not waited for.
pub fn queue_plan(
    schema: &Schema,
    model_name: &str,
    id: Option<&Value>,
    values: &Values,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Option<Plan>, String> {
    let m = model(schema, model_name)?;
    let Some(of) = m.no_overlap.as_ref().filter(|_| d == Dialect::Postgres) else {
        return Ok(None);
    };
    if id.is_some() && !values.keys().any(|f| of.reads(f)) {
        return Ok(None);
    }
    let tenant = schema.tenant_field(m);
    let mut compared: Vec<&str> = tenant.into_iter().collect();
    compared.extend((of.same.iter().map(String::as_str)).filter(|f| Some(*f) != tenant));
    let same = (values.iter()).filter(|(f, _)| compared.contains(&f.as_str()));
    let same: Values = same.map(|(f, v)| (f.clone(), v.clone())).collect();
    let mut params = BTreeMap::new();
    let given = assignments(schema, m, &same, &mut params)?;
    let mut key = vec![sql::text(&m.table)];
    for f in compared {
        let c = &m.fields[f].column;
        let value = match given.iter().find(|(given, _)| given == c) {
            Some((_, value)) => value.clone(),
            None if id.is_some() => format!("t.{}", ident(c)),
            None if Some(f) == tenant => ":tenant".into(),
            None => continue,
        };
        key.push(format!("CAST({value} AS TEXT)"));
    }
    let from = match id {
        Some(id) => {
            params.extend([record(id)]);
            format!(" FROM {} t WHERE t.id = :record", ident(&m.table))
        }
        None => String::new(),
    };
    let text = format!(
        "SELECT pg_advisory_xact_lock(hashtextextended(concat_ws('/', {}), 0)){from}",
        key.join(", ")
    );
    let mut plan = finish(&text, &params, ctx, d)?;
    plan.columns = Vec::new();
    Ok(Some(plan))
}

/// Hold record `id` of `model`, which the caller may read or is, until the
/// transaction ends: of two that hold it at once, the second is undone when the
/// first commits, whatever the two have read and written. No lock does that: who
/// waited for one goes on with what they read before. So PostgreSQL gets an
/// update that changes nothing. The table of a caller counts its updates, and
/// its row in `principals`, which Atom locks callers by, stands for it. SQLite's
/// writers take turns already. Returns the id.
pub fn hold_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let mut read = filter(schema, m, Target::Action(Action::Read), ctx, d, "t");
    // Most people belong to no tenant, and a call inside one does not see them.
    if m.principal.is_some() {
        read = format!("t.id = :caller OR ({read})");
    }
    let table = ident(&m.table);
    let registered = schema.runtime == Runtime::Atom && m.principal.is_some();
    let text = match d {
        Dialect::Sqlite => format!("SELECT t.id FROM {table} t WHERE t.id = :record AND ({read})"),
        Dialect::Postgres if registered => format!(
            "UPDATE \"principals\" AS p SET id = p.id FROM {table} t WHERE p.id = t.id AND t.id = :record AND ({read}) RETURNING p.id"
        ),
        Dialect::Postgres => format!(
            "UPDATE {table} AS t SET id = id WHERE t.id = :record AND ({read}) RETURNING id"
        ),
    };
    finish(&text, &BTreeMap::from([record(id)]), ctx, d)
}

/// Update record `id` of `model` with `values`, where the caller's update
/// rule and the update rule of every field written hold on it, and it is still
/// at the `expected` revision (see [`unmoved`]). An empty `values` changes
/// nothing else. Returns the id.
pub fn update_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    values: &Values,
    expected: Option<i64>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let added = BTreeSet::new();
    update_plan_adding(schema, model_name, id, values, &added, expected, ctx, d)
}

/// [`update_plan`], where the values of the fields `added` are amounts to add
/// to what the record holds when it is written, not to what the caller read.
#[allow(clippy::too_many_arguments)]
pub fn update_plan_adding(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    values: &Values,
    added: &BTreeSet<String>,
    expected: Option<i64>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    refuse_kept(schema, m, values)?;
    refuse_unmatched(m, values)?;
    refuse_beyond(schema, m, values)?;
    refuse_move(schema, m, values, ctx)?;
    let amounts = amounts(schema, m, values, added)?;
    refuse_unknown_zone(schema, m, values)?;
    let values = &stamped(m, values, ctx, false)?;
    let mut params = BTreeMap::from([record(id)]);
    let cols = assignments(schema, m, values, &mut params)?;
    let mut rules = vec![may_change(schema, m, &Changing::Fields(values), ctx, d)];
    let mut set: Vec<String> = (cols.iter())
        .map(|(c, v)| match amounts.contains_key(c) {
            true => format!("{0} = t.{0} + {v}", ident(c)),
            false => format!("{} = {v}", ident(c)),
        })
        .collect();
    // The sum is one the field holds.
    rules.extend(amounts.iter().map(|(c, (n, most))| match n {
        0.. => format!("t.{} <= {}", ident(c), most - n),
        _ => format!("t.{} >= {}", ident(c), -most - n),
    }));
    if let Some((same, count)) = unmoved(m, expected, &mut params)? {
        rules.push(same);
        set.push(count);
    }
    rules.extend(once(m, values).map(|f| format!("t.{} IS NULL", ident(&f.column))));
    if set.is_empty() {
        set.push("id = id".into());
    }
    let text = format!(
        "UPDATE {} AS t SET {} WHERE t.id = :record AND ({}) RETURNING id",
        ident(&m.table),
        set.join(", "),
        rules.join(") AND (")
    );
    finish(&text, &params, ctx, d)
}

/// The fields of `values` that can be filled once.
fn once<'a>(m: &'a Model, values: &'a Values) -> impl Iterator<Item = &'a Field> {
    (values.keys())
        .filter_map(|f| m.fields.get(f))
        .filter(|f| f.once)
}

/// What a write changes of a record, which says whose rules it needs.
pub enum Changing<'a> {
    /// These fields, each with its own rule beside the record's.
    Fields(&'a Values),
    /// The members of this set.
    Set(&'a str),
    /// All of it: it is deleted.
    Gone,
}

/// The rules on record `t` for a write that is `what`, as one condition.
fn may_change(
    schema: &Schema,
    m: &Model,
    what: &Changing,
    ctx: &AccessContext,
    d: Dialect,
) -> String {
    let rule = |target| filter(schema, m, target, ctx, d, "t");
    let field = |f: &str| rule(Target::Field(f.into(), FieldAction::Update));
    match what {
        Changing::Fields(values) => {
            let record = rule(Target::Action(Action::Update));
            let mut rules = vec![unless_managed(schema, m, record, "t")];
            rules.extend(values.keys().map(|f| field(f)));
            format!("({})", rules.join(") AND ("))
        }
        Changing::Set(f) => unless_managed(schema, m, field(f), "t"),
        Changing::Gone => rule(Target::Action(Action::Delete)),
    }
}

/// Why a write of record `id` changed nothing, for a caller who may change it:
/// a row when others came first. `held` is a field they fill that is filled
/// already and takes a value `@once`; without one the record moved on from the
/// `expected` revision, and `revision` is where it is at, or NULL when they may
/// not read that. To run after the write, in its transaction. `None` when
/// nothing of the kind can be.
pub fn lost_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    what: &Changing,
    expected: Option<i64>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Option<Plan>, String> {
    let m = model(schema, model_name)?;
    let mut params = BTreeMap::from([record(id)]);
    let same = unmoved(m, expected, &mut params)?.map(|(same, _)| same);
    let filled: Vec<&Field> = match what {
        Changing::Fields(values) => once(m, values).collect(),
        _ => Vec::new(),
    };
    let out = |name: &str, field: &str, ty| crate::contract::PlanColumn {
        name: name.into(),
        model: m.name.clone(),
        field: field.into(),
        ty,
        masked: false,
    };
    let (mut cols, mut lost, mut columns) = (Vec::new(), Vec::new(), Vec::new());
    if let (Some(f), Some(same)) = (m.revision(), &same) {
        let read = Target::Field(f.name.clone(), FieldAction::Read);
        cols.push(format!(
            "CASE WHEN {} THEN t.{} END AS revision",
            filter(schema, m, read, ctx, d, "t"),
            ident(&f.column)
        ));
        lost.push(format!("NOT ({same})"));
        columns.push(out(
            "revision",
            &f.name,
            column(schema, m, &f.name, "revision")?,
        ));
    }
    if !filled.is_empty() {
        // Who read an older record is told that first: it shows them the value.
        let same = same.map_or(String::new(), |same| format!("{same} AND "));
        let mut held = String::from("CASE");
        for f in filled {
            let is = format!("t.{} IS NOT NULL", ident(&f.column));
            held.push_str(&format!(" WHEN {same}{is} THEN {}", sql::text(&f.name)));
            lost.push(is);
        }
        cols.push(format!("{held} END AS held"));
        let ty = ColumnType::Scalar {
            scalar: crate::schema::Scalar::Text,
        };
        columns.push(out("held", "", ty));
    }
    if cols.is_empty() {
        return Ok(None);
    }
    let text = format!(
        "SELECT {} FROM {} t WHERE t.id = :record AND ({}) AND ({})",
        cols.join(", "),
        ident(&m.table),
        lost.join(" OR "),
        may_change(schema, m, what, ctx, d)
    );
    let mut plan = finish(&text, &params, ctx, d)?;
    plan.columns = columns;
    Ok(Some(plan))
}

/// Count a change to set `field` of record `id`, where the caller may make it
/// and the record is still at the `expected` revision: a row when it did. To
/// run before [`member_plan`], in its transaction. `None` when the model keeps
/// no revision.
pub fn count_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    field: &str,
    expected: Option<i64>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Option<Plan>, String> {
    let m = model(schema, model_name)?;
    let mut params = BTreeMap::from([record(id)]);
    let Some((same, count)) = unmoved(m, expected, &mut params)? else {
        return Ok(None);
    };
    let text = format!(
        "UPDATE {} AS t SET {count} WHERE t.id = :record AND {same} AND ({}) RETURNING id",
        ident(&m.table),
        may_change(schema, m, &Changing::Set(field), ctx, d)
    );
    finish(&text, &params, ctx, d).map(Some)
}

fn record(id: &Value) -> (String, Param) {
    let id = Param {
        value: Some(id.clone()),
        ty: ColumnType::Id,
    };
    ("record".into(), id)
}

/// Whether an update of `values` left record `id` of `model` as the rules
/// allow: a row when it did. To run after [`update_plan`], in its transaction,
/// which is undone otherwise. The update rule holds on the record as it now
/// is, and so does the update rule of each field written that moved it into
/// another record (see [`moves`]): else whoever may move a record could put it
/// where they may not create one.
pub fn update_result_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    values: &Values,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let params = BTreeMap::from([record(id)]);
    let entered = values
        .iter()
        .filter(|(f, v)| v.is_some() && m.fields.get(*f).is_some_and(|f| moves(schema, f)))
        .map(|(f, _)| Target::Field(f.clone(), FieldAction::Update));
    let rules = std::iter::once(Target::Action(Action::Update))
        .chain(entered)
        .map(|target| filter(schema, m, target, ctx, d, "t"))
        .collect::<Vec<_>>();
    let text = format!(
        "SELECT t.id FROM {} t WHERE t.id = :record AND ({})",
        ident(&m.table),
        rules.join(") AND (")
    );
    finish(&text, &params, ctx, d)
}

/// Delete record `id` of `model` where the caller's delete rule holds: a
/// soft delete marks the row. It is still at the `expected` revision, as for
/// [`update_plan`]. Returns the id. Atom's callers and tenants are
/// refused: a mark alone would leave their credentials to come back with them.
pub fn delete_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    expected: Option<i64>,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    if atoms_own(schema, m) {
        return Err(format!(
            "{model_name} is Atom's own: delete it through Atom's own API"
        ));
    }
    let mut params = BTreeMap::from([record(id)]);
    let mut rule = may_change(schema, m, &Changing::Gone, ctx, d);
    let mut count = String::new();
    if let Some((same, one_more)) = unmoved(m, expected, &mut params)? {
        rule = format!("({rule}) AND {same}");
        count = format!(", {one_more}");
    }
    let table = ident(&m.table);
    let text = match &m.soft_delete {
        Some(c) => {
            let now = match (m.deleted(), d) {
                (Some(_), _) => ":now",
                (None, Dialect::Postgres) => "now()",
                (None, Dialect::Sqlite) => "CURRENT_TIMESTAMP",
            };
            format!(
                "UPDATE {table} AS t SET {} = {now}{count} WHERE t.id = :record AND ({rule}) RETURNING id",
                ident(c)
            )
        }
        None => format!("DELETE FROM {table} AS t WHERE t.id = :record AND ({rule}) RETURNING id"),
    };
    finish(&text, &params, ctx, d)
}

/// Whether a change to set `field` left record `id` of `model` as the rules
/// allow, which let the change in and hold on what it leaves too: a row when
/// they do. To run after [`member_plan`], in its transaction, which is undone
/// otherwise.
pub fn member_result_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    field: &str,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let text = format!(
        "SELECT t.id FROM {} t WHERE t.id = :record AND ({})",
        ident(&m.table),
        may_change(schema, m, &Changing::Set(field), ctx, d)
    );
    finish(&text, &BTreeMap::from([record(id)]), ctx, d)
}

/// Add `member` to set field `field` of record `id` (or remove it), where
/// the caller may update the record and that field. Returns the record's id.
#[allow(clippy::too_many_arguments)]
pub fn member_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    field: &str,
    member: &Value,
    add: bool,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let f = m
        .fields
        .get(field)
        .ok_or_else(|| format!("`{model_name}` has no field `{field}`"))?;
    let FieldType::Many {
        through,
        self_column,
        target_column,
        ..
    } = &f.ty
    else {
        return Err(format!("{model_name}.{field} is not a set"));
    };
    let jm = &schema.models[through];
    let mut params = BTreeMap::from([record(id)]);
    params.insert(
        "member".into(),
        Param {
            value: Some(member.clone()),
            ty: ColumnType::Id,
        },
    );
    let rule = may_change(schema, m, &Changing::Set(field), ctx, d);
    let (join, own, other) = (ident(&jm.table), ident(self_column), ident(target_column));
    let text = if add {
        // The join row is in the record's tenant, when the join model is.
        let (tc, tv) = match (&jm.scope, schema.tenant_field(m)) {
            (Scope::Tenant { field: jt }, Some(rt)) => (
                format!(", {}", ident(&jm.fields[jt].column)),
                format!(", t.{}", ident(&m.fields[rt].column)),
            ),
            _ => (String::new(), String::new()),
        };
        let id = match (schema.runtime, d) {
            (Runtime::Atom, Dialect::Postgres) => "gen_random_uuid()".to_string(),
            (Runtime::Atom, Dialect::Sqlite) => format!("({})", sql::sqlite_uuid()),
            (Runtime::Proton, _) => format!("(SELECT COALESCE(MAX(id), 0) + 1 FROM {join})"),
        };
        format!(
            "INSERT INTO {join} (id, {own}, {other}{tc}) SELECT {id}, t.id, :member{tv} FROM {} t \
             WHERE t.id = :record AND ({rule}) \
             AND NOT EXISTS (SELECT 1 FROM {join} j WHERE j.{own} = :record AND j.{other} = :member) RETURNING {own}",
            ident(&m.table)
        )
    } else {
        format!(
            "DELETE FROM {join} WHERE {own} = :record AND {other} = :member \
             AND EXISTS (SELECT 1 FROM {} t WHERE t.id = :record AND ({rule})) RETURNING {own}",
            ident(&m.table)
        )
    };
    finish(&text, &params, ctx, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Caller;

    fn atom() -> Schema {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            source(
                "schema/app.cedarschema",
                r#"
                @tenant
                entity Tenant { name: String, admin: Role };
                entity Device { serial?: String };
                entity Rule in [Tenant] { tenant: Tenant, status: String, uses: Long, last?: Long };
                entity Folder in [Tenant] { tenant: Tenant, owner: Human };
                entity Page in [Folder] { tenant: Tenant, owner: Human, folder?: Folder };
                "#,
            ),
            source(
                "schema/app.cedar",
                r#"permit (principal, action == Action::"update", resource is Rule)
                   when { principal in resource.tenant.admin };
                   permit (principal, action in [Action::"create", Action::"update"], resource is Page)
                   when { resource.owner == principal };
                   permit (principal, action == Action::"update.folder", resource is Page)
                   when { resource has folder && resource.folder.owner == principal };
                   permit (principal, action == Action::"update.owner", resource is Page)
                   when { resource.owner == principal };"#,
            ),
        ];
        let c = crate::schema::compile_for(&sources, Runtime::Atom);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    fn admin() -> AccessContext {
        AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text("ada".into()),
            },
            tenant: Some(Value::Text("acme".into())),
            member: true,
            roles: ["admin".to_string()].into(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 0,
            clock: Default::default(),
            platform_roles: Default::default(),
            context: Default::default(),
        }
    }

    fn update(model: &str, field: &str, value: Option<&str>) -> Result<Plan, String> {
        let values = Values::from([(field.into(), value.map(|v| Value::Text(v.into())))]);
        let id = Value::Text("r".into());
        update_plan(
            &atom(),
            model,
            &id,
            &values,
            None,
            &admin(),
            Dialect::Sqlite,
        )
    }

    #[test]
    fn an_amount_is_added_to_a_number_that_is_there() {
        let add = |field: &str, n: i64| {
            let values = Values::from([(field.to_string(), Some(Value::Int(n)))]);
            let (id, added) = (Value::Text("r".into()), BTreeSet::from([field.to_string()]));
            let (s, ctx) = (atom(), admin());
            update_plan_adding(
                &s,
                "Rule",
                &id,
                &values,
                &added,
                None,
                &ctx,
                Dialect::Postgres,
            )
        };
        let sql = add("uses", -2).unwrap().sql;
        assert!(sql.contains(r#"SET "uses" = t."uses" + $1"#), "{sql}");
        assert!(sql.contains(r#"t."uses" >= -9007199254740989"#), "{sql}");
        for field in ["last", "status", "none"] {
            let e = add(field, 1).unwrap_err();
            assert!(e.contains(field), "{e}");
        }
    }

    #[test]
    fn what_atom_keeps_of_its_callers_and_tenants_is_not_written() {
        for (model, field, value) in [
            ("Device", "status", Some("inactive")),
            ("Device", "managed_by", None),
            ("Device", "revision", Some("1")),
            ("Tenant", "status", Some("frozen")),
            ("Tenant", "managed_by", None),
        ] {
            let e = update(model, field, value).unwrap_err();
            assert!(e.contains("kept by Atom"), "{model}.{field}: {e}");
        }
        let claimed = Values::from([
            ("name".to_string(), Some(Value::Text("d".into()))),
            ("managed_by".to_string(), Some(Value::Text("config".into()))),
        ]);
        let e = create_plan(&atom(), "Device", &claimed, &admin(), Dialect::Sqlite).unwrap_err();
        assert!(e.contains("kept by Atom"), "{e}");
        // Nor is one made here: a caller is registered first, and has its name
        // kept free, and a tenant has its first member.
        for model in ["Device", "Tenant"] {
            let name = Values::from([("name".to_string(), Some(Value::Text("d".into())))]);
            let e = create_plan(&atom(), model, &name, &admin(), Dialect::Sqlite).unwrap_err();
            assert!(e.contains("through Atom's own API"), "{e}");
        }
        // The same name on a model of the app's own is the app's.
        update("Rule", "status", Some("enabled")).unwrap();
        update("Device", "serial", Some("s")).unwrap();
    }

    #[test]
    fn an_update_keeps_the_record_in_its_tenant() {
        for model in ["Device", "Rule"] {
            update(model, "tenant", Some("acme")).unwrap();
            let e = update(model, "tenant", Some("other")).unwrap_err();
            assert!(e.contains("another tenant"), "{e}");
        }
        assert!(update("Device", "tenant", None).is_err(), "nor out of any");
    }

    #[test]
    fn what_the_bootstrap_configuration_manages_is_not_written() {
        let guard = "\"managed_by\"";
        assert!(update("Device", "serial", None)
            .unwrap()
            .sql
            .contains(guard));
        assert!(!update("Rule", "status", Some("x"))
            .unwrap()
            .sql
            .contains(guard));
    }

    /// What an update of `field` is checked for on the record it leaves.
    fn left(field: &str, value: Option<&str>) -> String {
        let values = Values::from([(field.into(), value.map(|v| Value::Text(v.into())))]);
        let id = Value::Text("r".into());
        update_result_plan(&atom(), "Page", &id, &values, &admin(), Dialect::Sqlite)
            .unwrap()
            .sql
    }

    #[test]
    fn a_move_is_checked_where_it_ends_too() {
        let (into, out) = (left("folder", Some("f")), left("folder", None));
        assert!(into.contains("\"folder\""), "the folder's rule: {into}");
        assert!(!out.contains("\"folder\""), "in no folder: {out}");
        // The owner's rule holds of who hands the page over, not of who gets
        // it: the record's own rule is all that is checked again.
        assert_eq!(left("owner", Some("ben")), out);
    }

    #[test]
    fn a_new_record_has_every_column_its_rule_may_read() {
        let values = Values::from([("owner".to_string(), Some(Value::Text("ada".into())))]);
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let plan = create_plan(&atom(), "Page", &values, &admin(), d).unwrap();
            assert!(plan.sql.contains("\"folder_id\""), "{}", plan.sql);
        }
    }

    #[test]
    fn atom_makes_the_ids_of_new_records() {
        let values = Values::from([
            ("id".to_string(), Some(Value::Text("gone".into()))),
            ("owner".to_string(), Some(Value::Text("ada".into()))),
        ]);
        let e = create_plan(&atom(), "Page", &values, &admin(), Dialect::Postgres).unwrap_err();
        assert!(e.contains("made by Atom"), "{e}");
    }

    #[test]
    fn atoms_callers_and_tenants_are_not_deleted() {
        let id = Value::Text("r".into());
        let delete = |model| delete_plan(&atom(), model, &id, None, &admin(), Dialect::Postgres);
        for model in ["Device", "Human", "Tenant"] {
            let e = delete(model).unwrap_err();
            assert!(e.contains("Atom's own API"), "{model}: {e}");
        }
        delete("Rule").unwrap();
    }
}

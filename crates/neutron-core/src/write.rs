//! Writes as plans: create, update, delete, and adding or removing a member
//! of a set field. Each plan writes only where the caller's rules allow it,
//! in one statement, and returns the id of what it wrote: no row back means
//! the write was refused (or there was nothing to write). Checking and
//! writing at once leaves no window between the two.
//!
//! The rules are the ones lists and checks use: `create` holds on the new
//! record, `update` and every touched field's update rule on the record as it
//! is, `delete` on the record, and a set field's update rule for a member
//! added or removed.

use crate::contract::{bind, column_type, missing, AccessContext, Bind, ColumnType, Plan, Source};
use crate::list::{self, Value};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Lit, Model, Runtime, Schema, Scope};
use crate::sql::{self, ident, kind_column, Dialect};
use std::collections::BTreeMap;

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
    if !ctx.member && m.scope != Scope::Global {
        return "1 = 0".into();
    }
    let roles = schema.role_closure(&ctx.roles.iter().cloned().collect::<Vec<_>>());
    let rule = sql::filter_on(schema, &m.name, &target, Some(&roles), d, t);
    match ctx.reach_sql(&m.name, &target, t) {
        Some(c) => format!("({c}) AND ({rule})"),
        None => rule,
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
/// holds on it. Fields left out take their default; the tenant reference
/// defaults to the request tenant. Returns the new id.
pub fn create_plan(
    schema: &Schema,
    model_name: &str,
    values: &Values,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let mut values = values.clone();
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
            None if f.optional || f.implicit => {}
            None => return Err(format!("{model_name}.{} is required", f.name)),
        }
    }
    let id = values.remove("id").flatten();
    let mut params = BTreeMap::new();
    let mut cols = assignments(schema, m, &values, &mut params)?;
    // The id: given (Neutron's own runtime), or made here (Atom's UUIDs).
    let id_expr = match (id, schema.runtime, d) {
        (Some(v), _, _) => {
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
        (None, Runtime::Neutron, _) => return Err(format!("{model_name} needs an id")),
    };
    cols.insert(0, ("id".into(), id_expr));
    if let (Runtime::Atom, Some(c)) = (schema.runtime, &m.soft_delete) {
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

/// Update record `id` of `model` with `values`, where the caller's update
/// rule and the update rule of every field written hold on it. An empty
/// `values` only checks. Returns the id.
pub fn update_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    values: &Values,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let mut params = BTreeMap::new();
    params.insert(
        "record".into(),
        Param {
            value: Some(id.clone()),
            ty: ColumnType::Id,
        },
    );
    let cols = assignments(schema, m, values, &mut params)?;
    let mut rules = vec![filter(
        schema,
        m,
        Target::Action(Action::Update),
        ctx,
        d,
        "t",
    )];
    for f in values.keys() {
        rules.push(filter(
            schema,
            m,
            Target::Field(f.clone(), FieldAction::Update),
            ctx,
            d,
            "t",
        ));
    }
    let set = if cols.is_empty() {
        "id = id".to_string()
    } else {
        cols.iter()
            .map(|(c, v)| format!("{} = {v}", ident(c)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let text = format!(
        "UPDATE {} AS t SET {set} WHERE t.id = :record AND ({}) RETURNING id",
        ident(&m.table),
        rules.join(") AND (")
    );
    finish(&text, &params, ctx, d)
}

/// Delete record `id` of `model` where the caller's delete rule holds: a
/// soft delete marks the row, as Atom's models do. Returns the id.
pub fn delete_plan(
    schema: &Schema,
    model_name: &str,
    id: &Value,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = model(schema, model_name)?;
    let mut params = BTreeMap::new();
    params.insert(
        "record".into(),
        Param {
            value: Some(id.clone()),
            ty: ColumnType::Id,
        },
    );
    let rule = filter(schema, m, Target::Action(Action::Delete), ctx, d, "t");
    let table = ident(&m.table);
    let text = match &m.soft_delete {
        Some(c) => {
            let now = match d {
                Dialect::Postgres => "now()",
                Dialect::Sqlite => "CURRENT_TIMESTAMP",
            };
            format!(
                "UPDATE {table} AS t SET {} = {now} WHERE t.id = :record AND ({rule}) RETURNING id",
                ident(c)
            )
        }
        None => format!("DELETE FROM {table} AS t WHERE t.id = :record AND ({rule}) RETURNING id"),
    };
    finish(&text, &params, ctx, d)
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
    let mut params = BTreeMap::new();
    params.insert(
        "record".into(),
        Param {
            value: Some(id.clone()),
            ty: ColumnType::Id,
        },
    );
    params.insert(
        "member".into(),
        Param {
            value: Some(member.clone()),
            ty: ColumnType::Id,
        },
    );
    let rule = filter(
        schema,
        m,
        Target::Field(field.to_string(), FieldAction::Update),
        ctx,
        d,
        "t",
    );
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
            (Runtime::Neutron, _) => format!("(SELECT COALESCE(MAX(id), 0) + 1 FROM {join})"),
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

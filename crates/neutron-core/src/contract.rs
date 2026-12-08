//! The contract between Neutron and the runtime that serves an app (Atom).
//!
//! The runtime authenticates the caller and resolves their tenant membership
//! and roles into an [`AccessContext`]. Neutron turns a request into a
//! [`Plan`]: SQL for one dialect, the values to bind in order, and the typed
//! columns it returns. The runtime binds and runs the plan and never edits it.
//!
//! A plan is made for one caller: roles and membership are folded into its
//! SQL and every value it needs is already bound, so it cannot be run for
//! anyone else, and running it needs no other check.

use crate::list::{self, ListQuery, Value};
use crate::policy::Action;
use crate::schema::{FieldType, Scalar, Schema};
use crate::sql::Dialect;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Who is asking, as the runtime established it. Never taken from the client.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccessContext {
    pub caller: Caller,
    /// The tenant the request is made in, if any.
    #[serde(default)]
    pub tenant: Option<Value>,
    /// Whether the caller is an active member of `tenant`.
    #[serde(default)]
    pub member: bool,
    /// The roles the caller holds in `tenant`, as the tenant model declares
    /// them; Neutron applies their inheritance.
    #[serde(default)]
    pub roles: BTreeSet<String>,
    /// The scopes of a scoped access token; `None` when no token limits the
    /// caller.
    #[serde(default)]
    pub scopes: Option<BTreeSet<Scope>>,
    /// Seconds since the Unix epoch.
    pub now: i64,
}

/// A principal: its kind (`user`, `device`) and id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caller {
    pub kind: String,
    pub id: Value,
}

/// What a scoped access token allows: one action on one model.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Scope {
    pub model: String,
    pub action: Action,
}

/// SQL ready to run: bind `binds` in order to the placeholders `?1`, `?2`, …
/// (SQLite) or `$1`, `$2`, … (Postgres).
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub dialect: Dialect,
    pub sql: String,
    pub binds: Vec<Bind>,
    pub columns: Vec<PlanColumn>,
}

/// One value to bind, and where it came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bind {
    pub source: Source,
    /// `None` binds NULL.
    pub value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    Caller,
    CallerKind,
    Tenant,
    Now,
    /// A value of the request itself: a filter, or where the page starts.
    Query {
        name: String,
    },
}

/// A column the plan returns, in order.
#[derive(Clone, Debug, Serialize)]
pub struct PlanColumn {
    pub name: String,
    pub model: String,
    pub field: String,
    pub ty: ColumnType,
    /// NULL where the caller may not read the field.
    pub masked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnType {
    /// A record's id, or a reference to one.
    Id,
    /// The kind (`user`, `device`) of a referenced principal.
    PrincipalKind,
    /// One of an enum's values, as text.
    Enum,
    /// A set of role names, as a JSON array.
    Roles,
    Scalar {
        scalar: Scalar,
    },
}

/// The records of `q.model` the caller may read, as a plan.
pub fn list_plan(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    if ctx.scopes.is_some() {
        return Err("plans do not apply token scopes yet".into());
    }
    let l = list::list_as(schema, q, Some(&ctx.roles), Some(ctx.member), d)?;
    let (sql, binds) = bind(&l.sql, d, |name| {
        Some(match name {
            "caller" => (Source::Caller, Some(ctx.caller.id.clone())),
            "caller_kind" => (
                Source::CallerKind,
                Some(Value::Text(ctx.caller.kind.clone())),
            ),
            "tenant" => (Source::Tenant, ctx.tenant.clone()),
            "now" => (Source::Now, Some(Value::Int(ctx.now))),
            _ => {
                let (_, v) = l.params.iter().find(|(n, _)| n == name)?;
                (Source::Query { name: name.into() }, Some(v.clone()))
            }
        })
    })?;
    let columns = l
        .columns
        .into_iter()
        .map(|c| {
            let ty = column_type(schema, &c)?;
            Ok(PlanColumn {
                name: c.name,
                model: c.model,
                field: c.field,
                ty,
                masked: c.masked,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns,
    })
}

/// `sql` with each `:name` replaced by a numbered placeholder, and what to
/// bind to each. A name used twice shares one placeholder.
fn bind(
    sql: &str,
    d: Dialect,
    resolve: impl Fn(&str) -> Option<(Source, Option<Value>)>,
) -> Result<(String, Vec<Bind>), String> {
    let names = RefCell::new(Vec::<String>::new());
    let binds = RefCell::new(Vec::new());
    let missing = RefCell::new(None);
    let out = list::substitute(sql, |name| {
        let mut names = names.borrow_mut();
        let i = match names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                let Some((source, value)) = resolve(name) else {
                    missing.borrow_mut().get_or_insert_with(|| name.to_string());
                    return None;
                };
                binds.borrow_mut().push(Bind { source, value });
                names.push(name.to_string());
                names.len() - 1
            }
        };
        Some(match d {
            Dialect::Sqlite => format!("?{}", i + 1),
            Dialect::Postgres => format!("${}", i + 1),
        })
    });
    if let Some(name) = missing.into_inner() {
        return Err(format!("the plan needs `:{name}`, and nothing supplies it"));
    }
    Ok((out, binds.into_inner()))
}

fn column_type(schema: &Schema, c: &list::Column) -> Result<ColumnType, String> {
    if c.field == "id" {
        return Ok(ColumnType::Id);
    }
    let ty = schema
        .models
        .get(&c.model)
        .and_then(|m| m.fields.get(&c.field))
        .map(|f| &f.ty);
    Ok(match ty {
        Some(FieldType::Scalar { scalar }) => ColumnType::Scalar { scalar: *scalar },
        Some(FieldType::Enum { .. }) => ColumnType::Enum,
        Some(FieldType::PrincipalRef) if c.name.ends_with("_kind") => ColumnType::PrincipalKind,
        Some(FieldType::Ref { .. } | FieldType::PrincipalRef) => ColumnType::Id,
        Some(FieldType::Roles) => ColumnType::Roles,
        Some(FieldType::Many { .. }) | None => {
            return Err(format!("no column type for {}.{}", c.model, c.field))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Schema {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/projects");
        crate::project::load(&dir).unwrap().schema.unwrap()
    }

    fn ctx(member: bool) -> AccessContext {
        AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(12),
            },
            tenant: Some(Value::Int(1)),
            member,
            roles: ["editor".to_string()].into(),
            scopes: None,
            now: 1_700_000_000,
        }
    }

    fn q(json: &str) -> ListQuery {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn binds_every_parameter_to_a_numbered_placeholder() {
        let s = schema();
        let q = q(
            r#"{"model":"Project","filters":[{"field":"status","op":"eq","value":"active"}],"sort":{"field":"name"},"after":{"sort":"Launch","id":100}}"#,
        );
        let p = list_plan(&s, &q, &ctx(true), Dialect::Sqlite).unwrap();
        assert!(
            !p.sql.contains(":after_sort") && !p.sql.contains(":tenant") && !p.sql.contains(":f0"),
            "{}",
            p.sql
        );
        assert!(p.sql.contains("?1"), "{}", p.sql);
        // `:after_sort` appears twice in the SQL but is bound once.
        let after: Vec<_> = p
            .binds
            .iter()
            .filter(|b| {
                b.source
                    == Source::Query {
                        name: "after_sort".into(),
                    }
            })
            .collect();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].value, Some(Value::Text("Launch".into())));
        assert!(p
            .binds
            .iter()
            .any(|b| b.source == Source::Tenant && b.value == Some(Value::Int(1))));
        let pg = list_plan(&s, &q, &ctx(true), Dialect::Postgres).unwrap();
        assert!(
            pg.sql.contains("$1") && !pg.sql.contains("?1"),
            "{}",
            pg.sql
        );
    }

    #[test]
    fn a_non_member_gets_no_record_inside_the_tenant() {
        let s = schema();
        let q = q(r#"{"model":"Task","joins":["project"]}"#);
        let out = list_plan(&s, &q, &ctx(false), Dialect::Sqlite).unwrap();
        assert!(out.sql.contains("WHERE (1 = 0)"), "{}", out.sql);
        assert!(
            out.sql.contains("AND (1 = 0 AND ("),
            "the join is closed too: {}",
            out.sql
        );
        let member = list_plan(&s, &q, &ctx(true), Dialect::Sqlite).unwrap();
        assert!(!member.sql.contains("1 = 0"), "{}", member.sql);
    }

    #[test]
    fn columns_carry_their_types() {
        let s = schema();
        let p = list_plan(
            &s,
            &q(r#"{"model":"Project"}"#),
            &ctx(true),
            Dialect::Postgres,
        )
        .unwrap();
        let ty = |n: &str| p.columns.iter().find(|c| c.name == n).unwrap().ty;
        assert_eq!(ty("id"), ColumnType::Id);
        assert_eq!(ty("owner"), ColumnType::Id);
        assert_eq!(ty("status"), ColumnType::Enum);
        assert_eq!(
            ty("budget"),
            ColumnType::Scalar {
                scalar: Scalar::Money
            }
        );
        assert!(
            p.columns.iter().any(|c| c.masked),
            "budget has a read rule of its own"
        );
    }

    #[test]
    fn refuses_what_it_cannot_honour() {
        let s = schema();
        let mut scoped = ctx(true);
        scoped.scopes = Some(
            [Scope {
                model: "Project".into(),
                action: Action::Read,
            }]
            .into(),
        );
        assert!(list_plan(&s, &q(r#"{"model":"Project"}"#), &scoped, Dialect::Sqlite).is_err());
        assert!(bind("SELECT :nobody", Dialect::Sqlite, |_| None).is_err());
    }
}

//! SQLite sandbox: load the generated tables and the test fixtures into an
//! in-memory database and run the generated filters, so SQL decisions can be
//! compared with the evaluator.

use anyhow::{Context, Result};
use neutron_core::cases::{self, Suite};
use neutron_core::eval::Val;
use neutron_core::policy::{Action, FieldAction, Target};
use neutron_core::schema::{FieldType, Scalar, Schema, Scope};
use neutron_core::sql::{self, ident, kind_column, Dialect};
use rusqlite::types::Value as Sq;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeSet;

pub struct Sandbox {
    pub conn: Connection,
}

#[derive(Serialize)]
pub struct SqlCase {
    pub index: usize,
    pub sql_allowed: bool,
    pub eval_allowed: bool,
    pub expect: bool,
    pub sql: String,
}

impl Sandbox {
    pub fn new(schema: &Schema) -> Result<Sandbox> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(&sql::ddl(schema, Dialect::Sqlite))
            .context("creating tables")?;
        Ok(Sandbox { conn })
    }

    pub fn load(&self, schema: &Schema, suite: &Suite) -> Result<()> {
        let mut joins: Vec<(String, Vec<String>, Vec<Sq>)> = Vec::new();
        for m in sql::table_order(schema) {
            let model = &m.name;
            let Some(recs) = suite.world.records.get(model) else {
                continue;
            };
            for (id, rec) in recs {
                let mut cols = vec!["id".to_string()];
                let mut vals: Vec<Sq> = vec![Sq::Integer(*id)];
                for f in m.fields.values() {
                    let v = rec.get(&f.name);
                    match (&f.ty, v) {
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
                                let mut jc = vec![ident(self_column), ident(target_column)];
                                let mut jv = vec![Sq::Integer(*id), Sq::Integer(e.id)];
                                if let Scope::Tenant { field } = &tm.scope {
                                    if let Some(Scope::Tenant { field: own }) = Some(&m.scope) {
                                        if let Some(Val::Int(t)) = rec.get(own) {
                                            jc.push(ident(&tm.fields[field].column));
                                            jv.push(Sq::Integer(*t));
                                        }
                                    }
                                }
                                joins.push((tm.table.clone(), jc, jv));
                            }
                        }
                        (FieldType::Many { .. }, _) => {}
                        (FieldType::PrincipalRef, Some(Val::Ent(e))) => {
                            let kind = schema
                                .models
                                .get(&e.model)
                                .and_then(|m| m.principal)
                                .map_or("user", |k| k.as_str());
                            cols.push(ident(&kind_column(&f.column)));
                            vals.push(Sq::Text(kind.into()));
                            cols.push(ident(&f.column));
                            vals.push(Sq::Integer(e.id));
                        }
                        (FieldType::Roles, Some(Val::Roles(rs))) => {
                            cols.push(ident(&f.column));
                            vals.push(Sq::Text(serde_json::to_string(rs)?));
                        }
                        (_, Some(v)) => {
                            cols.push(ident(&f.column));
                            vals.push(match v {
                                Val::Null => Sq::Null,
                                Val::Bool(b) => Sq::Integer(i64::from(*b)),
                                Val::Int(i) => Sq::Integer(*i),
                                Val::Str(s) => Sq::Text(s.clone()),
                                Val::Ent(e) => Sq::Integer(e.id),
                                _ => Sq::Null,
                            });
                        }
                        (_, None) if !f.optional && f.default.is_none() => {
                            // Fill required columns the fixture leaves out.
                            cols.push(ident(&f.column));
                            vals.push(placeholder(&f.ty, *id));
                            if matches!(f.ty, FieldType::PrincipalRef) {
                                cols.push(ident(&kind_column(&f.column)));
                                vals.push(Sq::Text("user".into()));
                            }
                        }
                        _ => {}
                    }
                }
                let ph: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
                self.conn
                    .execute(
                        &format!(
                            "INSERT INTO {} ({}) VALUES ({})",
                            ident(&m.table),
                            cols.join(", "),
                            ph.join(", ")
                        ),
                        rusqlite::params_from_iter(vals),
                    )
                    .with_context(|| format!("inserting {model}#{id}"))?;
            }
        }
        for (i, (table, mut cols, mut vals)) in joins.into_iter().enumerate() {
            cols.insert(0, "id".into());
            vals.insert(0, Sq::Integer(i as i64 + 1));
            let ph: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
            self.conn
                .execute(
                    &format!(
                        "INSERT INTO {} ({}) VALUES ({})",
                        ident(&table),
                        cols.join(", "),
                        ph.join(", ")
                    ),
                    rusqlite::params_from_iter(vals),
                )
                .with_context(|| format!("inserting into {table}"))?;
        }
        Ok(())
    }

    /// Run every case through the generated SQL.
    pub fn run(&self, schema: &Schema, suite: &Suite) -> Result<Vec<SqlCase>> {
        let evals = cases::run(schema, suite);
        let mut out = Vec::new();
        for (i, (c, ev)) in suite.cases.iter().zip(&evals).enumerate() {
            let req = cases::request(schema, &suite.world, &c.caller, c.tenant, suite.now);
            let target = match (&c.field, c.action) {
                (Some(f), Action::Read) => Target::Field(f.clone(), FieldAction::Read),
                (Some(f), _) => Target::Field(f.clone(), FieldAction::Update),
                (None, a) => Target::Action(a),
            };
            let m = &schema.models[&c.model];
            let roles: BTreeSet<String> = req
                .as_ref()
                .map(|r| schema.role_closure(&r.roles.iter().cloned().collect::<Vec<_>>()))
                .unwrap_or_default();
            let filter = sql::filter(schema, &c.model, &target, Some(&roles), Dialect::Sqlite);
            let q = format!(
                "SELECT EXISTS (SELECT 1 FROM {} t WHERE t.id = :id AND {filter})",
                ident(&m.table)
            );
            let member = req.as_ref().is_some_and(|r| r.member);
            let needs_member = m.scope != Scope::Global;
            let allowed = if needs_member && !member {
                false
            } else {
                let (kind, id) = match &req {
                    Some(r) => (
                        schema
                            .models
                            .get(&r.caller.model)
                            .and_then(|m| m.principal)
                            .map_or("user", |k| k.as_str()),
                        r.caller.id,
                    ),
                    None => ("user", -1),
                };
                let mut stmt = self
                    .conn
                    .prepare(&q)
                    .with_context(|| format!("preparing\n{q}"))?;
                let names: Vec<String> = (1..=stmt.parameter_count())
                    .filter_map(|i| stmt.parameter_name(i).map(str::to_string))
                    .collect();
                let mut params: Vec<(String, Sq)> = Vec::new();
                for n in names {
                    let v = match n.as_str() {
                        ":id" => Sq::Integer(c.id),
                        ":caller" => Sq::Integer(id),
                        ":caller_kind" => Sq::Text(kind.into()),
                        ":tenant" => c.tenant.map_or(Sq::Null, Sq::Integer),
                        ":now" => Sq::Integer(suite.now),
                        _ => Sq::Null,
                    };
                    params.push((n, v));
                }
                let refs: Vec<(&str, &dyn rusqlite::ToSql)> = params
                    .iter()
                    .map(|(n, v)| (n.as_str(), v as &dyn rusqlite::ToSql))
                    .collect();
                let v: i64 = stmt.query_row(refs.as_slice(), |r| r.get(0))?;
                v == 1
            };
            out.push(SqlCase {
                index: i,
                sql_allowed: allowed,
                eval_allowed: ev.decision.allowed,
                expect: c.expect,
                sql: q,
            });
        }
        Ok(out)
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

fn placeholder(ty: &FieldType, id: i64) -> Sq {
    match ty {
        FieldType::Enum { values, .. } => Sq::Text(values[0].clone()),
        FieldType::Scalar {
            scalar: Scalar::Text | Scalar::Uuid | Scalar::Json,
        } => Sq::Text(format!("fixture-{id}")),
        FieldType::Roles => Sq::Text("[]".into()),
        _ => Sq::Integer(0),
    }
}

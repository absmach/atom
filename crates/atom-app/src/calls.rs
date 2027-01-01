//! The calls of an app's tests, made to its operations as Atom runs them. Each
//! runs on the same records, and nothing it writes lasts.

use atom_core::db::{on_pool, Database, DbTransaction};
use proton_core::calls::{uuid, After, Call, CallResult, Expect};
use proton_core::cases::Suite;
use proton_core::contract::{Bind, ColumnType, Plan, PlanColumn, Source};
use proton_core::list::Value;
use proton_core::schema::{FieldType, Scalar};
use proton_core::sql::ident;
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use crate::operations::{self, Operations};
use crate::{App, ListError, StartError};

tokio::task_local! {
    /// The time that the tests say it is.
    static TIME: i64;
}

/// The time of a request, in Unix seconds.
pub(crate) fn now() -> i64 {
    let clock = || {
        std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |d| d.as_secs() as i64)
    };
    TIME.try_with(|time| *time).unwrap_or_else(|_| clock())
}

/// What of the `expected` result is not as an operation `gave` it.
fn differs(expected: Option<&Json>, gave: &Json) -> Vec<String> {
    let none = &Json::Null;
    let other = |what: &str, want: &Json, is: &Json| {
        (want != is).then(|| format!("{what} is {}, not {}", named(is), named(want)))
    };
    match expected {
        None => Vec::new(),
        Some(Json::Object(some)) => (some.iter())
            .filter_map(|(f, want)| other(&format!("its {f}"), want, gave.get(f).unwrap_or(none)))
            .collect(),
        Some(one) => other("its result", one, gave).into_iter().collect(),
    }
}

impl App {
    /// Make the calls of the `tests`, on a database that has the tables of the
    /// app and their records, at the time they name or else now. The database is
    /// changed: Atom's own tables are added, and the callers get the platform
    /// roles of each call.
    pub async fn calls(
        &'static self,
        db: &Database,
        code: &Operations,
        tests: Suite,
    ) -> Result<Vec<CallResult>, StartError> {
        self.views(db).await.map_err(crate::MigrateError::from)?;
        db.run_migrations().await?;
        let time = Some(tests.now).filter(|now| *now != 0);
        let time = time.unwrap_or_else(now);
        let mut all = Vec::new();
        for call in tests.calls {
            let (answer, wrong) = TIME.scope(time, self.call(db, code, &call)).await?;
            all.push(CallResult {
                call,
                answer,
                wrong,
            });
        }
        Ok(all)
    }

    async fn call(
        &'static self,
        db: &Database,
        code: &Operations,
        call: &Call,
    ) -> Result<(String, Vec<String>), StartError> {
        let caller = call
            .caller
            .split_once(':')
            .and_then(|(_, id)| id.parse().ok());
        let caller = caller.map(id).unwrap_or_default();
        platform_roles(db, caller, &call.platform_roles)
            .await
            .map_err(crate::MigrateError::from)?;
        let asked = operations::Call {
            operation: &call.operation,
            tenant: call.tenant.map(id),
            target: id(call.id),
            input: &call.input,
            retry_key: None,
            job: None,
            ends: false,
            function: None,
        };
        let mut wrong = Vec::new();
        let (got, answer) = match self.execute(db, code, caller, &asked).await {
            Ok(done) => {
                wrong.extend(differs(call.result.as_ref(), &done.result));
                if let Some(mut tx) = done.tx {
                    for after in &call.after {
                        let found = self.after(&mut tx, after).await;
                        wrong.extend(found.unwrap_or_else(|e| Some(e.to_string())));
                    }
                }
                (Expect::Done, Expect::Done.to_string())
            }
            Err(e) => {
                let status = Expect::Status(e.status());
                let says = e.to_string();
                if let Some(words) = call.says.as_ref().filter(|words| !says.contains(*words)) {
                    wrong.push(format!("it does not say \"{words}\""));
                }
                (status, format!("{status}: {says}"))
            }
        };
        if got != call.expect {
            wrong = vec![format!("expected {}, got {answer}", call.expect)];
        }
        Ok((answer, wrong))
    }

    /// What is wrong about the records there are now, if anything.
    async fn after(
        &self,
        tx: &mut DbTransaction<'_>,
        of: &After,
    ) -> Result<Option<String>, ListError> {
        let found = self.stored(tx, of).await?;
        let same = |row: &&Map<String, Json>| of.has.iter().all(|(f, v)| row.get(f) == Some(v));
        let record = match of.id {
            Some(id) => format!("{} {id}", of.model),
            None => format!("a {}", of.model),
        };
        let has = |values: &Map<String, Json>, other: Option<&Map<String, Json>>| {
            let all = (values.iter())
                .filter(|(f, v)| {
                    of.has.contains_key(*f) && other.is_none_or(|o| o.get(*f) != Some(v))
                })
                .map(|(f, v)| format!("{f} {}", named(v)));
            all.collect::<Vec<_>>().join(", ")
        };
        let there = found.iter().find(same);
        Ok(match (there, of.gone) {
            (Some(_), false) | (None, true) => None,
            (Some(_), true) if of.has.is_empty() => Some(format!("{record} is still there")),
            (Some(_), true) => Some(format!(
                "{record} with {} is still there",
                has(&of.has, None)
            )),
            (None, false) => Some(match (of.id, found.first()) {
                (Some(_), Some(row)) => format!(
                    "{record} has {}, not {}",
                    has(row, Some(&of.has)),
                    has(&of.has, Some(row))
                ),
                (Some(_), None) => format!("{record} is not there"),
                (None, _) => format!("no {} has {}", of.model, has(&of.has, None)),
            }),
        })
    }

    /// The records `of` may mean, whoever may read them: the fields it names.
    async fn stored(
        &self,
        tx: &mut DbTransaction<'_>,
        of: &After,
    ) -> Result<Vec<Map<String, Json>>, ListError> {
        let m = self.schema().models.get(&of.model);
        let m = m.ok_or_else(|| ListError::Plan(format!("unknown model `{}`", of.model)))?;
        let fields = m.fields.values().filter(|f| of.has.contains_key(&f.name));
        let mut columns = vec![("id", "id", ColumnType::Id)];
        columns.extend(fields.map(|f| {
            let ty = match &f.ty {
                FieldType::Scalar { scalar } => ColumnType::Scalar { scalar: *scalar },
                FieldType::Enum { .. } => ColumnType::Enum,
                FieldType::Ref { .. } | FieldType::PrincipalRef => ColumnType::Id,
                // Kept as JSON, and compared as a list.
                FieldType::Roles | FieldType::Many { .. } => ColumnType::Scalar {
                    scalar: Scalar::Json,
                },
            };
            (f.name.as_str(), f.column.as_str(), ty)
        }));
        let names: Vec<String> = columns.iter().map(|(_, column, _)| ident(column)).collect();
        let (one, binds) = match of.id {
            None => ("", Vec::new()),
            Some(id) => (
                " WHERE id = $1",
                vec![Bind {
                    source: Source::Query { name: "id".into() },
                    value: Some(Value::Text(uuid(id))),
                    ty: ColumnType::Id,
                }],
            ),
        };
        let plan = Plan {
            dialect: crate::dialect(tx.kind()),
            sql: format!("SELECT {} FROM {}{one}", names.join(", "), ident(&m.table)),
            binds,
            columns: (columns.into_iter())
                .map(|(name, _, ty)| PlanColumn {
                    name: name.into(),
                    model: m.name.clone(),
                    field: name.into(),
                    ty,
                    masked: false,
                })
                .collect(),
        };
        crate::run(tx, &plan, "test_records").await
    }
}

/// The id of record `n` of the tests.
fn id(n: i64) -> Uuid {
    uuid(n).parse().unwrap_or_default()
}

/// A value for a person, with a record by its id of the tests.
fn named(value: &Json) -> String {
    let uuid = value.as_str().and_then(|v| v.parse::<Uuid>().ok());
    let low = uuid.map(|u| (u.as_u128() & 0xffff_ffff_ffff) as i64);
    match low.filter(|n| Some(id(*n)) == uuid) {
        Some(n) => n.to_string(),
        None => value.to_string(),
    }
}

async fn platform_roles(db: &Database, caller: Uuid, roles: &[String]) -> Result<(), sqlx::Error> {
    on_pool!(db, |pool| {
        sqlx::query("DELETE FROM platform_roles WHERE principal_id = $1")
            .bind(caller)
            .execute(pool)
            .await?;
        for role in roles {
            sqlx::query("INSERT INTO platform_roles (principal_id, role) VALUES ($1, $2)")
                .bind(caller)
                .bind(role)
                .execute(pool)
                .await?;
        }
    });
    Ok(())
}

//! `studio test` on a database: the cases and lists through the generated SQL.

use crate::{drift, migrations, pg, sandbox};
use anyhow::Result;
use proton_core::cases::Suite;
use proton_core::schema::{Runtime, Schema};
use proton_core::sql::Dialect;
use serde::Serialize;
use std::path::Path;

/// The tests on one database, with the tables that the migrations make.
#[derive(Serialize)]
pub struct OnDatabase {
    pub database: &'static str,
    pub passed: bool,
    #[serde(skip)]
    pub tables: String,
    pub drift: Option<drift::Report>,
    pub cases: Vec<sandbox::SqlCase>,
    pub lists: Vec<sandbox::ListCheck>,
    /// PostgreSQL only, as are the two below.
    pub rls: Vec<pg::RlsCase>,
    /// The requests of the sweep over row-level security, and what was wrong.
    pub swept: usize,
    pub wrong: Vec<String>,
    #[serde(skip)]
    pub access_tables: usize,
}

/// Run `suite` on `d`: for PostgreSQL the server at `url`, or a local one.
pub fn run(
    dir: &Path,
    schema: &Schema,
    suite: &Suite,
    d: Dialect,
    url: Option<&str>,
) -> Result<OnDatabase> {
    let (ddl, tables) = migrations::tables_sql(dir, schema, d)?;
    let mut on = OnDatabase {
        database: match d {
            Dialect::Sqlite => "SQLite",
            Dialect::Postgres => "Postgres",
        },
        passed: false,
        tables,
        drift: drift::check(dir, schema, d)?,
        cases: Vec::new(),
        lists: Vec::new(),
        rls: Vec::new(),
        swept: 0,
        wrong: Vec::new(),
        access_tables: 0,
    };
    match d {
        Dialect::Sqlite => {
            let sb = sandbox::Sandbox::with_tables(&ddl)?;
            sb.load(schema, suite)?;
            on.lists = sb.lists(schema, suite)?;
            on.lists.extend(sb.list_cases(schema, suite)?);
            on.cases = sb.run(schema, suite)?;
        }
        Dialect::Postgres => {
            let mut sb = pg::PgSandbox::new(url, &ddl)?;
            sb.load(schema, suite)?;
            on.cases = sb.run(schema, suite)?;
            on.lists = sb.list_cases(schema, suite)?;
            (on.swept, on.wrong) = match schema.runtime {
                Runtime::Proton => {
                    on.rls = sb.rls(schema, suite)?;
                    sb.rls_sweep(schema, suite)?
                }
                Runtime::Atom => sb.rls_atom(schema, suite)?,
            };
            let (tables, stale) = sb.materialized(schema, suite)?;
            on.access_tables = if stale.is_empty() { tables } else { 0 };
            on.wrong.extend(stale);
        }
    }
    let drifted = |r: &drift::Report| r.findings.iter().any(|f| f.error);
    on.passed = !on.drift.as_ref().is_some_and(drifted)
        && on.cases.iter().all(|r| r.sql_allowed == r.eval_allowed)
        && on.lists.iter().all(|l| l.passed)
        && (on.rls.iter()).all(|r| r.rls_allowed.is_none_or(|a| a == r.eval_allowed))
        && on.wrong.is_empty();
    Ok(on)
}

//! Apps on Atom: the models of a Neutron project, kept in Atom's database and
//! read through plans Neutron compiles for each caller.
//!
//! Atom authenticates the caller and knows their tenant, membership and roles.
//! Neutron turns that [`AccessContext`] and a request into a [`Plan`]: SQL for
//! Atom's database, the values to bind, and the typed columns it returns. Atom
//! binds and runs the plan as it is, so the SQL that runs is the SQL Neutron
//! checked.

use std::path::Path;

use atom_core::db::DatabaseKind;
use neutron_core::contract::{self, AccessContext, Plan};
use neutron_core::list::ListQuery;
use neutron_core::sql::Dialect;
use neutron_core::{Diagnostic, Schema};

/// A compiled Neutron project.
#[derive(Clone, Debug)]
pub struct App {
    schema: Schema,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("read the Neutron project: {0}")]
    Io(#[from] std::io::Error),
    #[error("the Neutron project does not compile: {}", summary(.0))]
    Invalid(Vec<Diagnostic>),
}

fn summary(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|d| format!("{} {}", d.code, d.message))
        .collect::<Vec<_>>()
        .join("; ")
}

impl App {
    /// Compile the project in `dir` (its `schema/` folder of Cedar schema and
    /// policies).
    pub fn load(dir: &Path) -> Result<Self, LoadError> {
        let project = neutron_core::project::load(dir)?;
        match project.schema {
            Some(schema) => Ok(Self { schema }),
            None => Err(LoadError::Invalid(project.diagnostics)),
        }
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// The records of `q.model` the caller in `ctx` may read, as a plan for
    /// the database Atom runs on.
    pub fn list_plan(
        &self,
        q: &ListQuery,
        ctx: &AccessContext,
        db: DatabaseKind,
    ) -> Result<Plan, String> {
        contract::list_plan(&self.schema, q, ctx, dialect(db))
    }
}

/// Neutron's SQL dialect for the database Atom runs on.
pub fn dialect(db: DatabaseKind) -> Dialect {
    match db {
        DatabaseKind::Postgres => Dialect::Postgres,
        DatabaseKind::Sqlite => Dialect::Sqlite,
    }
}

#[cfg(test)]
mod tests {
    use neutron_core::contract::Caller;
    use neutron_core::list::Value;

    use super::*;

    fn app() -> App {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../neutron-core/fixtures/projects");
        App::load(&dir).expect("the example project compiles")
    }

    fn ctx() -> AccessContext {
        AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(12),
            },
            tenant: Some(Value::Int(1)),
            member: true,
            roles: ["editor".to_string()].into(),
            scopes: None,
            now: 1_700_000_000,
        }
    }

    #[test]
    fn plans_follow_the_database_atom_runs_on() {
        let app = app();
        let q: ListQuery =
            serde_json::from_value(serde_json::json!({ "model": "Project" })).expect("list query");
        let pg = app
            .list_plan(&q, &ctx(), DatabaseKind::Postgres)
            .expect("postgres plan");
        assert_eq!(pg.dialect, Dialect::Postgres);
        assert!(
            pg.sql.contains("$1") && !pg.sql.contains("?1"),
            "{}",
            pg.sql
        );
        let lite = app
            .list_plan(&q, &ctx(), DatabaseKind::Sqlite)
            .expect("sqlite plan");
        assert!(lite.sql.contains("?1"), "{}", lite.sql);
    }

    #[test]
    fn a_project_that_does_not_compile_is_refused() {
        let empty = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(matches!(App::load(&empty), Err(LoadError::Invalid(_))));
    }
}

//! Apps on Atom: the models of a Neutron project, kept in Atom's database and
//! read through plans Neutron compiles for each caller.
//!
//! Atom authenticates the caller and knows their tenant, membership and roles.
//! Neutron turns that [`AccessContext`] and a request into a [`Plan`]: SQL for
//! Atom's database, the values to bind, and the typed columns it returns. Atom
//! binds and runs the plan as it is, so the SQL that runs is the SQL Neutron
//! checked.

mod broker;
mod grants;
mod postgres;
mod scopes;
mod sqlite;
mod writes;

pub use writes::{values as write_values, REFUSED};

pub use grants::{GrantError, NewGrant, RecordRef};
pub use scopes::Who;

use std::path::{Path, PathBuf};

use atom_core::db::{Database, DatabaseKind};
use neutron_core::contract::{self, AccessContext, Plan};
pub use neutron_core::list::ListQuery;
use neutron_core::migrate::Snapshot;
use neutron_core::sql::{self, Dialect};
use neutron_core::{Diagnostic, Runtime, Schema, Source};

/// Atom's default app (`project/`): a tenant and its roles. Atom's callers,
/// `Human` and `Device`, are built into the Atom target.
const ATOM_PROJECT: [(&str, &str); 2] = [
    (
        "schema/atom.cedarschema",
        include_str!("../project/schema/atom.cedarschema"),
    ),
    (
        "schema/atom.cedar",
        include_str!("../project/schema/atom.cedar"),
    ),
];

/// The default app's data-model migrations, as `neutron migrate` wrote them
/// into `project/migrations/`. A test keeps this list in step with the files.
const ATOM_MIGRATIONS_POSTGRES: [(&str, &str); 3] = [
    (
        "0001_init.sql",
        include_str!("../project/migrations/postgres/0001_init.sql"),
    ),
    (
        "0002_agents.sql",
        include_str!("../project/migrations/postgres/0002_agents.sql"),
    ),
    (
        "0003_directory_role.sql",
        include_str!("../project/migrations/postgres/0003_directory_role.sql"),
    ),
];
const ATOM_MIGRATIONS_SQLITE: [(&str, &str); 2] = [
    (
        "0001_init.sql",
        include_str!("../project/migrations/sqlite/0001_init.sql"),
    ),
    (
        "0002_agents.sql",
        include_str!("../project/migrations/sqlite/0002_agents.sql"),
    ),
];
/// What the default app's migrations give, as `neutron migrate` recorded it.
const ATOM_SNAPSHOT_POSTGRES: &str = include_str!("../project/migrations/postgres/schema.json");
const ATOM_SNAPSHOT_SQLITE: &str = include_str!("../project/migrations/sqlite/schema.json");

/// A compiled Neutron project.
#[derive(Clone, Debug)]
pub struct App {
    schema: Schema,
    /// The project's folder; `None` for Atom's default app.
    dir: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("read the Neutron project: {0}")]
    Io(#[from] std::io::Error),
    #[error("the Neutron project does not compile: {}", summary(.0))]
    Invalid(Vec<Diagnostic>),
}

/// The app Atom runs, compiled once: the project in `ATOM_APP_DIR`, or
/// Atom's default app.
pub fn atom_project() -> Result<&'static App, &'static LoadError> {
    static APP: std::sync::OnceLock<Result<App, LoadError>> = std::sync::OnceLock::new();
    APP.get_or_init(|| match std::env::var_os(APP_DIR) {
        Some(dir) => App::load(Path::new(&dir)),
        None => App::atom(),
    })
    .as_ref()
}

/// The environment variable naming the folder of the Neutron app Atom runs.
pub const APP_DIR: &str = "ATOM_APP_DIR";

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("Neutron apps run on PostgreSQL only, for now")]
    Unsupported,
    #[error("the caller is not registered")]
    UnknownCaller,
    #[error("{0}")]
    Plan(String),
    #[error("`{0}` is not an id")]
    NotAnId(String),
    #[error("run the list: {0}")]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("read the app's migrations: {0}")]
    Read(#[from] std::io::Error),
    #[error("apply the app's migrations: {0}")]
    Database(#[from] sqlx::Error),
    #[error("read the app's migrations/{folder}/schema.json: {error}")]
    Snapshot { folder: &'static str, error: String },
    #[error(
        "the app's migrations/{folder} are behind its model ({count} changes, the first: {first}); \
         write the next migration with `neutron migrate --dialect {folder}` and start again"
    )]
    Behind {
        folder: &'static str,
        count: usize,
        first: String,
    },
}

/// Bring Atom's database up to date, in order: the app's data-model
/// migrations and the `entities` view, then Atom's own migrations, which
/// reference the app's `principals` and `tenants`. On SQLite only Atom's own,
/// for now. Returns the app migrations applied.
pub async fn migrate(db: &Database) -> Result<Vec<String>, StartError> {
    let applied = match db.kind() {
        DatabaseKind::Postgres => {
            atom_project()
                .map_err(|e| StartError::Load(e.to_string()))?
                .install(db)
                .await?
        }
        DatabaseKind::Sqlite => Vec::new(),
    };
    db.run_migrations().await?;
    Ok(applied)
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Atom's Neutron app: {0}")]
    Load(String),
    #[error(transparent)]
    App(#[from] MigrateError),
    #[error("apply Atom's migrations: {0}")]
    Atom(#[from] sqlx::migrate::MigrateError),
}

/// Databases for tests, migrated the way Atom starts.
pub mod testing {
    use atom_core::db::Database;

    /// The shared test database (see `atom_core::db::testing`), migrated.
    pub async fn database() -> Database {
        let db = atom_core::db::testing::connect().await;
        crate::migrate(&db)
            .await
            .expect("migrate the test database");
        db
    }

    /// [`database`] capped at one connection.
    pub async fn single_connection_database() -> Database {
        database()
            .await
            .with_max_connections(1, &atom_core::db::testing::pool_config())
            .await
            .expect("open single-connection test pool")
    }
}

fn summary(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|d| format!("{} {}", d.code, d.message))
        .collect::<Vec<_>>()
        .join("; ")
}

impl App {
    /// Atom's default app, built into the binary.
    pub fn atom() -> Result<Self, LoadError> {
        let sources = ATOM_PROJECT
            .iter()
            .map(|(name, text)| Source {
                name: (*name).into(),
                text: (*text).into(),
            })
            .collect::<Vec<_>>();
        Self::compile(&sources, None)
    }

    /// Compile the project in `dir` (its `schema/` folder of Cedar schema and
    /// policies) for Atom.
    pub fn load(dir: &Path) -> Result<Self, LoadError> {
        Self::compile(
            &neutron_core::project::read_sources(dir)?,
            Some(dir.to_path_buf()),
        )
    }

    fn compile(sources: &[Source], dir: Option<PathBuf>) -> Result<Self, LoadError> {
        if !sources.iter().any(|s| s.name.ends_with(".cedarschema")) {
            return Err(LoadError::Invalid(vec![Diagnostic::new(
                "N0003",
                "no Cedar schema in this folder",
            )]));
        }
        let compiled = neutron_core::compile_for(sources, Runtime::Atom);
        match compiled.schema {
            Some(schema) => Ok(Self { schema, dir }),
            None => Err(LoadError::Invalid(compiled.diagnostics)),
        }
    }

    /// The project's data-model migrations for `db`, in order: the files
    /// `neutron migrate` wrote into its `migrations/<database>/` folder.
    pub fn migrations(&self, db: DatabaseKind) -> std::io::Result<Vec<(String, String)>> {
        let Some(dir) = &self.dir else {
            let built_in: &[(&str, &str)] = match db {
                DatabaseKind::Postgres => &ATOM_MIGRATIONS_POSTGRES,
                DatabaseKind::Sqlite => &ATOM_MIGRATIONS_SQLITE,
            };
            return Ok(built_in
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect());
        };
        migration_files(&dir.join("migrations").join(folder(db)))
    }

    /// Fail unless the project's migrations for `db` give its model: Atom
    /// would otherwise serve a model its tables do not hold, and fail only
    /// when a request reaches what is missing.
    pub fn check_migrations(&self, db: DatabaseKind) -> Result<(), MigrateError> {
        let folder = folder(db);
        let text = match &self.dir {
            None => Some(match db {
                DatabaseKind::Postgres => ATOM_SNAPSHOT_POSTGRES.to_string(),
                DatabaseKind::Sqlite => ATOM_SNAPSHOT_SQLITE.to_string(),
            }),
            Some(dir) => match std::fs::read_to_string(
                dir.join("migrations").join(folder).join("schema.json"),
            ) {
                Ok(t) => Some(t),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            },
        };
        let snapshot = match text {
            Some(t) => {
                serde_json::from_str::<Snapshot>(&t).map_err(|e| MigrateError::Snapshot {
                    folder,
                    error: e.to_string(),
                })?
            }
            None => Snapshot::new(dialect(db)),
        };
        let behind = snapshot.behind(&self.schema);
        match behind.first() {
            None => Ok(()),
            Some(c) => Err(MigrateError::Behind {
                folder,
                count: behind.len(),
                first: c.sql.lines().next().unwrap_or_default().to_string(),
            }),
        }
    }

    /// Apply the project's data-model migrations not applied yet, once they
    /// give its model. Returns the names of those applied.
    pub async fn migrate(&self, db: &Database) -> Result<Vec<String>, MigrateError> {
        self.check_migrations(db.kind())?;
        let migrations = self.migrations(db.kind())?;
        Ok(match db {
            Database::Postgres(pool) => postgres::migrate(pool, &migrations).await?,
            Database::Sqlite(lite) => sqlite::migrate(&lite.pool, &migrations).await?,
        })
    }

    /// Put the project on Atom's database: its data-model migrations, then
    /// the `entities` view Atom reads callers through. Atom's own migrations
    /// come after (see [`migrate`]). PostgreSQL only, for now.
    pub async fn install(&self, db: &Database) -> Result<Vec<String>, MigrateError> {
        let applied = self.migrate(db).await?;
        let kinds: Vec<postgres::KindTable> = self
            .schema
            .principal_models()
            .filter(|m| !m.external)
            .filter_map(|m| {
                Some(postgres::KindTable {
                    kind: m.principal.as_ref()?.as_str(),
                    table: &m.table,
                    tenant_column: self
                        .schema
                        .tenant_field(m)
                        .map(|f| m.fields[f].column.as_str()),
                })
            })
            .collect();
        postgres::entities(db.as_postgres(), &kinds).await?;
        Ok(applied)
    }

    /// The records of `q.model` the caller may read in `tenant`, as JSON
    /// objects: the caller's kind, membership and roles are looked up, the
    /// list is planned for them, and the plan runs as it is. PostgreSQL only.
    pub async fn list(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<uuid::Uuid>,
        q: &ListQuery,
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, ListError> {
        let caller: crate::Who = caller.into();
        if db.kind() != DatabaseKind::Postgres {
            return Err(ListError::Unsupported);
        }
        let pool = db.as_postgres();
        let ctx = postgres::context(pool, self.schema(), caller, tenant).await?;
        let plan = self
            .list_plan(q, &ctx, DatabaseKind::Postgres)
            .map_err(ListError::Plan)?;
        postgres::run(pool, &plan).await
    }

    /// How many records of `q.model` the caller may read in `tenant`, filters
    /// applied. PostgreSQL only.
    pub async fn count(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<uuid::Uuid>,
        q: &ListQuery,
    ) -> Result<i64, ListError> {
        let caller: crate::Who = caller.into();
        if db.kind() != DatabaseKind::Postgres {
            return Err(ListError::Unsupported);
        }
        let pool = db.as_postgres();
        let ctx = postgres::context(pool, self.schema(), caller, tenant).await?;
        let plan = contract::count_plan(&self.schema, q, &ctx, Dialect::Postgres)
            .map_err(ListError::Plan)?;
        let rows = postgres::run(pool, &plan).await?;
        Ok(rows
            .first()
            .and_then(|r| r.get("count"))
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0))
    }

    /// The tables the project's models need, and the view of its callers, as
    /// `CREATE` statements for Atom's database. Atom's own tables (`tenants`,
    /// `principals`) are not among them.
    pub fn ddl(&self, db: DatabaseKind) -> String {
        sql::ddl(&self.schema, dialect(db))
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

fn folder(db: DatabaseKind) -> &'static str {
    match db {
        DatabaseKind::Postgres => "postgres",
        DatabaseKind::Sqlite => "sqlite",
    }
}

/// The `.sql` files of a migrations folder, by name; none when it is missing.
fn migration_files(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".sql"))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    names.sort();
    names
        .into_iter()
        .map(|n| Ok((n.clone(), std::fs::read_to_string(dir.join(&n))?)))
        .collect()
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
        App::atom().expect("Atom's project compiles")
    }

    fn ctx() -> AccessContext {
        AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()),
            },
            tenant: Some(Value::Text("7d2f5b0c-9a41-4c3e-8f6d-2b1e0a9c8d7f".into())),
            member: true,
            roles: ["member".to_string()].into(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_700_000_000,
            platform_roles: Default::default(),
            context: Default::default(),
        }
    }

    #[test]
    fn plans_follow_the_database_atom_runs_on() {
        let app = app();
        let q: ListQuery =
            serde_json::from_value(serde_json::json!({ "model": "Human" })).expect("list query");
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
    fn atoms_callers_are_tables_registered_in_principals() {
        let app = app();
        let kinds: Vec<String> = app
            .schema()
            .principal_kinds()
            .iter()
            .map(|k| k.as_str().to_string())
            .collect();
        assert_eq!(
            kinds,
            [
                "agent",
                "application",
                "device",
                "human",
                "service",
                "workload"
            ]
        );
        let ddl = app.ddl(DatabaseKind::Postgres);
        assert!(
            ddl.contains(r#"REFERENCES "principals" (id, "kind") ON DELETE CASCADE"#),
            "{ddl}"
        );
        assert!(
            ddl.contains(r#"CREATE TABLE "principals""#)
                && ddl.contains(r#"CREATE TABLE "tenants""#),
            "{ddl}"
        );
        assert!(ddl.contains(r#"CREATE VIEW "principal_info""#), "{ddl}");
    }

    #[test]
    fn the_built_in_migrations_are_the_default_apps_files() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("project/migrations");
        for (db, built_in) in [
            ("postgres", &ATOM_MIGRATIONS_POSTGRES[..]),
            ("sqlite", &ATOM_MIGRATIONS_SQLITE[..]),
        ] {
            let files = migration_files(&dir.join(db)).unwrap();
            let built_in: Vec<(String, String)> = built_in
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect();
            assert_eq!(
                files, built_in,
                "list every file of project/migrations/{db} in lib.rs"
            );
        }
    }

    #[test]
    fn a_project_that_does_not_compile_is_refused() {
        let empty = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(matches!(App::load(&empty), Err(LoadError::Invalid(_))));
    }

    #[test]
    fn atom_starts_only_on_migrations_that_give_the_model() {
        for db in [DatabaseKind::Postgres, DatabaseKind::Sqlite] {
            app().check_migrations(db).expect("the default app");
            let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/neutron-app");
            App::load(&example)
                .expect("the example app")
                .check_migrations(db)
                .expect("the example app's migrations");
        }

        // The default app's migrations, with a model that has grown a field.
        let dir = std::env::temp_dir().join(format!("atom-app-behind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::create_dir_all(dir.join("migrations/postgres")).unwrap();
        let (schema, policies) = (ATOM_PROJECT[0].1, ATOM_PROJECT[1].1);
        std::fs::write(
            dir.join("schema/atom.cedarschema"),
            format!("{schema}\nentity Human {{ phone?: String }};\n"),
        )
        .unwrap();
        std::fs::write(dir.join("schema/atom.cedar"), policies).unwrap();
        std::fs::write(
            dir.join("migrations/postgres/schema.json"),
            ATOM_SNAPSHOT_POSTGRES,
        )
        .unwrap();
        let app = App::load(&dir).unwrap();
        let err = app
            .check_migrations(DatabaseKind::Postgres)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("behind its model") && err.contains("phone"),
            "{err}"
        );
        // No migrations at all is behind as well.
        let err = app
            .check_migrations(DatabaseKind::Sqlite)
            .unwrap_err()
            .to_string();
        assert!(err.contains("migrations/sqlite are behind"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

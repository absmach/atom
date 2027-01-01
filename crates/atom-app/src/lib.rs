//! Apps on Atom: the models of a Proton project, kept in Atom's database and
//! read through plans Proton compiles for each caller.
//!
//! Atom authenticates the caller and knows their tenant, membership and roles.
//! Proton turns that [`AccessContext`] and a request into a [`Plan`]: SQL for
//! Atom's database, the values to bind, and the typed columns it returns. Atom
//! binds and runs the plan as it is, so the SQL that runs is the SQL Proton
//! checked.

mod broker;
pub mod calls;
pub mod explore;
pub mod functions;
mod grants;
mod history;
pub mod jobs;
mod models;
pub mod operations;
mod postgres;
mod readable;
mod related;
mod scopes;
mod sight;
mod sqlite;
mod writes;

pub use proton_core::access;
pub use writes::{
    client_context, Group, Named, Question, Unmade, Write, Written, MAX_WRITES, REFUSED,
};

pub use grants::{GrantError, NewGrant, RecordRef, MANAGE_ACCESS};
pub use models::{FieldInfo, ModelInfo};
pub use readable::{Param, Readable};
pub use scopes::Who;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use atom_core::db::{Database, DatabaseKind, DbTransaction};
use atom_core::metrics::AppTimer;
use proton_core::contract::{self, AccessContext, Plan};
pub use proton_core::list::{Filter, ListQuery, Op, Related, Sort, Summary, MAX_RECORDS};
use proton_core::list::{Strategy, Value};
use proton_core::migrate::Snapshot;
use proton_core::sql::{self, Dialect};
use proton_core::{Diagnostic, Runtime, Schema, Source};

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

/// The default app's data-model migrations, as `migrate` wrote them
/// into `project/migrations/`. A test keeps this list in step with the files.
const ATOM_MIGRATIONS_POSTGRES: [(&str, &str); 9] = [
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
    (
        "0004_platform.sql",
        include_str!("../project/migrations/postgres/0004_platform.sql"),
    ),
    (
        "0005_index_names.sql",
        include_str!("../project/migrations/postgres/0005_index_names.sql"),
    ),
    (
        "0006_member_index.sql",
        include_str!("../project/migrations/postgres/0006_member_index.sql"),
    ),
    (
        "0007_grant_once.sql",
        include_str!("../project/migrations/postgres/0007_grant_once.sql"),
    ),
    (
        "0008_tenant_time_zone.sql",
        include_str!("../project/migrations/postgres/0008_tenant_time_zone.sql"),
    ),
    (
        "0009_one_index_a_tenant.sql",
        include_str!("../project/migrations/postgres/0009_one_index_a_tenant.sql"),
    ),
];
const ATOM_MIGRATIONS_SQLITE: [(&str, &str); 9] = [
    (
        "0001_init.sql",
        include_str!("../project/migrations/sqlite/0001_init.sql"),
    ),
    (
        "0002_agents.sql",
        include_str!("../project/migrations/sqlite/0002_agents.sql"),
    ),
    (
        "0003_platform.sql",
        include_str!("../project/migrations/sqlite/0003_platform.sql"),
    ),
    (
        "0004_index_names.sql",
        include_str!("../project/migrations/sqlite/0004_index_names.sql"),
    ),
    (
        "0005_member_index.sql",
        include_str!("../project/migrations/sqlite/0005_member_index.sql"),
    ),
    (
        "0006_grant_once.sql",
        include_str!("../project/migrations/sqlite/0006_grant_once.sql"),
    ),
    (
        "0007_tenant_time_zone.sql",
        include_str!("../project/migrations/sqlite/0007_tenant_time_zone.sql"),
    ),
    (
        "0008_portable_checks.sql",
        include_str!("../project/migrations/sqlite/0008_portable_checks.sql"),
    ),
    (
        "0009_one_index_a_tenant.sql",
        include_str!("../project/migrations/sqlite/0009_one_index_a_tenant.sql"),
    ),
];
/// What the default app's migrations give, as `migrate` recorded it.
const ATOM_SNAPSHOT_POSTGRES: &str = include_str!("../project/migrations/postgres/schema.json");
const ATOM_SNAPSHOT_SQLITE: &str = include_str!("../project/migrations/sqlite/schema.json");

/// How many actions a list may be asked about.
const MAX_ACTIONS: usize = 20;

/// What a page comes with, when asked for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Beside<'a> {
    /// How many records there are in all.
    pub total: bool,
    /// What the caller may do with records of the answer.
    pub asked: &'a [Asked],
}

/// Records of an answer, and the actions asked about each of them.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Asked {
    pub model: String,
    pub actions: Vec<String>,
    /// The related lists that lead to them, by name and from the outside in:
    /// none for the records of the page itself.
    pub under: Vec<String>,
    /// Where a row has their id: `id`, or `shelf.id` for the record that a
    /// reference leads to.
    pub id: String,
}

/// For each model asked about, and each of its records by id, those of the
/// actions that the caller may do: what a check of each would say.
pub type Allowed = HashMap<String, serde_json::Map<String, serde_json::Value>>;

/// Records of a list, and what was asked for beside them.
#[derive(Debug, Default)]
pub struct Page {
    pub items: Vec<serde_json::Map<String, serde_json::Value>>,
    pub total: Option<i64>,
    /// Empty when nothing was asked.
    pub allowed: Allowed,
}

/// A compiled Proton project.
#[derive(Clone, Debug)]
pub struct App {
    schema: Schema,
    /// The operations its `proton.toml` declares.
    operations: Vec<proton_core::operations::Operation>,
    /// The jobs that run them later.
    jobs: Vec<jobs::Job>,
    /// What other services call.
    hooks: Vec<proton_core::functions::Hook>,
    /// The settings of their code, which it declares too.
    settings: Vec<proton_core::settings::Setting>,
    /// The project's folder; `None` for Atom's default app.
    dir: Option<PathBuf>,
    /// [`App::digest`].
    digest: Option<String>,
    /// How lists find the caller's records: [`LISTS`].
    lists: Strategy,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("read the Proton project: {0}")]
    Io(#[from] std::io::Error),
    #[error("the Proton project does not compile: {}", summary(.0))]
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

/// How lists find records, by the value of [`LISTS`].
fn lists(setting: Option<&str>) -> Strategy {
    match setting {
        Some("plain") => Strategy::Plain,
        _ => Strategy::Candidates,
    }
}

/// PostgreSQL: lock the callers `$1` (an array of ids) until the transaction
/// ends, in the order of their ids. Their writers serialize on the same rows of
/// `principals`, so what a later statement reads of them does not change until
/// then. Reading `entities` `FOR UPDATE` locks nothing.
pub const LOCK_CALLERS: &str = "SELECT 1 FROM principals WHERE id = ANY($1) ORDER BY id FOR UPDATE";

pub use proton_core::atom;
pub use proton_core::atom::{DEFAULT_TENANT_MODEL, FILE_MODEL, PLATFORM_MODEL};

/// The platform's one record.
pub const PLATFORM: uuid::Uuid = uuid::Uuid::nil();

/// The environment variable naming the folder of the Proton app Atom runs.
pub const APP_DIR: &str = "ATOM_APP_DIR";

/// `plain` lists by checking the read rule on the records in order, as
/// Proton did before it started from what the caller holds; anything else,
/// or nothing, starts from what the caller holds. Both list the same.
pub const LISTS: &str = "ATOM_APP_LISTS";

fn now_at(revision: &Option<i64>) -> String {
    revision.map_or(String::new(), |r| format!(": it is at revision {r} now"))
}

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("the caller is not registered")]
    UnknownCaller,
    /// The caller, its own tenant, or the tenant asked about is not active:
    /// allowed nothing, whatever the app's rules say.
    #[error("the caller or the tenant is not active")]
    Inactive,
    /// The caller is no active member of the tenant a list of a model kept
    /// per tenant runs in, and holds no platform role that admits it: there
    /// it could list nothing, which is a refusal, not an empty answer.
    #[error("the caller is not a member of the tenant")]
    Outsider,
    #[error("{0}")]
    Plan(String),
    #[error("already a member")]
    Member,
    /// Someone else wrote the record since the caller read it. It is at this
    /// revision now, if they may read that.
    #[error("the record changed since you read it{}", now_at(.0))]
    Moved(Option<i64>),
    /// The field takes a value `@once`, and has one.
    #[error("`{0}` is set once, and it is set already")]
    Set(String),
    /// Another record holds the time: which is not said.
    #[error("this time is taken")]
    Taken,
    /// The caller made another group of writes under this key.
    #[error("`retry_key` was used for another request, or with a token for something else")]
    KeyUsed,
    /// The write is made for a job that someone else has now, or nobody.
    #[error("the job is not yours any more: its claim ended, it was started again, or its record is gone")]
    Lost,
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
         write the next one and start again"
    )]
    Behind {
        folder: &'static str,
        count: usize,
        first: String,
    },
}

/// Bring Atom's database up to date, in order: the app's data-model
/// migrations and the `entities` view, then Atom's own migrations, which
/// reference the app's `principals` and `tenants`. Returns the app
/// migrations applied.
pub async fn migrate(db: &Database) -> Result<Vec<String>, StartError> {
    let applied = atom_project()
        .map_err(|e| StartError::Load(e.to_string()))?
        .install(db)
        .await?;
    db.run_migrations().await?;
    Ok(applied)
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Atom's Proton app: {0}")]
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

    /// Write Atom's own project to `dir` with `models` and `rules` added, and
    /// the migrations for them, as `migrate` would. A file of the project that
    /// `dir` already has stays.
    pub fn project_with(dir: &std::path::Path, models: &str, rules: &str) -> std::io::Result<()> {
        use std::fs;
        let at = |name: &str| dir.join(name);
        fs::create_dir_all(at("schema"))?;
        for (name, text) in crate::ATOM_PROJECT {
            if !at(name).exists() {
                fs::write(at(name), text)?;
            }
        }
        fs::write(at("schema/own.cedarschema"), models)?;
        fs::write(at("schema/own.cedar"), rules)?;
        let app = crate::App::load(dir).map_err(std::io::Error::other)?;
        for (folder, migrations, snapshot) in [
            (
                "postgres",
                &crate::ATOM_MIGRATIONS_POSTGRES,
                crate::ATOM_SNAPSHOT_POSTGRES,
            ),
            (
                "sqlite",
                &crate::ATOM_MIGRATIONS_SQLITE,
                crate::ATOM_SNAPSHOT_SQLITE,
            ),
        ] {
            let folder = at("migrations").join(folder);
            fs::create_dir_all(&folder)?;
            for (name, sql) in migrations {
                fs::write(folder.join(name), sql)?;
            }
            let mut snapshot: proton_core::migrate::Snapshot = serde_json::from_str(snapshot)?;
            let made: Vec<String> = (snapshot.behind(app.schema()).into_iter())
                .map(|change| change.sql)
                .collect();
            fs::write(folder.join("0100_own.sql"), made.join("\n"))?;
            snapshot.tables = proton_core::sql::tables(app.schema(), snapshot.dialect);
            snapshot.principal_view =
                proton_core::sql::principal_view(app.schema(), snapshot.dialect);
            fs::write(
                folder.join("schema.json"),
                serde_json::to_string(&snapshot)?,
            )?;
        }
        Ok(())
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
        Self::compile(&sources, "", None)
    }

    /// Compile the project in `dir` (its `schema/` folder of Cedar schema and
    /// policies, and the operations of its `proton.toml`) for Atom.
    pub fn load(dir: &Path) -> Result<Self, LoadError> {
        let settings = match std::fs::read_to_string(dir.join("proton.toml")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            text => text?,
        };
        Self::compile(
            &proton_core::project::read_sources(dir)?,
            &settings,
            Some(dir.to_path_buf()),
        )
    }

    fn compile(
        sources: &[Source],
        settings: &str,
        dir: Option<PathBuf>,
    ) -> Result<Self, LoadError> {
        if !sources.iter().any(|s| s.name.ends_with(".cedarschema")) {
            return Err(LoadError::Invalid(vec![Diagnostic::new(
                "P0003",
                "no Cedar schema in this folder",
            )]));
        }
        let compiled = proton_core::compile_for(sources, Runtime::Atom);
        // Atom keeps its tenants, their members and invitations in the app's
        // tenant model's table: an app runs inside tenants, even one.
        if compiled.schema.as_ref().is_some_and(|s| s.tenant.is_none()) {
            return Err(LoadError::Invalid(vec![Diagnostic::new(
                "P0176",
                "Atom runs an app inside tenants: mark one model @tenant",
            )
            .help(
                "a single-tenant app declares its tenant and works in its one record of it",
            )]));
        }
        let invalid = LoadError::Invalid;
        let operations = match &compiled.schema {
            Some(schema) => proton_core::operations::parse(schema, settings).map_err(invalid)?,
            None => Vec::new(),
        };
        match compiled.schema {
            Some(schema) => Ok(Self {
                jobs: proton_core::jobs::parse(&schema, &operations, settings)
                    .map_err(LoadError::Invalid)?,
                hooks: proton_core::functions::parse(&schema, settings)
                    .map_err(LoadError::Invalid)?,
                operations,
                settings: proton_core::settings::parse(Runtime::Atom, settings)
                    .map_err(LoadError::Invalid)?,
                schema,
                digest: (dir.as_deref())
                    .map(proton_core::project::digest)
                    .transpose()?,
                dir,
                lists: lists(std::env::var(LISTS).ok().as_deref()),
            }),
            None => Err(LoadError::Invalid(compiled.diagnostics)),
        }
    }

    /// Which app it is, as `atom deploy` names it; `None` for Atom's default app.
    pub fn digest(&self) -> Option<&str> {
        self.digest.as_deref()
    }

    /// The settings of its operations' code, as `proton.toml` declares them.
    pub fn settings(&self) -> &[proton_core::settings::Setting] {
        &self.settings
    }

    /// The project's folder; `None` for Atom's default app.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// The project's data-model migrations for `db`, in order: the files
    /// `migrate` wrote into its `migrations/<database>/` folder.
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
    /// come after (see [`migrate`]).
    pub async fn install(&self, db: &Database) -> Result<Vec<String>, MigrateError> {
        let applied = self.migrate(db).await?;
        self.views(db).await?;
        Ok(applied)
    }

    /// What Atom reads the app's own tables through.
    pub(crate) async fn views(&self, db: &Database) -> Result<(), sqlx::Error> {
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
        match db {
            Database::Postgres(pool) => postgres::entities(pool, &kinds).await?,
            Database::Sqlite(lite) => sqlite::entities(&lite.pool, &kinds).await?,
        }
        // The platform's one record, where the app declares it.
        if let Some(m) = self.schema.models.get(PLATFORM_MODEL) {
            let table = sql::ident(&m.table);
            match db {
                Database::Postgres(pool) => postgres::platform(pool, &table).await?,
                Database::Sqlite(lite) => sqlite::platform(&lite.pool, &table).await?,
            }
        }
        Ok(())
    }

    /// The records of `q.model` the caller may read in `tenant`, as JSON
    /// objects: the caller's kind, membership and roles are looked up, the
    /// list is planned for them, and the plan runs as it is.
    pub async fn list(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<uuid::Uuid>,
        q: &ListQuery,
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, ListError> {
        let beside = Beside::default();
        Ok(self.page(db, caller.into(), tenant, q, beside).await?.items)
    }

    /// Obtain the page and what is asked for `beside` it with the same roles,
    /// token scopes, evaluation time and visible records, even during a
    /// revocation.
    pub async fn page(
        &self,
        db: &Database,
        caller: Who,
        tenant: Option<uuid::Uuid>,
        q: &ListQuery,
        beside: Beside<'_>,
    ) -> Result<Page, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = context(&mut tx, self.schema(), caller, tenant).await?;
        self.page_in(&mut tx, &ctx, q, beside).await
    }

    /// [`App::page`] in a transaction, for the caller in `ctx`.
    async fn page_in(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        q: &ListQuery,
        beside: Beside<'_>,
    ) -> Result<Page, ListError> {
        self.admit(ctx, &q.model)?;
        let plan = AppTimer::start(tx.kind(), "list_plan")
            .finish(self.list_plan(q, ctx, tx.kind()))
            .map_err(ListError::Plan)?;
        // Planned before anything is read: what it may not ask is refused
        // whether or not there are records.
        let (s, d) = (&self.schema, dialect(tx.kind()));
        let related = contract::related_plans(s, q, ctx, d, self.lists).map_err(ListError::Plan)?;
        let allowed = self.allowed_plans(beside.asked, ctx, d)?;
        let mut items = run(tx, &plan, "list_sql").await?;
        related::bring(tx, related, &mut items).await?;
        let total = match beside.total {
            true => Some(self.count_in(tx, q, ctx).await?),
            false => None,
        };
        let allowed = related::allowed(tx, allowed, beside.asked, &items).await?;
        Ok(Page {
            items,
            total,
            allowed,
        })
    }

    /// The plans that say what the caller in `ctx` may do with the records of
    /// an answer: one for each model, wherever the answer has its records.
    fn allowed_plans<'a>(
        &self,
        asked: &'a [Asked],
        ctx: &AccessContext,
        d: Dialect,
    ) -> Result<Vec<related::AllowedPlan<'a>>, ListError> {
        let few = |n: usize| match n > MAX_ACTIONS {
            true => Err(ListError::Plan(format!(
                "a list says of {MAX_ACTIONS} actions at most whether they are allowed"
            ))),
            false => Ok(()),
        };
        let mut models: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for of in asked {
            // First of all: to compare the names of a long list takes long.
            few(of.actions.len())?;
            let its = models.entry(&of.model).or_default();
            for action in &of.actions {
                if !its.contains(&action.as_str()) {
                    its.push(action);
                }
            }
            few(its.len())?;
        }
        let plan = |(model, actions): (&'a str, Vec<&'a str>)| {
            let targets =
                (actions.iter().map(|a| self.target(model, a))).collect::<Result<Vec<_>, _>>()?;
            let plan = contract::allowed_each_plan(&self.schema, model, &targets, ctx, d);
            Ok(related::AllowedPlan {
                model,
                actions,
                plan: plan.map_err(ListError::Plan)?,
            })
        };
        models.into_iter().map(plan).collect()
    }

    /// Record `id` of `q.model` as the caller may read it in `tenant`, with
    /// the `joins` and `fields` of `q`, and what is `asked` about it: a page of
    /// that one record, without any when it is not there or not theirs to read.
    pub async fn get(
        &self,
        db: &Database,
        caller: Who,
        tenant: Option<uuid::Uuid>,
        id: uuid::Uuid,
        q: ListQuery,
        asked: &[Asked],
    ) -> Result<Page, ListError> {
        let beside = Beside {
            total: false,
            asked,
        };
        self.page(db, caller, tenant, &only(id, q), beside).await
    }

    /// The records the caller may read in `tenant`, in groups and added up:
    /// for each group `by`, what its records share, their `count`, and the
    /// `sum`, `avg`, `min` and `max` asked for.
    pub async fn summary(
        &self,
        db: &Database,
        caller: Who,
        tenant: Option<uuid::Uuid>,
        of: &Summary,
    ) -> Result<Vec<serde_json::Value>, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = context(&mut tx, self.schema(), caller, tenant).await?;
        self.summary_in(&mut tx, of, &ctx).await
    }

    async fn summary_in(
        &self,
        tx: &mut DbTransaction<'_>,
        of: &Summary,
        ctx: &AccessContext,
    ) -> Result<Vec<serde_json::Value>, ListError> {
        self.admit(ctx, &of.model)?;
        let (s, d) = (&self.schema, dialect(tx.kind()));
        let plan = AppTimer::start(tx.kind(), "summary_plan")
            .finish(contract::summary_plan_using(s, of, ctx, d, self.lists))
            .map_err(ListError::Plan)?;
        let rows = run(tx, &plan, "summary_sql").await?;
        Ok(rows.into_iter().map(group).collect())
    }

    /// How many records of `q.model` the caller may read in `tenant`, filters
    /// applied.
    pub async fn count(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<uuid::Uuid>,
        q: &ListQuery,
    ) -> Result<i64, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = context(&mut tx, self.schema(), caller.into(), tenant).await?;
        self.count_in(&mut tx, q, &ctx).await
    }

    async fn count_in(
        &self,
        tx: &mut DbTransaction<'_>,
        q: &ListQuery,
        ctx: &AccessContext,
    ) -> Result<i64, ListError> {
        self.admit(ctx, &q.model)?;
        let plan = AppTimer::start(tx.kind(), "count_plan")
            .finish(contract::count_plan_using(
                &self.schema,
                q,
                ctx,
                dialect(tx.kind()),
                self.lists,
            ))
            .map_err(ListError::Plan)?;
        let rows = run(tx, &plan, "count_sql").await?;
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

    /// Refuses a list of `model` to a caller the tenant does not admit.
    fn admit(&self, ctx: &AccessContext, model: &str) -> Result<(), ListError> {
        match self.per_tenant(Some(model)) && !ctx.admitted(&self.schema) {
            true => Err(ListError::Outsider),
            false => Ok(()),
        }
    }

    /// Whether a request about `model` (any model, for none) runs inside a
    /// tenant: its records are kept per tenant, or it is a tenant. An app
    /// with no tenant has no such model.
    pub fn per_tenant(&self, model: Option<&str>) -> bool {
        match model {
            Some(m) => self
                .schema
                .models
                .get(m)
                .is_some_and(|m| m.scope != proton_core::schema::Scope::Global),
            None => self.schema.tenant.is_some(),
        }
    }

    /// The model whose records are Atom's tenants: the one the app marks
    /// `@tenant`, such as `Tenant` or `Workspace`.
    pub fn tenant_model(&self) -> Option<&str> {
        self.schema.tenant.as_deref()
    }

    /// The records of `q.model` the caller in `ctx` may read, as a plan for
    /// the database Atom runs on.
    pub fn list_plan(
        &self,
        q: &ListQuery,
        ctx: &AccessContext,
        db: DatabaseKind,
    ) -> Result<Plan, String> {
        contract::list_plan_using(&self.schema, q, ctx, dialect(db), self.lists)
    }
}

/// `q` for record `id` alone.
fn only(id: uuid::Uuid, q: ListQuery) -> ListQuery {
    ListQuery {
        filters: vec![Filter {
            field: "id".into(),
            op: Op::Eq,
            value: Some(Value::Text(id.to_string())),
            values: Vec::new(),
            filters: Vec::new(),
        }],
        limit: Some(1),
        ..q
    }
}

/// A group of a summary, from its columns `by.status`, `count`, `sum.price`,
/// and `avg.price` with `of.price`, how many values that adds up.
fn group(row: serde_json::Map<String, serde_json::Value>) -> serde_json::Value {
    use serde_json::{json, Value as J};
    let mut out = json!({ "by": {} });
    for (name, v) in &row {
        out[name.as_str()] = match name.split_once('.') {
            None => v.clone(),
            Some(("of", _)) => continue,
            Some((what, field)) => {
                out[what][field] = match what {
                    "avg" => {
                        let of = row.get(&format!("of.{field}")).and_then(J::as_f64);
                        let average = v.as_f64().zip(of).map(|(sum, of)| sum / of);
                        json!(average)
                    }
                    _ => v.clone(),
                };
                continue;
            }
        };
    }
    out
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

/// The caller's access context in `tenant`, read from Atom's database.
pub(crate) async fn context(
    tx: &mut DbTransaction<'_>,
    schema: &Schema,
    who: Who,
    tenant: Option<uuid::Uuid>,
) -> Result<AccessContext, ListError> {
    let timer = AppTimer::start(tx.kind(), "context");
    timer.finish(match tx {
        DbTransaction::Postgres(conn) => postgres::context(conn, schema, who, tenant).await,
        DbTransaction::Sqlite(conn, _) => sqlite::context(conn, schema, who, tenant).await,
    })
}

/// The caller's access context in each of `tenants` (`None`: outside any)
/// where it is allowed anything, as [`context`] says, in one query.
pub(crate) async fn contexts(
    tx: &mut DbTransaction<'_>,
    schema: &Schema,
    who: Who,
    tenants: &[Option<uuid::Uuid>],
) -> Result<Vec<AccessContext>, ListError> {
    let timer = AppTimer::start(tx.kind(), "contexts");
    timer.finish(match tx {
        DbTransaction::Postgres(conn) => postgres::contexts(conn, schema, who, tenants).await,
        DbTransaction::Sqlite(conn, _) => sqlite::contexts(conn, schema, who, tenants).await,
    })
}

/// Execute the plan on the same snapshot used to resolve its context.
pub(crate) async fn run(
    tx: &mut DbTransaction<'_>,
    plan: &Plan,
    stage: &'static str,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, ListError> {
    let timer = AppTimer::start(tx.kind(), stage);
    timer.finish(match tx {
        DbTransaction::Postgres(conn) => postgres::run(&mut **conn, plan).await,
        DbTransaction::Sqlite(conn, _) => sqlite::run(&mut **conn, plan).await,
    })
}

/// Run a write plan in an open transaction; the ids it returns.
pub(crate) async fn run_returning_id(
    tx: &mut DbTransaction<'_>,
    plan: &Plan,
) -> Result<Vec<uuid::Uuid>, ListError> {
    let timer = AppTimer::start(tx.kind(), "create_sql");
    timer.finish(match tx {
        DbTransaction::Postgres(tx) => postgres::run_returning_id(&mut **tx, plan).await,
        DbTransaction::Sqlite(tx, _) => sqlite::run_returning_id(&mut **tx, plan).await,
    })
}

/// Proton's SQL dialect for the database Atom runs on.
pub fn dialect(db: DatabaseKind) -> Dialect {
    match db {
        DatabaseKind::Postgres => Dialect::Postgres,
        DatabaseKind::Sqlite => Dialect::Sqlite,
    }
}

#[cfg(test)]
mod tests {
    use proton_core::contract::Caller;
    use proton_core::list::Value;

    use super::*;

    fn app() -> App {
        App::atom().expect("Atom's project compiles")
    }

    #[test]
    fn lists_start_from_what_the_caller_holds_unless_told_plain() {
        assert_eq!(lists(None), Strategy::Candidates);
        assert_eq!(lists(Some("candidates")), Strategy::Candidates);
        assert_eq!(lists(Some("")), Strategy::Candidates);
        assert_eq!(lists(Some("plain")), Strategy::Plain);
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
            clock: Default::default(),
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

    #[tokio::test]
    async fn sqlite_starts_on_the_apps_tables_with_the_platform_rows() {
        let cfg = atom_core::config::DbPoolConfig::default();
        let db = Database::connect("sqlite::memory:", &cfg).await.unwrap();
        migrate(&db).await.expect("migrate SQLite");
        let Database::Sqlite(lite) = &db else {
            unreachable!("a sqlite: URL opens SQLite");
        };
        // The admin is a caller of the app, read through `entities`.
        let admins: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM entities e JOIN human h ON h.id = e.id WHERE e.name = 'admin'",
        )
        .fetch_one(&lite.pool)
        .await
        .unwrap();
        assert_eq!(admins, 1);
        // Finding callers, and checking one, uses their tables' indexes.
        for lookup in [
            "SELECT id FROM entities WHERE name = ?1 AND deleted_at IS NULL".to_string(),
            "SELECT e.id FROM sessions s JOIN entities e ON e.id = s.entity_id WHERE s.id = ?1"
                .to_string(),
            sqlite::caller_sql("(SELECT ?2 AS tenant) a"),
        ] {
            let plan: Vec<(i64, i64, i64, String)> =
                sqlx::query_as(&format!("EXPLAIN QUERY PLAN {lookup}"))
                    .fetch_all(&lite.pool)
                    .await
                    .unwrap();
            let steps: Vec<String> = plan.into_iter().map(|p| p.3).collect();
            assert!(
                steps.iter().any(|s| s.starts_with("SEARCH k ")),
                "{steps:?}"
            );
            assert!(!steps.iter().any(|s| s.starts_with("SCAN k")), "{steps:?}");
        }
        // A caller written through the view lands in its kind's table.
        let id = uuid::Uuid::new_v4();
        sqlx::query("INSERT INTO entities (id, kind, name) VALUES (?1, 'device', 'press')")
            .bind(id)
            .execute(&lite.pool)
            .await
            .unwrap();
        let (kind, revision): (String, i64) =
            sqlx::query_as("SELECT kind, revision FROM entities WHERE id = ?1")
                .bind(id)
                .fetch_one(&lite.pool)
                .await
                .unwrap();
        assert_eq!((kind.as_str(), revision), ("device", 1));
        sqlx::query("UPDATE entities SET name = 'press-1' WHERE id = ?1")
            .bind(id)
            .execute(&lite.pool)
            .await
            .unwrap();
        let revision: i64 = sqlx::query_scalar("SELECT revision FROM device WHERE id = ?1")
            .bind(id)
            .fetch_one(&lite.pool)
            .await
            .unwrap();
        assert_eq!(revision, 2, "a write counts in the caller's revision");
        sqlx::query("DELETE FROM entities WHERE id = ?1")
            .bind(id)
            .execute(&lite.pool)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM principals WHERE id = ?1")
            .bind(id)
            .fetch_one(&lite.pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_project_that_does_not_compile_is_refused() {
        let empty = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(matches!(App::load(&empty), Err(LoadError::Invalid(_))));
        // An app with no tenant model.
        let global = std::env::temp_dir().join(format!("atom-app-global-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&global);
        std::fs::create_dir_all(global.join("schema")).unwrap();
        std::fs::write(
            global.join("schema/app.cedarschema"),
            "entity Note { owner: Human, body: String };",
        )
        .unwrap();
        match App::load(&global) {
            Err(LoadError::Invalid(d)) => assert_eq!(d[0].code, "P0176", "{d:?}"),
            other => panic!("an app with no tenant loaded: {:?}", other.map(|_| ())),
        }
        let _ = std::fs::remove_dir_all(&global);
    }

    #[test]
    fn atom_starts_only_on_migrations_that_give_the_model() {
        for db in [DatabaseKind::Postgres, DatabaseKind::Sqlite] {
            app().check_migrations(db).expect("the default app");
            let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/proton-app");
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

    /// What a delete takes with it, found before the database deletes it, so
    /// that the grants on those records go as well.
    #[tokio::test]
    async fn a_delete_finds_what_goes_with_the_record() {
        let dir = std::env::temp_dir().join(format!("atom-app-cascade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        let (schema, policies) = (ATOM_PROJECT[0].1, ATOM_PROJECT[1].1);
        let app_models = r#"
entity Note in [Tenant] { tenant: Tenant, title: String };
entity Tag in [Tenant] { tenant: Tenant, @on_delete("cascade") note: Note, name: String };
entity Mark in [Tenant] { tenant: Tenant, @on_delete("cascade") tag: Tag };
entity Pin in [Tenant] { tenant: Tenant, note?: Note };
"#;
        std::fs::write(
            dir.join("schema/atom.cedarschema"),
            format!("{schema}\n{app_models}"),
        )
        .unwrap();
        std::fs::write(dir.join("schema/atom.cedar"), policies).unwrap();
        let app = App::load(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let cfg = atom_core::config::DbPoolConfig::default();
        let db = Database::connect("sqlite::memory:", &cfg).await.unwrap();
        let Database::Sqlite(lite) = &db else {
            unreachable!("a sqlite: URL opens SQLite");
        };
        let ddl = proton_core::sql::ddl(app.schema(), proton_core::sql::Dialect::Sqlite);
        sqlx::raw_sql(&ddl).execute(&lite.pool).await.unwrap();
        let [tenant, note, tag, mark, other] = [(); 5].map(|_| uuid::Uuid::new_v4());
        for (sql, ids) in [
            (
                "INSERT INTO tenants (id, name) VALUES (?1, 't')",
                vec![tenant],
            ),
            (
                "INSERT INTO note (id, tenant_id, title) VALUES (?1, ?2, 'n')",
                vec![note, tenant],
            ),
            (
                "INSERT INTO tag (id, tenant_id, note_id, name) VALUES (?1, ?2, ?3, 'a')",
                vec![tag, tenant, note],
            ),
            (
                "INSERT INTO mark (id, tenant_id, tag_id) VALUES (?1, ?2, ?3)",
                vec![mark, tenant, tag],
            ),
            (
                "INSERT INTO pin (id, tenant_id) VALUES (?1, ?2)",
                vec![other, tenant],
            ),
        ] {
            let mut q = sqlx::query(sql);
            for id in ids {
                q = q.bind(id);
            }
            q.execute(&lite.pool).await.unwrap();
        }

        let mut tx = db.write_snapshot().await.unwrap();
        let mut gone = app.cascaded(&mut tx, "Note", note).await.unwrap();
        gone.sort();
        assert_eq!(gone, [("Mark".to_string(), mark), ("Tag".to_string(), tag)]);
        drop(tx);
        // And the database deletes just those with the note.
        sqlx::query("DELETE FROM note WHERE id = ?1")
            .bind(note)
            .execute(&lite.pool)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM tag) + (SELECT count(*) FROM mark) + (SELECT count(*) FROM pin)")
            .fetch_one(&lite.pool)
            .await
            .unwrap();
        assert_eq!(left, 1);
    }
}

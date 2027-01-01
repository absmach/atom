use std::time::Duration;

use sqlx::{
    migrate::MigrateError,
    pool::PoolConnection,
    postgres::{PgConnectOptions, PgPoolOptions},
    Acquire, PgPool, Postgres, Sqlite, Transaction,
};
use tokio::sync::OwnedSemaphorePermit;
use tracing::Instrument as _;

use crate::config::DbPoolConfig;

mod codecs;
mod connection;
#[macro_use]
mod dispatch;
pub mod native;
pub mod sqlite;
mod sqlite_functions;
#[doc(hidden)]
pub mod testing;

pub use codecs::{sqlite_timestamp, At, TextList, TextListOf, UuidList};
pub use connection::{ConnectionRef, DbExecutor, IntoTarget, Target};
pub use dispatch::{on_db, on_pool, on_tx};
pub use sqlite::SqliteDb;

/// Identifies which storage backend a [`Database`] is backed by. `DATABASE_URL`'s
/// scheme selects this at startup (see [`classify_url`]); every backend-specific
/// pool/transaction type stays behind the [`Database`]/[`DbTransaction`] façade so
/// domain and transport code never names a concrete SQLx backend type directly.
///
/// Both backends are first-class: PostgreSQL for multi-replica and high-write
/// deployments, SQLite for a single local process (see
/// `product-docs/development/database-backends/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseKind {
    Postgres,
    Sqlite,
}

impl DatabaseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DatabaseKind::Postgres => "postgres",
            DatabaseKind::Sqlite => "sqlite",
        }
    }
}

impl std::fmt::Display for DatabaseKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classifies a `DATABASE_URL` by scheme without connecting, so an unsupported
/// scheme fails startup before any pool/migration work rather than deep inside
/// connection setup.
pub fn classify_url(url: &str) -> anyhow::Result<DatabaseKind> {
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        Ok(DatabaseKind::Postgres)
    } else if url.starts_with("sqlite://") || url == "sqlite::memory:" {
        Ok(DatabaseKind::Sqlite)
    } else {
        anyhow::bail!(
            "unsupported DATABASE_URL scheme; expected postgres://, postgresql://, \
             sqlite://<path>, or sqlite::memory:"
        )
    }
}

pub fn pool_options(cfg: &DbPoolConfig) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(cfg.max_connections)
        .min_connections(cfg.min_connections)
        .acquire_timeout(Duration::from_secs(cfg.acquire_timeout_secs))
        .idle_timeout(Duration::from_secs(cfg.idle_timeout_secs))
        .max_lifetime(Duration::from_secs(cfg.max_lifetime_secs))
}

/// Begins a read, and stops each statement in it after `atom.read_timeout`,
/// which [`connect_options`] sets, unless the server has a limit of its own.
/// Migrations and background work begin elsewhere, and have none.
const READ: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; \
     SELECT set_config('statement_timeout', current_setting('atom.read_timeout', true), true) \
     WHERE current_setting('statement_timeout') = '0'";

/// How to open each of Atom's PostgreSQL connections: `url`, with the limit
/// of its reads, and with JIT off unless `cfg` leaves it to the server (see
/// [`DbPoolConfig::jit`]). The settings ride in the connection's startup
/// message: no extra round trip.
pub fn connect_options(url: &str, cfg: &DbPoolConfig) -> anyhow::Result<PgConnectOptions> {
    // The longest PostgreSQL takes: 24 days, in milliseconds.
    let limit = format!("{}s", cfg.read_timeout_secs.min(i32::MAX as u64 / 1000));
    let options = (url.parse::<PgConnectOptions>()?).options([("atom.read_timeout", limit)]);
    Ok(match cfg.jit {
        true => options,
        false => options.options([("jit", "off")]),
    })
}

pub async fn create_pool(url: &str, cfg: &DbPoolConfig) -> anyhow::Result<PgPool> {
    let connect_options = connect_options(url, cfg)?;
    let pool = tokio::time::timeout(
        Duration::from_secs(cfg.connect_timeout_secs),
        pool_options(cfg).connect_with(connect_options),
    )
    .await
    .map_err(|_| anyhow::anyhow!("database connect timed out"))??;
    Ok(pool)
}

/// Begins a transaction whether or not the caller goes on waiting for it.
///
/// SQLx counts a transaction only once the database has answered `BEGIN`
/// and, on SQLite, once it has looked at the connection again after a
/// `BEGIN` of the caller's own. When the caller is dropped before that, as
/// with a client that hangs up, it does not roll back, and the pool hands
/// the open transaction to the next caller, whose writes then fail or are
/// lost; on SQLite it also keeps the one writer's place. A task of its own
/// always gets that far; if nobody takes the transaction it is dropped,
/// which ends it.
async fn begin_on<DB: sqlx::Database>(
    pool: &sqlx::Pool<DB>,
    statement: &'static str,
) -> Result<Transaction<'static, DB>, sqlx::Error> {
    let conn = pool.acquire().await?;
    tokio::spawn(Transaction::begin(conn, Some(statement.into())).in_current_span())
        .await
        .map_err(|e| sqlx::Error::Io(std::io::Error::other(e)))?
}

/// A sanitized, log-safe summary of where a [`Database`] is connected — host,
/// port, and database name, never credentials. Startup logging uses this
/// instead of the raw `DATABASE_URL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseLocation {
    pub kind: DatabaseKind,
    pub host: String,
    pub port: Option<u16>,
    pub database: String,
}

impl std::fmt::Display for DatabaseLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.kind == DatabaseKind::Sqlite {
            return write!(f, "sqlite:{}", self.host);
        }
        match self.port {
            Some(port) => write!(
                f,
                "{}://{}:{}/{}",
                self.kind, self.host, port, self.database
            ),
            None => write!(f, "{}://{}/{}", self.kind, self.host, self.database),
        }
    }
}

/// Re-parses `url` for logging only — `Database` itself never retains the raw
/// URL string once connected, so this is the one place startup recovers a
/// display form of it.
pub fn location(url: &str) -> anyhow::Result<DatabaseLocation> {
    match classify_url(url)? {
        DatabaseKind::Postgres => {
            let opts: PgConnectOptions = url.parse()?;
            Ok(DatabaseLocation {
                kind: DatabaseKind::Postgres,
                host: opts.get_host().to_string(),
                port: Some(opts.get_port()),
                database: opts.get_database().unwrap_or_default().to_string(),
            })
        }
        DatabaseKind::Sqlite => {
            // Category only: a file path is not an operator-safe log field.
            let category = match sqlite::parse_location(url)? {
                sqlite::SqliteLocation::File(_) => "file",
                sqlite::SqliteLocation::Memory => "memory",
            };
            Ok(DatabaseLocation {
                kind: DatabaseKind::Sqlite,
                host: category.to_string(),
                port: None,
                database: String::new(),
            })
        }
    }
}

/// Backend-neutral database handle: owns the connection pool, dispatches
/// migrations, and mints transactions. Cheaply cloneable (the pool clones its
/// handle, not its connections), so it lives on [`crate::state::AppState`].
///
/// Domain and transport code should hold this (or [`DbTransaction`]) rather
/// than a concrete SQLx pool/connection type — see
/// `product-docs/development/database-backends/REPOSITORY-PATTERN.md`.
#[derive(Clone)]
pub enum Database {
    Postgres(PgPool),
    Sqlite(SqliteDb),
}

impl Database {
    /// Classifies `url`, then connects and returns the pool wrapped in this
    /// façade. Fails before any listener serves on an unsupported scheme or a
    /// connection/timeout error.
    /// A Postgres handle for tests that must never reach a database: it
    /// connects lazily to a closed loopback port, so the first query fails at
    /// once instead of finding a real local database.
    pub fn unreachable_for_tests() -> Self {
        let pool = PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(10))
            .connect_lazy_with(
                PgConnectOptions::new()
                    .host("127.0.0.1")
                    .port(9)
                    .username("atom")
                    .password("atom")
                    .database("atom_test"),
            );
        Database::Postgres(pool)
    }

    pub async fn connect(url: &str, cfg: &DbPoolConfig) -> anyhow::Result<Self> {
        match classify_url(url)? {
            DatabaseKind::Postgres => Ok(Database::Postgres(create_pool(url, cfg).await?)),
            DatabaseKind::Sqlite => Ok(Database::Sqlite(sqlite::connect(url, cfg).await?)),
        }
    }

    pub fn kind(&self) -> DatabaseKind {
        match self {
            Database::Postgres(_) => DatabaseKind::Postgres,
            Database::Sqlite(_) => DatabaseKind::Sqlite,
        }
    }

    /// Applies the migration set belonging to this backend.
    pub async fn run_migrations(&self) -> Result<(), MigrateError> {
        match self {
            Database::Postgres(pool) => sqlx::migrate!("../../migrations").run(pool).await,
            Database::Sqlite(db) => {
                sqlx::migrate!("../../migrations/sqlite")
                    .run(&db.pool)
                    .await
            }
        }
    }

    /// Closes the underlying pool, waiting for checked-out connections to be
    /// returned. Called once during runtime drain, after every server and
    /// worker has stopped.
    pub async fn close(&self) {
        match self {
            Database::Postgres(pool) => pool.close().await,
            Database::Sqlite(db) => db.pool.close().await,
        }
    }

    /// True once [`Database::close`] has run to completion.
    pub fn is_closed(&self) -> bool {
        match self {
            Database::Postgres(pool) => pool.is_closed(),
            Database::Sqlite(db) => db.pool.is_closed(),
        }
    }

    /// Opens a new top-level transaction. SQLite transactions begin
    /// `IMMEDIATE`, taking the single write reservation up front so a
    /// read-then-write transaction can never deadlock against another writer,
    /// and one after another in the order they asked.
    /// Nested (savepoint) transactions are opened from an existing
    /// [`DbTransaction`] via [`DbTransaction::begin`].
    pub async fn begin(&self) -> Result<DbTransaction<'static>, sqlx::Error> {
        match self {
            Database::Postgres(pool) => begin_on(pool, "BEGIN").await.map(DbTransaction::Postgres),
            Database::Sqlite(db) => {
                // Before a connection, which readers need while this waits.
                let turn = db.turn().await?;
                let tx = begin_on(&db.pool, "BEGIN IMMEDIATE").await?;
                Ok(DbTransaction::Sqlite(tx, Some(turn)))
            }
        }
    }

    /// Keep authorization inputs and data on the same snapshot. SQLite
    /// readers start deferred so they do not reserve the writer slot.
    pub async fn read_snapshot(&self) -> Result<DbTransaction<'static>, sqlx::Error> {
        let timer = crate::metrics::AppTimer::start(self.kind(), "read_snapshot");
        timer.finish(match self {
            Database::Postgres(pool) => begin_on(pool, READ).await.map(DbTransaction::Postgres),
            Database::Sqlite(db) => {
                (begin_on(&db.pool, "BEGIN").await).map(|tx| DbTransaction::Sqlite(tx, None))
            }
        })
    }

    /// Snapshot for an authorized mutation, including its outbox insert.
    /// PostgreSQL undoes it when another write changed the same rows first
    /// (SQLSTATE 40001, [`crate::error::is_write_conflict`]).
    pub async fn write_snapshot(&self) -> Result<DbTransaction<'static>, sqlx::Error> {
        let timer = crate::metrics::AppTimer::start(self.kind(), "write_snapshot");
        timer.finish(match self {
            Database::Postgres(pool) => begin_on(pool, "BEGIN ISOLATION LEVEL REPEATABLE READ")
                .await
                .map(DbTransaction::Postgres),
            Database::Sqlite(_) => self.begin().await,
        })
    }

    /// A pooled connection outside any transaction, for read-only validation
    /// that must not open a write transaction.
    pub async fn acquire(&self) -> Result<DbConn, sqlx::Error> {
        match self {
            Database::Postgres(pool) => Ok(DbConn::Postgres(pool.acquire().await?)),
            Database::Sqlite(db) => Ok(DbConn::Sqlite(db.pool.acquire().await?)),
        }
    }

    /// The concrete Postgres pool, for test code exercising
    /// PostgreSQL-specific behavior (lock waits, advisory locks). Panics on
    /// SQLite — gate such tests on [`crate::db::testing::is_sqlite`].
    pub fn as_postgres(&self) -> &PgPool {
        match self {
            Database::Postgres(pool) => pool,
            Database::Sqlite(_) => panic!("as_postgres() called on a SQLite database"),
        }
    }

    /// A second handle over the same database whose connections cannot
    /// write, whatever is asked of them: the database itself refuses. An
    /// in-memory SQLite database has one connection and no second handle.
    pub async fn read_only(&self, cfg: &DbPoolConfig) -> anyhow::Result<Database> {
        /// Few people view at a time.
        const CONNECTIONS: u32 = 4;
        match self {
            Database::Postgres(pool) => {
                let options = (*pool.connect_options()).clone();
                let options = options.options([("default_transaction_read_only", "on")]);
                let pool = pool_options(cfg).min_connections(0);
                Ok(Database::Postgres(
                    (pool.max_connections(CONNECTIONS)).connect_lazy_with(options),
                ))
            }
            Database::Sqlite(db) => Ok(Database::Sqlite(db.read_only(CONNECTIONS, cfg).await?)),
        }
    }

    /// A second handle over the same database whose pool is capped at
    /// `max_connections`. Tests use `1` to prove a code path never borrows a
    /// second connection while it holds one.
    pub async fn with_max_connections(
        &self,
        max_connections: u32,
        cfg: &DbPoolConfig,
    ) -> anyhow::Result<Database> {
        match self {
            Database::Postgres(pool) => {
                let options = (*pool.connect_options()).clone();
                let limited = pool_options(cfg)
                    .max_connections(max_connections)
                    .min_connections(0)
                    .connect_with(options)
                    .await?;
                Ok(Database::Postgres(limited))
            }
            Database::Sqlite(db) => Ok(Database::Sqlite(
                db.with_max_connections(max_connections, cfg).await?,
            )),
        }
    }

    /// The pool's connection ceiling as actually applied (SQLite sizes its own
    /// pool, so this can differ from the configured value).
    pub fn max_connections(&self) -> u32 {
        match self {
            Database::Postgres(pool) => pool.options().get_max_connections(),
            Database::Sqlite(db) => db.pool.options().get_max_connections(),
        }
    }

    /// Open connections in the pool (for health and metrics).
    pub fn size(&self) -> u32 {
        match self {
            Database::Postgres(pool) => pool.size(),
            Database::Sqlite(db) => db.pool.size(),
        }
    }

    /// Idle connections in the pool (for health and metrics).
    pub fn num_idle(&self) -> usize {
        match self {
            Database::Postgres(pool) => pool.num_idle(),
            Database::Sqlite(db) => db.pool.num_idle(),
        }
    }
}

/// A pooled connection acquired outside a transaction.
pub enum DbConn {
    Postgres(PoolConnection<Postgres>),
    Sqlite(PoolConnection<Sqlite>),
}

impl From<PgPool> for Database {
    fn from(pool: PgPool) -> Self {
        Database::Postgres(pool)
    }
}

/// A backend-neutral open transaction. Wraps exactly one backend transaction
/// and forwards commit/rollback/nested-savepoint semantics to it.
///
/// `'c` is the borrow lifetime of the connection this transaction runs on:
/// `'static` for a top-level transaction opened from a pooled [`Database`], or
/// borrowed from the parent for a nested savepoint opened via [`Self::begin`].
pub enum DbTransaction<'c> {
    Postgres(Transaction<'c, Postgres>),
    /// With its turn to write, which ends after it.
    Sqlite(Transaction<'c, Sqlite>, Option<OwnedSemaphorePermit>),
}

impl<'c> DbTransaction<'c> {
    pub fn kind(&self) -> DatabaseKind {
        match self {
            DbTransaction::Postgres(_) => DatabaseKind::Postgres,
            DbTransaction::Sqlite(..) => DatabaseKind::Sqlite,
        }
    }

    /// Opens a nested savepoint transaction borrowing this one. PKI
    /// issuance's serial-collision retry uses this so a unique violation
    /// aborts only the inner savepoint, never the caller's outer transaction
    /// (see `certs::service`).
    pub async fn begin(&mut self) -> Result<DbTransaction<'_>, sqlx::Error> {
        match self {
            DbTransaction::Postgres(tx) => Ok(DbTransaction::Postgres(tx.begin().await?)),
            DbTransaction::Sqlite(tx, _) => Ok(DbTransaction::Sqlite(tx.begin().await?, None)),
        }
    }

    pub async fn commit(self) -> Result<(), sqlx::Error> {
        match self {
            DbTransaction::Postgres(tx) => tx.commit().await,
            DbTransaction::Sqlite(tx, _turn) => tx.commit().await,
        }
    }

    pub async fn rollback(self) -> Result<(), sqlx::Error> {
        match self {
            DbTransaction::Postgres(tx) => tx.rollback().await,
            DbTransaction::Sqlite(tx, _turn) => tx.rollback().await,
        }
    }

    /// Reborrow the caller-owned transaction for a nested storage operation.
    pub fn exec(&mut self) -> &mut Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jit_is_off_unless_left_to_the_server() {
        let url = "postgres://atom:atom@localhost/atom_test";
        let off = connect_options(url, &DbPoolConfig::default()).unwrap();
        assert_eq!(
            off.get_options(),
            Some("-c atom.read_timeout=30s -c jit=off")
        );
        let server = DbPoolConfig {
            jit: true,
            ..DbPoolConfig::default()
        };
        assert_eq!(
            connect_options(url, &server).unwrap().get_options(),
            Some("-c atom.read_timeout=30s")
        );
    }

    #[tokio::test]
    async fn pool_options_accept_configured_values() {
        let cfg = DbPoolConfig {
            max_connections: 12,
            min_connections: 2,
            acquire_timeout_secs: 3,
            connect_timeout_secs: 4,
            idle_timeout_secs: 5,
            max_lifetime_secs: 6,
            jit: false,
            read_timeout_secs: 7,
        };

        let pool = pool_options(&cfg)
            .connect_lazy("postgres://atom:atom@localhost/atom_test")
            .expect("lazy pool");

        assert_eq!(pool.options().get_max_connections(), 12);
        assert_eq!(pool.options().get_min_connections(), 2);
    }

    #[test]
    fn classify_url_accepts_postgres_schemes() {
        assert_eq!(
            classify_url("postgres://u:p@host/db").unwrap(),
            DatabaseKind::Postgres
        );
        assert_eq!(
            classify_url("postgresql://u:p@host/db").unwrap(),
            DatabaseKind::Postgres
        );
    }

    #[test]
    fn classify_url_accepts_sqlite_and_rejects_unknown_schemes() {
        assert_eq!(
            classify_url("sqlite://local.db").unwrap(),
            DatabaseKind::Sqlite
        );
        assert_eq!(
            classify_url("sqlite::memory:").unwrap(),
            DatabaseKind::Sqlite
        );
        assert!(classify_url("mysql://u:p@host/db").is_err());
        assert!(classify_url("not a url").is_err());
    }

    #[test]
    fn location_never_exposes_credentials() {
        let loc = location("postgres://user:hunter2@db.internal:6543/atom").unwrap();
        assert_eq!(loc.host, "db.internal");
        assert_eq!(loc.port, Some(6543));
        assert_eq!(loc.database, "atom");
        let rendered = loc.to_string();
        assert!(!rendered.contains("hunter2"));
        assert!(!rendered.contains("user"));
    }
}

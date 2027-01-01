//! SQLite runtime policy: connection options, durability settings, pool sizing
//! and the single-owner lock. The behaviour here is the product contract in
//! `product-docs/development/database-backends/RFC.md` ("SQLite concurrency and
//! canonical behavior") — none of it is operator-selectable in this release.

use std::{
    ffi::{c_int, c_void},
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use libsqlite3_sys as ffi;
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqliteConnection, SqlitePool,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::DbPoolConfig;

/// How long a write waits for others. Beyond this a request fails closed
/// as "service unavailable" rather than waiting indefinitely.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// File-backed pools default to a small reader set; SQLite has one writer, so a
/// large pool only adds contention.
const DEFAULT_FILE_POOL: u32 = 5;

/// Where a `sqlite:` URL points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteLocation {
    File(PathBuf),
    Memory,
}

/// Parses the two supported forms: `sqlite://<path>` and `sqlite::memory:`.
pub fn parse_location(url: &str) -> anyhow::Result<SqliteLocation> {
    if url == "sqlite::memory:" || url == "sqlite://:memory:" {
        return Ok(SqliteLocation::Memory);
    }
    let Some(path) = url.strip_prefix("sqlite://") else {
        anyhow::bail!("unsupported SQLite DATABASE_URL; use sqlite://<path> or sqlite::memory:");
    };
    if path.is_empty() {
        anyhow::bail!("DATABASE_URL sqlite:// requires a database file path");
    }
    if path.contains('?') {
        anyhow::bail!(
            "DATABASE_URL sqlite:// does not accept query parameters; durability settings are fixed"
        );
    }
    Ok(SqliteLocation::File(PathBuf::from(path)))
}

/// Holds an exclusive advisory lock on a sibling file for the life of the
/// process, so two Atom processes cannot own one database. Network or shared
/// storage is unsupported even where the filesystem appears to honour this.
#[derive(Debug)]
pub struct SingleOwnerLock {
    _file: File,
}

impl SingleOwnerLock {
    pub fn acquire(db_path: &Path) -> anyhow::Result<Self> {
        let mut lock_path = db_path.as_os_str().to_owned();
        lock_path.push(".atom-lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| anyhow::anyhow!("cannot open SQLite lock file: {e}"))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(
                "another Atom process already owns this SQLite database; \
                 stop it or use a different file"
            ),
            Err(std::fs::TryLockError::Error(e)) => {
                anyhow::bail!("cannot lock SQLite database ownership file: {e}")
            }
        }
    }
}

/// A SQLite pool plus the ownership lock that must outlive it.
#[derive(Clone)]
pub struct SqliteDb {
    pub pool: SqlitePool,
    pub location: SqliteLocation,
    /// Write transactions take turns here. Only this process has the file.
    turn: Arc<Semaphore>,
    _lock: Option<Arc<SingleOwnerLock>>,
}

pub async fn connect(url: &str, cfg: &DbPoolConfig) -> anyhow::Result<SqliteDb> {
    let location = parse_location(url)?;

    let (options, lock, max_connections) = match &location {
        SqliteLocation::Memory => (
            SqliteConnectOptions::new()
                .in_memory(true)
                .shared_cache(false),
            None,
            1,
        ),
        SqliteLocation::File(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                if !parent.is_dir() {
                    anyhow::bail!(
                        "SQLite database directory {} does not exist; create it first",
                        parent.display()
                    );
                }
            }
            let lock = SingleOwnerLock::acquire(path)?;
            (
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal),
                Some(Arc::new(lock)),
                file_pool_size(cfg),
            )
        }
    };

    let pool = open_pool(options, &location, max_connections, cfg).await?;

    Ok(SqliteDb {
        pool,
        location,
        turn: Arc::new(Semaphore::new(1)),
        _lock: lock,
    })
}

impl SqliteDb {
    /// The turn to write, in the order it was asked for.
    pub(super) async fn turn(&self) -> Result<OwnedSemaphorePermit, sqlx::Error> {
        tokio::time::timeout(BUSY_TIMEOUT, self.turn.clone().acquire_owned())
            .await
            .map_err(|_| sqlx::Error::PoolTimedOut)?
            .map_err(|_| sqlx::Error::PoolClosed)
    }

    /// A second pool over the same file whose connections cannot write.
    pub async fn read_only(&self, connections: u32, cfg: &DbPoolConfig) -> anyhow::Result<Self> {
        if self.location == SqliteLocation::Memory {
            anyhow::bail!("an in-memory SQLite database has no second handle");
        }
        let options = (*self.pool.connect_options()).clone();
        let options = options.pragma("query_only", "ON");
        Ok(SqliteDb {
            pool: open_pool(options, &self.location, connections, cfg).await?,
            location: self.location.clone(),
            turn: self.turn.clone(),
            _lock: self._lock.clone(),
        })
    }

    /// A second pool over the same database with its own connection limit,
    /// sharing this handle's ownership lock. Tests use it to prove a code path
    /// never needs a second connection while it holds one.
    pub async fn with_max_connections(
        &self,
        max_connections: u32,
        cfg: &DbPoolConfig,
    ) -> anyhow::Result<SqliteDb> {
        let options = (*self.pool.connect_options()).clone();
        let pool = open_pool(options, &self.location, max_connections, cfg).await?;
        Ok(SqliteDb {
            pool,
            location: self.location.clone(),
            turn: self.turn.clone(),
            _lock: self._lock.clone(),
        })
    }
}

/// Has a write that finds another one under way look again each millisecond,
/// for [`BUSY_TIMEOUT`]. SQLite's own wait soon looks only ten times a second:
/// while others write one after another, it can miss each pause between them.
async fn wait_steadily(conn: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    unsafe extern "C" fn again(_: *mut c_void, tries: c_int) -> c_int {
        if tries as u128 >= BUSY_TIMEOUT.as_millis() {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(1));
        1
    }
    let mut handle = conn.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr();
    // SAFETY: the connection is open and locked, and `again` takes no data. It
    // runs on the connection's own thread, which SQLx lets block.
    match unsafe { ffi::sqlite3_busy_handler(db, Some(again), std::ptr::null_mut()) } {
        ffi::SQLITE_OK => Ok(()),
        code => Err(sqlx::Error::Protocol(format!(
            "sqlite3_busy_handler: {code}"
        ))),
    }
}

async fn open_pool(
    options: SqliteConnectOptions,
    location: &SqliteLocation,
    max_connections: u32,
    cfg: &DbPoolConfig,
) -> anyhow::Result<SqlitePool> {
    let options = options
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Full)
        .pragma("recursive_triggers", "ON");

    let mut pool_options = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(cfg.acquire_timeout_secs))
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                super::sqlite_functions::register(conn).await?;
                wait_steadily(conn).await
            })
        });
    if *location == SqliteLocation::Memory {
        // An in-memory database lives and dies with its only connection.
        pool_options = pool_options
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None);
    }

    tokio::time::timeout(
        Duration::from_secs(cfg.connect_timeout_secs),
        pool_options.connect_with(options),
    )
    .await
    .map_err(|_| anyhow::anyhow!("database connect timed out"))?
    .map_err(Into::into)
}

/// The configured pool size when the operator set one, else the SQLite default.
fn file_pool_size(cfg: &DbPoolConfig) -> u32 {
    if std::env::var_os("ATOM_DB_MAX_CONNECTIONS").is_some() {
        cfg.max_connections.max(1)
    } else {
        DEFAULT_FILE_POOL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_supported_locations() {
        assert_eq!(
            parse_location("sqlite::memory:").unwrap(),
            SqliteLocation::Memory
        );
        assert_eq!(
            parse_location("sqlite:///var/lib/atom/atom.db").unwrap(),
            SqliteLocation::File(PathBuf::from("/var/lib/atom/atom.db"))
        );
        assert_eq!(
            parse_location("sqlite://data/atom.db").unwrap(),
            SqliteLocation::File(PathBuf::from("data/atom.db"))
        );
    }

    /// `.cargo/config.toml` says why.
    #[tokio::test]
    async fn sqlite_is_built_without_what_slows_it_down() {
        let db = connect("sqlite::memory:", &DbPoolConfig::default())
            .await
            .unwrap();
        for option in ["ENABLE_MEMORY_MANAGEMENT", "ENABLE_STAT4"] {
            let used = sqlx::query_scalar::<_, bool>("SELECT sqlite_compileoption_used(?1)");
            assert!(
                !used.bind(option).fetch_one(&db.pool).await.unwrap(),
                "{option}"
            );
        }
    }

    #[test]
    fn rejects_empty_paths_and_query_parameters() {
        assert!(parse_location("sqlite://").is_err());
        assert!(parse_location("sqlite://atom.db?mode=ro").is_err());
        assert!(parse_location("sqlite:atom.db").is_err());
    }

    #[test]
    fn a_second_owner_of_the_same_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("atom-lock-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("atom.db");
        let first = SingleOwnerLock::acquire(&db).expect("first owner");
        let second = SingleOwnerLock::acquire(&db);
        assert!(second.is_err());
        drop(first);
        assert!(SingleOwnerLock::acquire(&db).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}

//! SQLite runtime policy: connection options, durability settings, pool sizing
//! and the single-owner lock. The behaviour here is the product contract in
//! `product-docs/development/database-backends/RFC.md` ("SQLite concurrency and
//! canonical behavior") — none of it is operator-selectable in this release.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};

use crate::config::DbPoolConfig;

/// Busy timeout for a contended write lock. Beyond this a request fails closed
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

/// Metadata written into `<db_path>.atom-lock` by the active lock owner for
/// operator diagnostics during lock contention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockOwnerInfo {
    pub pid: u32,
    pub role: String,
    pub acquired_at: DateTime<Utc>,
}

/// Summary of an atomic SQLite backup created via `VACUUM INTO`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqliteBackupReport {
    pub path: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub migration_count: i64,
}

/// Summary of an isolated read-only SQLite backup verification pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqliteVerifyReport {
    pub path: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub integrity_ok: bool,
    pub foreign_keys_ok: bool,
    pub migration_count: i64,
    pub failed_migrations: i64,
    pub entity_count: i64,
    pub signing_key_count: i64,
    pub protected_object_count: i64,
}

/// Holds an exclusive advisory lock on a sibling file for the life of the
/// process, so two Atom processes cannot own one database. Network or shared
/// storage is unsupported even where the filesystem appears to honour this.
#[derive(Debug)]
pub struct SingleOwnerLock {
    _file: File,
    lock_path: PathBuf,
    lock_inode: Option<(u64, u64)>,
}

impl Drop for SingleOwnerLock {
    fn drop(&mut self) {
        let should_remove = match self.lock_inode {
            Some(expected) => match std::fs::symlink_metadata(&self.lock_path) {
                Ok(meta) => file_dev_ino(&meta) == Some(expected),
                Err(_) => false,
            },
            None => true,
        };
        if should_remove {
            let _ = std::fs::remove_file(&self.lock_path);
        }
    }
}

impl SingleOwnerLock {
    pub fn lock_path_for(db_path: &Path) -> PathBuf {
        let mut lock_path = db_path.as_os_str().to_owned();
        lock_path.push(".atom-lock");
        PathBuf::from(lock_path)
    }

    pub fn acquire(db_path: &Path) -> anyhow::Result<Self> {
        Self::acquire_with_wait(db_path, "atom", Duration::ZERO)
    }

    pub fn acquire_with_wait(db_path: &Path, role: &str, wait: Duration) -> anyhow::Result<Self> {
        Self::acquire_with_wait_hook(db_path, role, wait, |_| {})
    }

    fn acquire_with_wait_hook<F>(
        db_path: &Path,
        role: &str,
        wait: Duration,
        mut after_open_before_lock: F,
    ) -> anyhow::Result<Self>
    where
        F: FnMut(&Path),
    {
        let lock_path = Self::lock_path_for(db_path);
        let deadline = Instant::now() + wait;
        let mut unlink_retries = 0_u8;

        loop {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&lock_path)
                .map_err(|e| anyhow::anyhow!("cannot open SQLite lock file: {e}"))?;

            after_open_before_lock(&lock_path);

            match file.try_lock() {
                Ok(()) => {
                    // Guard against an unlink race where the previous owner
                    // removed `lock_path` between our `open()` and `try_lock()`.
                    let (path_matches, lock_inode) =
                        match (file.metadata(), std::fs::symlink_metadata(&lock_path)) {
                            (Ok(fd_meta), Ok(path_meta)) => {
                                (same_inode(&fd_meta, &path_meta), file_dev_ino(&fd_meta))
                            }
                            _ => (false, None),
                        };
                    if !path_matches {
                        if unlink_retries < 16 {
                            unlink_retries += 1;
                            drop(file);
                            continue;
                        }
                        anyhow::bail!("SQLite lock file changed repeatedly during acquisition");
                    }

                    let info = LockOwnerInfo {
                        pid: std::process::id(),
                        role: role.to_string(),
                        acquired_at: Utc::now(),
                    };
                    let payload = serde_json::to_vec(&info)?;
                    file.seek(SeekFrom::Start(0))
                        .map_err(|e| anyhow::anyhow!("cannot seek SQLite lock file: {e}"))?;
                    file.set_len(0)
                        .map_err(|e| anyhow::anyhow!("cannot update SQLite lock file: {e}"))?;
                    file.write_all(&payload)
                        .map_err(|e| anyhow::anyhow!("cannot write SQLite lock metadata: {e}"))?;
                    file.sync_data()
                        .map_err(|e| anyhow::anyhow!("cannot sync SQLite lock metadata: {e}"))?;

                    return Ok(Self {
                        _file: file,
                        lock_path,
                        lock_inode,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    let now = Instant::now();
                    if now >= deadline {
                        let owner_detail = read_lock_owner_info(&mut file)
                            .map(|info| {
                                format!(
                                    " (pid={}, role={}, acquired_at={})",
                                    info.pid,
                                    info.role,
                                    info.acquired_at.to_rfc3339()
                                )
                            })
                            .unwrap_or_default();
                        anyhow::bail!(
                            "another Atom process already owns this SQLite database{owner_detail}; \
                             stop it or use a different file"
                        );
                    }
                    drop(file);
                    let remaining = deadline.saturating_duration_since(now);
                    std::thread::sleep(Duration::from_millis(50).min(remaining));
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    anyhow::bail!("cannot lock SQLite database ownership file: {e}")
                }
            }
        }
    }
}

fn read_lock_owner_info(file: &mut File) -> Option<LockOwnerInfo> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut raw = Vec::new();
    std::io::Read::by_ref(file)
        .take(4096)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.is_empty() {
        return None;
    }
    serde_json::from_slice(&raw).ok()
}

#[cfg(unix)]
fn same_inode(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_inode(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    true
}

#[cfg(unix)]
fn file_dev_ino(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_dev_ino(_meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// A SQLite pool plus the ownership lock that must outlive it.
#[derive(Clone)]
pub struct SqliteDb {
    pub pool: SqlitePool,
    pub location: SqliteLocation,
    _lock: Option<Arc<SingleOwnerLock>>,
}

pub async fn connect(url: &str, cfg: &DbPoolConfig) -> anyhow::Result<SqliteDb> {
    connect_with_lock_wait(url, cfg, "atom", Duration::ZERO).await
}

pub async fn connect_with_lock_wait(
    url: &str,
    cfg: &DbPoolConfig,
    role: &str,
    lock_wait: Duration,
) -> anyhow::Result<SqliteDb> {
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
            let lock_path = path.clone();
            let lock_role = role.to_string();
            let lock = tokio::task::spawn_blocking(move || {
                SingleOwnerLock::acquire_with_wait(&lock_path, &lock_role, lock_wait)
            })
            .await
            .map_err(|e| anyhow::anyhow!("SQLite lock task failed: {e}"))??;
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
        _lock: lock,
    })
}

impl SqliteDb {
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
            _lock: self._lock.clone(),
        })
    }

    /// Folds the WAL back into the main database file and truncates `-wal` to
    /// zero bytes so a clean shutdown or plain copy leaves a self-contained file.
    pub async fn checkpoint_truncate(&self) -> anyhow::Result<()> {
        if matches!(self.location, SqliteLocation::Memory) {
            return Ok(());
        }
        let (busy, _log, _checkpointed): (i64, i64, i64) =
            sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
                .fetch_one(&self.pool)
                .await?;
        if busy != 0 {
            anyhow::bail!(
                "SQLite WAL checkpoint was blocked by an active reader/writer (busy={busy})"
            );
        }
        Ok(())
    }

    /// Creates a consistent single-file backup via `VACUUM INTO` staged beside
    /// `dest`, fsyncs and hashes it, and atomically renames it into place.
    pub async fn backup_to(&self, dest: &Path) -> anyhow::Result<SqliteBackupReport> {
        if matches!(self.location, SqliteLocation::Memory) {
            anyhow::bail!("cannot back up an in-memory SQLite database");
        }
        let file_name = dest.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
            anyhow::anyhow!("backup destination must have a valid UTF-8 filename")
        })?;

        self.checkpoint_truncate().await?;

        let parent = dest.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent {
            tokio::fs::create_dir_all(parent).await?;
        }
        let stage_name = format!("{file_name}.tmp.{}", uuid::Uuid::new_v4());
        let stage_path = match parent {
            Some(parent) => parent.join(&stage_name),
            None => PathBuf::from(&stage_name),
        };
        let stage_str = stage_path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("backup staging path must be valid UTF-8"))?
            .to_string();

        if let Err(err) = sqlx::query("VACUUM INTO $1")
            .bind(&stage_str)
            .execute(&self.pool)
            .await
        {
            let _ = tokio::fs::remove_file(&stage_path).await;
            return Err(err.into());
        }

        let migration_count: i64 =
            match sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = TRUE")
                .fetch_one(&self.pool)
                .await
            {
                Ok(count) => count,
                Err(err) => {
                    let _ = tokio::fs::remove_file(&stage_path).await;
                    return Err(err.into());
                }
            };

        let stage_for_hash = stage_path.clone();
        let (sha256, size_bytes) = match tokio::task::spawn_blocking(move || {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&stage_for_hash)?;
            file.sync_all()?;
            file.seek(SeekFrom::Start(0))?;
            hash_and_size(&mut file)
        })
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => {
                let _ = tokio::fs::remove_file(&stage_path).await;
                return Err(err);
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&stage_path).await;
                return Err(anyhow::anyhow!("SQLite backup hashing task failed: {err}"));
            }
        };

        if let Err(err) = tokio::fs::rename(&stage_path, dest).await {
            let _ = tokio::fs::remove_file(&stage_path).await;
            return Err(err.into());
        }

        if let Some(parent_dir) = parent.map(Path::to_path_buf) {
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(dir) = File::open(&parent_dir) {
                    let _ = dir.sync_all();
                }
            })
            .await;
        }

        Ok(SqliteBackupReport {
            path: dest.to_path_buf(),
            sha256,
            size_bytes,
            migration_count,
        })
    }
}

/// Verifies a standalone SQLite backup file in an isolated read-only pool
/// without touching any live database or `.atom-lock` file.
pub async fn verify_backup(backup_path: &Path) -> anyhow::Result<SqliteVerifyReport> {
    let meta = tokio::fs::metadata(backup_path)
        .await
        .map_err(|e| anyhow::anyhow!("cannot stat backup file {}: {e}", backup_path.display()))?;
    if !meta.is_file() {
        anyhow::bail!("backup path {} is not a file", backup_path.display());
    }

    let path_for_hash = backup_path.to_path_buf();
    let (sha256, size_bytes) = tokio::task::spawn_blocking(move || {
        let mut file = File::open(&path_for_hash)?;
        hash_and_size(&mut file)
    })
    .await
    .map_err(|e| anyhow::anyhow!("SQLite backup hashing task failed: {e}"))??;

    let options = SqliteConnectOptions::new()
        .filename(backup_path)
        .read_only(true)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .after_connect(|conn, _meta| Box::pin(super::sqlite_functions::register(conn)))
        .connect_with(options)
        .await?;

    let integrity_rows: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&pool)
        .await?;
    let integrity_ok = integrity_rows.len() == 1 && integrity_rows[0].eq_ignore_ascii_case("ok");
    if !integrity_ok {
        pool.close().await;
        anyhow::bail!(
            "SQLite backup failed PRAGMA integrity_check: {}",
            integrity_rows.join("; ")
        );
    }

    let fk_rows = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await?;
    let foreign_keys_ok = fk_rows.is_empty();
    if !foreign_keys_ok {
        pool.close().await;
        anyhow::bail!(
            "SQLite backup failed PRAGMA foreign_key_check ({} violation(s))",
            fk_rows.len()
        );
    }

    let migration_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = TRUE")
            .fetch_one(&pool)
            .await?;
    let failed_migrations: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = FALSE")
            .fetch_one(&pool)
            .await?;
    if migration_count <= 0 {
        pool.close().await;
        anyhow::bail!("SQLite backup has no successful migrations in _sqlx_migrations");
    }
    if failed_migrations != 0 {
        pool.close().await;
        anyhow::bail!(
            "SQLite backup has {failed_migrations} failed migration(s) in _sqlx_migrations"
        );
    }

    let entity_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM entities")
        .fetch_one(&pool)
        .await?;
    let signing_key_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM signing_keys")
        .fetch_one(&pool)
        .await?;
    let protected_object_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM protected_object_ids")
            .fetch_one(&pool)
            .await?;

    pool.close().await;

    Ok(SqliteVerifyReport {
        path: backup_path.to_path_buf(),
        sha256,
        size_bytes,
        integrity_ok,
        foreign_keys_ok,
        migration_count,
        failed_migrations,
        entity_count,
        signing_key_count,
        protected_object_count,
    })
}

fn hash_and_size(file: &mut File) -> anyhow::Result<(String, u64)> {
    let size_bytes = file.metadata()?.len();
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        ctx.update(&buf[..read]);
    }
    let digest = ctx.finish();
    Ok((hex::encode(digest.as_ref()), size_bytes))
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
        .busy_timeout(BUSY_TIMEOUT)
        .pragma("recursive_triggers", "ON");

    let mut pool_options = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(cfg.acquire_timeout_secs))
        .after_connect(|conn, _meta| Box::pin(super::sqlite_functions::register(conn)));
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

    #[test]
    fn rejects_empty_paths_and_query_parameters() {
        assert!(parse_location("sqlite://").is_err());
        assert!(parse_location("sqlite://atom.db?mode=ro").is_err());
        assert!(parse_location("sqlite:atom.db").is_err());
    }

    #[tokio::test]
    async fn baseline_migration_applies_and_seeds_the_platform_rows() {
        let cfg = DbPoolConfig::default();
        let db = crate::db::Database::connect("sqlite::memory:", &cfg)
            .await
            .unwrap();
        db.run_migrations().await.unwrap();
        let admins: i64 = crate::test_db::query_scalar(
            "SELECT count(*) FROM entities WHERE name = 'admin'",
            r#"SELECT count(*) FROM entities WHERE name = 'admin'"#,
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(admins, 1);
        let registered: i64 = crate::test_db::query_scalar(
            "SELECT count(*) FROM protected_object_ids",
            r#"SELECT count(*) FROM protected_object_ids"#,
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert!(registered >= 3);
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
        assert!(!SingleOwnerLock::lock_path_for(&db).exists());
        assert!(SingleOwnerLock::acquire(&db).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lock_owner_metadata_and_wait_handoff() {
        let dir = std::env::temp_dir().join(format!("atom-lock-wait-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("atom.db");
        let first =
            SingleOwnerLock::acquire_with_wait(&db, "serve", Duration::ZERO).expect("first owner");
        let lock_bytes = std::fs::read(SingleOwnerLock::lock_path_for(&db)).unwrap();
        let info: LockOwnerInfo = serde_json::from_slice(&lock_bytes).unwrap();
        assert_eq!(info.pid, std::process::id());
        assert_eq!(info.role, "serve");

        let err = SingleOwnerLock::acquire_with_wait(&db, "migrate", Duration::from_millis(20))
            .expect_err("must report contention")
            .to_string();
        assert!(err.contains("already owns this SQLite database"), "{err}");
        assert!(err.contains("role=serve"), "{err}");
        assert!(
            err.contains(&format!("pid={}", std::process::id())),
            "{err}"
        );

        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(first);
        });
        let second = SingleOwnerLock::acquire_with_wait(&db, "migrate", Duration::from_secs(3))
            .expect("must acquire after release");
        handle.join().unwrap();
        drop(second);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn backup_and_verify_roundtrip_on_migrated_file() {
        let dir = std::env::temp_dir().join(format!("atom-backup-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("atom.db");
        let backup_path = dir.join("backups").join("snap.db");
        let url = format!("sqlite://{}", db_path.display());

        let db = crate::db::Database::connect(&url, &DbPoolConfig::default())
            .await
            .unwrap();
        db.run_migrations().await.unwrap();
        let report = db.backup_sqlite_to(&backup_path).await.unwrap();
        assert!(report.size_bytes > 0);
        assert!(report.migration_count > 0);
        assert_eq!(report.sha256.len(), 64);

        // Isolated verification works even while live owner still holds `.atom-lock`.
        let verify = verify_backup(&backup_path).await.unwrap();
        assert!(verify.integrity_ok);
        assert!(verify.foreign_keys_ok);
        assert_eq!(verify.failed_migrations, 0);
        assert_eq!(verify.migration_count, report.migration_count);
        assert_eq!(verify.sha256, report.sha256);
        assert!(verify.entity_count >= 1);
        assert!(verify.protected_object_count >= 3);

        db.close().await;
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_lock_when_lock_file_changes_repeatedly() {
        let dir = std::env::temp_dir().join(format!("atom-lock-churn-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("atom.db");

        let err =
            SingleOwnerLock::acquire_with_wait_hook(&db, "test", Duration::ZERO, |lock_path| {
                let _ = std::fs::remove_file(lock_path);
            })
            .expect_err("must refuse after repeated unlink races")
            .to_string();
        assert!(
            err.contains("SQLite lock file changed repeatedly during acquisition"),
            "{err}"
        );
        assert!(!SingleOwnerLock::lock_path_for(&db).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn drop_does_not_remove_replaced_lock_file_inode() {
        let dir = std::env::temp_dir().join(format!("atom-lock-inode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("atom.db");
        let lock_path = SingleOwnerLock::lock_path_for(&db);

        let first = SingleOwnerLock::acquire(&db).expect("first owner");
        std::fs::remove_file(&lock_path).unwrap();
        std::fs::write(&lock_path, b"replacement-owner").unwrap();

        drop(first);

        assert!(lock_path.exists());
        assert_eq!(std::fs::read(&lock_path).unwrap(), b"replacement-owner");
        let _ = std::fs::remove_dir_all(dir);
    }
}

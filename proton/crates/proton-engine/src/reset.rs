//! Start the project's development database over: a new one with every
//! migration applied and every seed file loaded. It is built beside the old
//! one and takes its place only once that worked, so a broken migration or
//! seed file costs nothing. A project has one database, of the kind
//! `proton.toml` names: the Postgres of its stack, or a SQLite
//! file in its folder. The app runs on it, and Studio shows it.

use crate::db::{self, Conn};
use crate::docker_pg;
use crate::CLI;
use anyhow::{bail, ensure, Context as _, Result};
use proton_core::migrate;
use proton_core::sql::Dialect;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

/// The SQLite database, in the project.
pub const SQLITE: &str = ".proton/atom.sqlite";

/// The project's database in a few words, open or not.
pub fn describe(d: Dialect) -> String {
    match d {
        Dialect::Postgres => "Postgres in Docker".into(),
        Dialect::Sqlite => format!("SQLite, {SQLITE}"),
    }
}

/// Where another program finds the project's database, when it is there: a
/// connection URL, or a file.
pub fn address(dir: &Path, d: Dialect) -> Result<Option<String>> {
    match d {
        Dialect::Postgres => docker_pg::find(dir),
        Dialect::Sqlite => {
            let file = dir.join(SQLITE);
            Ok(file.exists().then(|| file.display().to_string()))
        }
    }
}

/// Open the project's database, making an empty one when there is none.
/// Starts the Postgres container when needed.
pub fn connect(dir: &Path, d: Dialect) -> Result<Conn> {
    match d {
        Dialect::Postgres => db::connect_pg(&docker_pg::start(dir)?),
        Dialect::Sqlite => db::open_sqlite(&dir.join(SQLITE)),
    }
}

/// The project's database when it is there and its server runs: starts and
/// makes nothing.
pub fn find(dir: &Path, d: Dialect) -> Result<Option<Conn>> {
    match d {
        Dialect::Postgres => docker_pg::find(dir)?
            .map(|url| db::connect_pg(&url))
            .transpose(),
        Dialect::Sqlite if dir.join(SQLITE).exists() => connect(dir, d).map(Some),
        Dialect::Sqlite => Ok(None),
    }
}

/// Open the project's database, first filling one that is empty with the
/// migrations and seeds. One that they made stays as it is. One that holds
/// something else is refused: only [`reset`] takes that away.
pub fn open(dir: &Path, d: Dialect) -> Result<(Conn, Option<Filled>)> {
    let mut c = connect(dir, d)?;
    if !c.applied()?.is_empty() {
        return Ok((c, None));
    }
    empty(&mut c)?;
    drop(c);
    replace(dir, d, Old::Empty).map(|(c, filled)| (c, Some(filled)))
}

/// What a new database may take the place of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Old {
    Any,
    /// One with nothing in it, also once the new one is filled: that takes a
    /// while, in which someone may have begun to use the old one.
    Empty,
}

/// Refuse a database that has anything in it but Proton's own records.
fn empty(c: &mut Conn) -> Result<()> {
    let found = c.anything()?;
    let more = found.len().saturating_sub(3);
    let mut names = found[..found.len() - more].join(", ");
    if more > 0 {
        names += &format!(" and {more} more");
    }
    ensure!(
        found.is_empty(),
        "the database has {names}, which no migration here made, so it is left as it is. In \
         Studio's Data tab, apply the migrations beside what is there, or reset it to start over"
    );
    Ok(())
}

/// What the new database was given.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Filled {
    pub database: String,
    pub migrations: usize,
    pub seeds: usize,
    /// Rows per table.
    pub rows: Vec<(String, i64)>,
}

impl Filled {
    pub fn summary(&self) -> String {
        let rows: i64 = self.rows.iter().map(|r| r.1).sum();
        let seeds = match self.seeds {
            0 => "no seed files yet".to_string(),
            n => format!("{n} seed file(s)"),
        };
        format!(
            "{} migration(s), {seeds}, {rows} row(s) in {} table(s)",
            self.migrations,
            self.rows.len()
        )
    }
}

/// The SQL that makes the database, read and checked before anything else.
struct Scripts {
    migrations: Vec<(String, String)>,
    seeds: Vec<crate::seeds::Script>,
}

impl Scripts {
    fn read(dir: &Path, d: Dialect) -> Result<Self> {
        let name = db::dialect_dir(d);
        let migrations = db::sql_files(&dir.join("migrations").join(name));
        let seeds = crate::seeds::sql(dir, d)?;
        ensure!(
            !migrations.is_empty(),
            "no migrations in migrations/{name}: write one first (`{CLI} migrate --dialect {name}`), \
             or name another `database` in proton.toml"
        );
        for (file, text) in &migrations {
            if let Some(note) = migrate::unhandled(text).first() {
                bail!("migrations/{name}/{file} has a change left for you to make: {note}");
            }
        }
        Ok(Self { migrations, seeds })
    }

    fn fill(&self, c: &mut Conn) -> Result<Filled> {
        c.applied()?;
        c.seeded()?;
        for (name, text) in &self.migrations {
            c.apply(name, text)?;
        }
        for seed in &self.seeds {
            c.seed(seed)?;
        }
        let mut rows = Vec::new();
        for t in c.shape()? {
            let n = c.query(&format!(
                "SELECT count(*) FROM \"{}\"",
                t.name.replace('"', "\"\"")
            ))?;
            let n = n.1.first().and_then(|r| r.first()?.parse().ok());
            rows.push((t.name, n.unwrap_or(0)));
        }
        Ok(Filled {
            database: String::new(),
            migrations: self.migrations.len(),
            seeds: self.seeds.len(),
            rows,
        })
    }
}

/// Reset the project's database and connect to the new one. Close your own
/// connection to a SQLite file first; Postgres closes the others itself.
pub fn reset(dir: &Path, d: Dialect) -> Result<(Conn, Filled)> {
    replace(dir, d, Old::Any)
}

fn replace(dir: &Path, d: Dialect, old: Old) -> Result<(Conn, Filled)> {
    let scripts = Scripts::read(dir, d)?;
    let mut filled = match d {
        Dialect::Sqlite => replace_sqlite(&project_file(dir, Path::new(SQLITE))?, &scripts, old)?,
        Dialect::Postgres => {
            let fill = |url: &str| scripts.fill(&mut db::connect_pg(url)?);
            let may = |url: &str| match old {
                Old::Any => Ok(()),
                Old::Empty => empty(&mut db::connect_pg(url)?),
            };
            docker_pg::replace(dir, fill, may)?.1
        }
    };
    drop(scripts);
    crate::memory::give_back();
    filled.database = describe(d);
    Ok((connect(dir, d)?, filled))
}

/// The file's full path, if it is one a reset may replace: in the project,
/// and a SQLite database when it exists.
fn project_file(dir: &Path, file: &Path) -> Result<PathBuf> {
    let dir = dir
        .canonicalize()
        .with_context(|| format!("reading {}", dir.display()))?;
    let path = dir.join(file);
    let outside = || {
        format!(
            "{} is outside the project: only its own files can be reset",
            path.display()
        )
    };
    ensure!(
        path.starts_with(&dir) && !path.components().any(|c| c == Component::ParentDir),
        outside()
    );
    let folder = path.parent().context("not a file")?;
    // A folder on the way may be a link to somewhere else.
    let real = folder.ancestors().find_map(|p| p.canonicalize().ok());
    ensure!(real.is_some_and(|p| p.starts_with(&dir)), outside());
    if path.exists() {
        let mut head = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(16).read_to_end(&mut head))
            .with_context(|| format!("reading {}", path.display()))?;
        ensure!(
            head.is_empty() || head == b"SQLite format 3\0",
            "{} is not a SQLite database",
            path.display()
        );
    }
    Ok(path)
}

/// `path` with `suffix` after its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    s.into()
}

/// Remove a SQLite file's journals, which belong to the file they lie beside.
fn remove_journals(path: &Path) {
    for s in ["-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(beside(path, s));
    }
}

/// The lock Atom holds on `path` while it runs (`<path>.atom-lock`), taken
/// here so a database in use is never replaced under it. A process that is
/// stopping is given a moment to let go.
fn own(path: &Path) -> Result<std::fs::File> {
    let lock = beside(path, ".atom-lock");
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
        .with_context(|| format!("opening {}", lock.display()))?;
    for _ in 0..30 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(e).with_context(|| format!("locking {}", lock.display()))
            }
        }
    }
    bail!(
        "{} is in use by a running app: stop it first, or reset it from Studio's App tab",
        path.display()
    )
}

/// Fill a new file and put it in the place of `path`. Holds Atom's lock on
/// `path` throughout.
fn replace_sqlite(path: &Path, scripts: &Scripts, old: Old) -> Result<Filled> {
    let _owned = own(path)?;
    let new = beside(path, ".new");
    let clean = || {
        let _ = std::fs::remove_file(&new);
        remove_journals(&new);
    };
    clean();
    let filled = db::open_sqlite(&new).and_then(|mut c| {
        let filled = scripts.fill(&mut c)?;
        // One file to move: a migration may have turned the WAL on.
        c.query("PRAGMA journal_mode = DELETE")?;
        if old == Old::Empty {
            empty(&mut db::open_sqlite(path)?)?;
        }
        Ok(filled)
    });
    let filled = filled.inspect_err(|_| clean())?;
    remove_journals(path);
    std::fs::rename(&new, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project folder of its own, removed when dropped.
    struct Project(PathBuf);

    impl Project {
        fn new(name: &str, dialect: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("proton_reset_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let p = Self(dir);
            p.write(
                &format!("migrations/{dialect}/0001_init.sql"),
                "CREATE TABLE org (id INTEGER PRIMARY KEY);\n\
                 CREATE TABLE note (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL REFERENCES org (id));",
            );
            p.write(
                &format!("seeds/{dialect}/0001_seed.sql"),
                "INSERT INTO org VALUES (1); INSERT INTO note VALUES (1, 1), (2, 1);",
            );
            p
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn notes(c: &mut Conn) -> String {
        c.query("SELECT count(*) FROM note").unwrap().1[0][0].clone()
    }

    #[test]
    fn seeds_are_checked_before_anything_changes() {
        let p = Project::new("fixtures", "sqlite");
        std::fs::remove_dir_all(p.0.join("seeds")).unwrap();
        p.write("proton.toml", "runtime = \"atom\"\n");
        p.write(
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\nentity Note in [Shop] { shop: Shop, title: String };",
        );
        let schema = proton_core::project::load(&p.0).unwrap().schema.unwrap();
        p.write(
            "migrations/sqlite/0001_init.sql",
            &proton_core::sql::ddl(&schema, Dialect::Sqlite),
        );
        let seed = |shop: i64| {
            format!(
                "[fixtures]\nShop = [{{ id = 1, name = \"Acme\", alias = \"acme\" }}]\n\
                 Note = [{{ id = 2, shop = {shop}, title = \"A\" }}]"
            )
        };
        p.write("seeds/0001_demo.toml", &seed(1));
        let (mut c, filled) = reset(&p.0, Dialect::Sqlite).unwrap();
        assert_eq!(notes(&mut c), "1");
        assert_eq!(filled.seeds, 1);
        drop(c);
        // A seed that points nowhere is refused, before anything changes.
        p.write("seeds/0001_demo.toml", &seed(3));
        let e = reset(&p.0, Dialect::Sqlite).err().unwrap();
        assert!(format!("{e:#}").contains("Note#2.shop is Shop#3, which no seed holds"));
    }

    #[test]
    fn starts_over_with_the_files_as_they_are_now() {
        let p = Project::new("again", "sqlite");
        let (mut c, filled) = open(&p.0, Dialect::Sqlite).unwrap();
        assert_eq!(
            filled.expect("it was empty").summary(),
            "1 migration(s), 1 seed file(s), 3 row(s) in 2 table(s)"
        );
        c.query("PRAGMA journal_mode = WAL").unwrap();
        c.batch("INSERT INTO note VALUES (3, 1)").unwrap();
        drop(c);
        // One with rows is opened as it is.
        let (mut c, filled) = open(&p.0, Dialect::Sqlite).unwrap();
        assert_eq!((notes(&mut c).as_str(), filled), ("3", None));
        drop(c);
        // An applied migration may be edited: the new database never saw it.
        p.write(
            "migrations/sqlite/0001_init.sql",
            "PRAGMA foreign_keys = ON; CREATE TABLE org (id INTEGER PRIMARY KEY);\n\
             CREATE TABLE note (id INTEGER PRIMARY KEY, org_id INTEGER, body TEXT);",
        );
        p.write(
            "seeds/sqlite/0001_seed.sql",
            "INSERT INTO note VALUES (1, 1, 'x');",
        );
        let (mut c, _) = reset(&p.0, Dialect::Sqlite).unwrap();
        assert_eq!(notes(&mut c), "1");
        assert_eq!(c.applied().unwrap().len(), 1);
        // No journal or half-built file is left; Atom's lock file stays, as
        // Atom leaves it.
        let mut left: Vec<_> = std::fs::read_dir(p.0.join(".proton"))
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["atom.sqlite", "atom.sqlite.atom-lock"]);
    }

    #[test]
    fn what_no_migration_made_is_not_replaced() {
        for made in ["CREATE TABLE mine (word)", "CREATE VIEW mine AS SELECT 1"] {
            let p = Project::new("theirs", "sqlite");
            let mut c = connect(&p.0, Dialect::Sqlite).unwrap();
            // Looked at by Studio before: its records are there, and empty.
            c.applied().unwrap();
            c.seeded().unwrap();
            c.batch(made).unwrap();
            drop(c);
            let before = std::fs::read(p.0.join(SQLITE)).unwrap();
            let e = open(&p.0, Dialect::Sqlite).err().expect("it is refused");
            assert!(
                e.to_string().contains("has mine, which no migration"),
                "{e}"
            );
            assert!(std::fs::read(p.0.join(SQLITE)).unwrap() == before);
            // Whoever asks for it has it replaced all the same.
            let (mut c, _) = reset(&p.0, Dialect::Sqlite).unwrap();
            assert_eq!(c.anything().unwrap(), ["note", "org"]);
        }
        // Those records alone are nobody's.
        let p = Project::new("nobodys", "sqlite");
        let mut c = connect(&p.0, Dialect::Sqlite).unwrap();
        c.applied().unwrap();
        c.seeded().unwrap();
        drop(c);
        assert!(open(&p.0, Dialect::Sqlite).unwrap().1.is_some());
    }

    #[test]
    fn what_was_made_while_it_was_filled_is_kept() {
        let p = Project::new("meanwhile", "sqlite");
        let mut c = connect(&p.0, Dialect::Sqlite).unwrap();
        empty(&mut c).unwrap();
        c.batch("CREATE TABLE mine (word)").unwrap();
        drop(c);
        assert!(replace(&p.0, Dialect::Sqlite, Old::Empty).is_err());
        let mut c = connect(&p.0, Dialect::Sqlite).unwrap();
        assert_eq!(c.anything().unwrap(), ["mine"]);
        assert!(!p.0.join(".proton/atom.sqlite.new").exists());
    }

    #[test]
    fn a_failure_keeps_the_old_database() {
        let p = Project::new("kept", "sqlite");
        reset(&p.0, Dialect::Sqlite).unwrap();
        for (file, text, why) in [
            (
                "seeds/sqlite/0002_bad.sql",
                "INSERT INTO note VALUES (9, 99);",
                "0002_bad.sql",
            ),
            (
                "migrations/sqlite/0002_bad.sql",
                "CREATE TABLE org (id INTEGER);",
                "0002_bad.sql",
            ),
            (
                "migrations/sqlite/0002_bad.sql",
                "-- review: pick a default\n-- SELECT 1;\n",
                "pick a default",
            ),
        ] {
            p.write(file, text);
            let Err(e) = reset(&p.0, Dialect::Sqlite) else {
                panic!("{file} should fail")
            };
            assert!(format!("{e:#}").contains(why), "{e:#}");
            std::fs::remove_file(p.0.join(file)).unwrap();
            let mut c = db::open_sqlite(&p.0.join(SQLITE)).unwrap();
            assert_eq!(notes(&mut c), "2");
            assert!(!p.0.join(".proton/atom.sqlite.new").exists());
        }
    }

    #[test]
    fn a_database_in_use_is_not_replaced() {
        let p = Project::new("in-use", "sqlite");
        reset(&p.0, Dialect::Sqlite).unwrap();
        let path = p.0.join(SQLITE);
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(beside(&path, ".atom-lock"))
            .unwrap();
        lock.lock().unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        let e = reset(&p.0, Dialect::Sqlite)
            .err()
            .expect("a held lock refuses");
        assert!(
            format!("{e:#}").contains("in use by a running app"),
            "{e:#}"
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        drop(lock);
        reset(&p.0, Dialect::Sqlite).unwrap();
    }

    #[test]
    fn needs_migrations_but_no_seeds() {
        let p = Project::new("seedless", "sqlite");
        std::fs::remove_dir_all(p.0.join("seeds")).unwrap();
        let (_, filled) = reset(&p.0, Dialect::Sqlite).unwrap();
        assert!(filled.summary().contains("no seed files yet, 0 row(s)"));
        std::fs::remove_dir_all(p.0.join("migrations")).unwrap();
        assert!(reset(&p.0, Dialect::Sqlite).is_err());
        assert!(p.0.join(SQLITE).exists());
    }

    #[test]
    fn touches_only_databases_in_the_project() {
        let p = Project::new("inside", "sqlite");
        p.write(SQLITE, "not a database");
        let e = reset(&p.0, Dialect::Sqlite).err().unwrap();
        assert!(e.to_string().contains("is not a SQLite database"), "{e}");
        #[cfg(unix)]
        {
            let other = Project::new("outside", "sqlite");
            std::fs::remove_dir_all(p.0.join(".proton")).unwrap();
            std::os::unix::fs::symlink(&other.0, p.0.join(".proton")).unwrap();
            let e = reset(&p.0, Dialect::Sqlite).err().unwrap();
            assert!(e.to_string().contains("outside the project"), "{e}");
        }
    }

    /// Needs Docker: `cargo test -p studio-cli -- --ignored docker`. Leaves
    /// nothing in Docker.
    #[test]
    #[ignore]
    fn docker_database_is_replaced_only_by_one_that_works() {
        let p = Project::new("docker", "postgres");
        let (mut c, filled) = reset(&p.0, Dialect::Postgres).unwrap();
        assert_eq!(filled.rows.iter().map(|r| r.1).sum::<i64>(), 3);
        c.batch("INSERT INTO note VALUES (3, 1)").unwrap();
        // Connected throughout: a failed reset leaves this connection alone.
        p.write("seeds/postgres/0002_bad.sql", "SELECT nothing;");
        assert!(reset(&p.0, Dialect::Postgres).is_err());
        assert_eq!(notes(&mut c), "3");
        std::fs::remove_file(p.0.join("seeds/postgres/0002_bad.sql")).unwrap();
        let (mut new, _) = reset(&p.0, Dialect::Postgres).unwrap();
        assert_eq!(notes(&mut new), "2");
        assert!(c.query("SELECT 1").is_err(), "the old one is gone");

        // What no migration made is refused, wherever it is; and what is made
        // while the new one is filled stays.
        let wipe = "DROP SCHEMA public CASCADE; CREATE SCHEMA public;";
        new.batch(&format!(
            "{wipe} CREATE SCHEMA own; CREATE TABLE own.mine (id SERIAL);"
        ))
        .unwrap();
        let e = open(&p.0, Dialect::Postgres).err().unwrap();
        assert!(e.to_string().contains("has own.mine, which"), "{e}");
        assert!(replace(&p.0, Dialect::Postgres, Old::Empty).is_err());
        assert_eq!(new.anything().unwrap(), ["own.mine"]);
        new.batch("DROP SCHEMA own CASCADE; CREATE EXTENSION pg_stat_statements;")
            .unwrap();
        assert!(new.anything().unwrap().is_empty());
        assert!(open(&p.0, Dialect::Postgres).unwrap().1.is_some());
        drop(new);
        crate::stack::remove(&p.0).unwrap();
    }
}

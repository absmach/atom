//! What the migrations that a running database still lacks will block, and for
//! about how long. Atom applies them as it starts, each file in a transaction,
//! so what a statement locks stays locked until the end of its file: a column
//! added in no time keeps readers out for as long as the index after it takes.
//!
//! Only the statements and the sizes of the tables are read. The speeds were
//! measured on one machine (see [`Work::seconds`]): they tell a blink from
//! minutes, and a restored copy tells the rest.

use crate::db::{dialect_dir, open_read_only, sql_files, Conn};
use anyhow::Result;
use proton_core::migrate::statements;
use proton_core::sql::Dialect;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// What others cannot do with a table meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocks {
    Nothing,
    Writes,
    ReadsAndWrites,
}

/// What a statement does with the rows of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Nothing,
    /// Looks at each row, for a new condition.
    Reads,
    Indexes,
    /// Writes each row again.
    Copies,
    /// Changes rows, at most all of them.
    Updates,
}

/// How large a table is.
#[derive(Clone, Copy, Debug, Default, Serialize)]
struct Size {
    rows: f64,
    bytes: f64,
}

impl Work {
    /// Seconds for the whole table: so much for a million rows and so much for
    /// a gigabyte, on PostgreSQL 18 and SQLite with 1,000,000 rows of 128 MB
    /// and of 1.1 GB, on an NVMe disk.
    fn seconds(self, d: Dialect, of: Size) -> f64 {
        let (rows, bytes) = match (self, d) {
            (Work::Nothing, _) => (0.0, 0.0),
            (Work::Reads, _) => (0.1, 0.2),
            (Work::Indexes, _) => (1.1, 0.3),
            (Work::Copies, Dialect::Postgres) => (3.0, 5.0),
            (Work::Copies, Dialect::Sqlite) => (4.5, 5.0),
            (Work::Updates, _) => (8.0, 15.0),
        };
        of.rows / 1e6 * rows + of.bytes / 1e9 * bytes
    }
}

/// One thing a statement does to a table.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    table: String,
    blocks: Blocks,
    work: Work,
}

#[derive(Debug, Serialize)]
pub struct Blocked {
    pub table: String,
    pub rows: u64,
    pub blocks: Blocks,
    pub seconds: f64,
}

#[derive(Debug, Serialize)]
pub struct Waiting {
    pub name: String,
    /// How long it runs. Atom does not answer before the last file is done.
    pub seconds: f64,
    /// The tables that others cannot use meanwhile. On SQLite nobody writes to
    /// any table while a migration runs.
    pub blocked: Vec<Blocked>,
    /// Large indexes that could be built without stopping writes.
    pub indexes: Vec<String>,
    /// Statements that this cannot judge.
    pub unknown: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub database: String,
    pub dialect: Dialect,
    pub files: Vec<Waiting>,
}

/// Fewer rows than this are indexed before anyone notices.
const LARGE: f64 = 100_000.0;

/// The migrations of `dir` that the database at `url` lacks. Only reads it.
pub fn report(dir: &Path, url: &str) -> Result<Report> {
    let mut db = open_read_only(url)?;
    let d = db.dialect();
    let applied = applied(&mut db)?;
    let (sizes, indexed) = tables(&mut db)?;
    let files = sql_files(&dir.join("migrations").join(dialect_dir(d)));
    let files = (files.iter())
        .filter(|(name, _)| !applied.contains(name))
        .map(|(name, text)| judge(name, text, d, &sizes, &indexed))
        .collect();
    Ok(Report {
        database: db.describe(),
        dialect: d,
        files,
    })
}

fn applied(db: &mut Conn) -> Result<Vec<String>> {
    let there = match db.dialect() {
        Dialect::Postgres => "SELECT 1 WHERE to_regclass('app_migrations') IS NOT NULL",
        Dialect::Sqlite => "SELECT 1 FROM sqlite_master WHERE name = 'app_migrations'",
    };
    if db.query(there)?.1.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db.query("SELECT name FROM app_migrations")?.1;
    Ok(rows.into_iter().flatten().collect())
}

type Sizes = BTreeMap<String, Size>;
/// The table of each index.
type Indexed = BTreeMap<String, String>;

fn tables(db: &mut Conn) -> Result<(Sizes, Indexed)> {
    let mut sizes = Sizes::new();
    let of = match db.dialect() {
        Dialect::Postgres => {
            let rows = db.query(
                "SELECT c.relname, greatest(c.reltuples::float8, s.n_live_tup, 0), pg_table_size(c.oid) \
                 FROM pg_class c LEFT JOIN pg_stat_all_tables s ON s.relid = c.oid \
                 WHERE c.relkind IN ('r', 'p') AND c.relnamespace = current_schema()::regnamespace",
            )?;
            for r in rows.1 {
                let n = |i: usize| r[i].parse().unwrap_or(0.0);
                let size = Size {
                    rows: n(1),
                    bytes: n(2),
                };
                sizes.insert(r[0].clone(), size);
            }
            "SELECT indexname, tablename FROM pg_indexes WHERE schemaname = current_schema()"
        }
        Dialect::Sqlite => {
            let names = "SELECT name FROM sqlite_master WHERE type = 'table'";
            for name in db.query(names)?.1.into_iter().flatten() {
                let count = format!("SELECT count(*) FROM {}", proton_core::sql::ident(&name));
                let rows = db.query(&count)?.1[0][0].parse().unwrap_or(0.0);
                sizes.insert(name, Size { rows, bytes: 0.0 });
            }
            "SELECT name, tbl_name FROM sqlite_master WHERE type = 'index'"
        }
    };
    let indexed = db.query(of)?.1.into_iter();
    let indexed = indexed.map(|mut r| (r.remove(0), r.remove(0))).collect();
    Ok((sizes, indexed))
}

fn judge(name: &str, text: &str, d: Dialect, sizes: &Sizes, indexed: &Indexed) -> Waiting {
    let outside = statements(text);
    let whole = outside.is_none();
    let all = outside.unwrap_or_else(|| split(text));
    let mut out = Waiting {
        name: name.into(),
        seconds: 0.0,
        blocked: Vec::new(),
        indexes: Vec::new(),
        unknown: Vec::new(),
    };
    // Since when each table is blocked, and how long it was in all.
    let mut held: BTreeMap<(String, Blocks), f64> = BTreeMap::new();
    let mut waited: BTreeMap<(String, Blocks), f64> = BTreeMap::new();
    for sql in &all {
        let Some(steps) = steps(sql, d, indexed) else {
            out.unknown.push(sql.lines().next().unwrap_or("").into());
            continue;
        };
        for step in steps {
            let size = sizes.get(&step.table).copied().unwrap_or_default();
            if step.blocks != Blocks::Nothing && sizes.contains_key(&step.table) {
                let key = (step.table.clone(), step.blocks);
                held.entry(key).or_insert(out.seconds);
            }
            if d == Dialect::Postgres
                && step.blocks == Blocks::Writes
                && step.work == Work::Indexes
                && size.rows >= LARGE
            {
                out.indexes.push(sql.trim().into());
            }
            out.seconds += step.work.seconds(d, size);
        }
        if !whole {
            for (key, since) in std::mem::take(&mut held) {
                *waited.entry(key).or_default() += out.seconds - since;
            }
        }
    }
    for (key, since) in held {
        *waited.entry(key).or_default() += out.seconds - since;
    }
    // Nobody but the migration writes to a SQLite database meanwhile.
    if d == Dialect::Postgres {
        for ((table, blocks), seconds) in &waited {
            // Said once, where readers wait as long as writers do.
            let both = waited.get(&(table.clone(), Blocks::ReadsAndWrites));
            if *blocks == Blocks::Writes && both.is_some_and(|b| b >= seconds) {
                continue;
            }
            out.blocked.push(Blocked {
                table: table.clone(),
                rows: sizes[table].rows as u64,
                blocks: *blocks,
                seconds: *seconds,
            });
        }
    }
    out
}

/// A statement as words: names without their quotes, everything else in upper
/// case, each sign on its own, and a text as `'`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Name(String),
    Sign(char),
}

impl Token {
    fn is(&self, word: &str) -> bool {
        matches!(self, Token::Word(w) if w == word)
    }
    /// As a name: unquoted ones are in lower case.
    fn name(&self) -> Option<String> {
        match self {
            Token::Word(w) => Some(w.to_lowercase()),
            Token::Name(n) => Some(n.clone()),
            Token::Sign(_) => None,
        }
    }
}

/// The end of what is quoted, or commented, at the start of `s`; none when
/// neither.
fn quoted(s: &str) -> Option<usize> {
    let after = |open: usize, close: &str| {
        let end = s[open..].find(close);
        end.map_or(s.len(), |n| open + n + close.len())
    };
    if s.starts_with("--") {
        return Some(after(2, "\n"));
    }
    if s.starts_with("/*") {
        return Some(after(2, "*/"));
    }
    if s.starts_with('\'') {
        return Some(after(1, "'"));
    }
    if s.starts_with('"') {
        return Some(after(1, "\""));
    }
    if let Some(rest) = s.strip_prefix('$') {
        let tag = rest.find('$').map(|n| &s[..n + 2])?;
        let word = tag[1..tag.len() - 1].chars();
        if word.clone().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(after(tag.len(), tag));
        }
    }
    None
}

fn tokens(sql: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = sql;
    while let Some(c) = rest.chars().next() {
        if let Some(end) = quoted(rest) {
            match c {
                '"' => out.push(Token::Name(rest[1..end].trim_end_matches('"').into())),
                '\'' | '$' => out.push(Token::Sign('\'')),
                _ => {}
            }
            rest = &rest[end..];
        } else if c.is_alphanumeric() || c == '_' {
            let word = |c: char| !(c.is_alphanumeric() || c == '_');
            let end = rest.find(word).unwrap_or(rest.len());
            out.push(Token::Word(rest[..end].to_uppercase()));
            rest = &rest[end..];
        } else {
            if !c.is_whitespace() {
                out.push(Token::Sign(c));
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The statements of a script. A trigger of SQLite has some of its own, up to
/// its `END`.
fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut start, mut at) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        if let Some(end) = quoted(&text[at..]) {
            at += end;
            continue;
        }
        at += c.len_utf8();
        if c != ';' && at < text.len() {
            continue;
        }
        let words = tokens(&text[start..at]);
        let begins = words.iter().any(|t| t.is("TRIGGER")) && words.iter().any(|t| t.is("BEGIN"));
        let ends = words.iter().rev().find(|t| **t != Token::Sign(';'));
        if begins && !ends.is_some_and(|t| t.is("END")) && at < text.len() {
            continue;
        }
        if words.iter().any(|t| *t != Token::Sign(';')) {
            out.push(text[start..at].trim().to_string());
        }
        start = at;
    }
    out
}

/// What `sql` does to tables that exist; none when that is not known.
fn steps(sql: &str, d: Dialect, indexed: &Indexed) -> Option<Vec<Step>> {
    let all = tokens(sql);
    let noise = ["IF", "NOT", "EXISTS", "ONLY", "OR", "REPLACE"];
    let skip = |mut at: usize| {
        while all.get(at).is_some_and(|t| noise.iter().any(|w| t.is(w))) {
            at += 1;
        }
        at
    };
    let word = |at: usize| match all.get(at) {
        Some(Token::Word(w)) => w.as_str(),
        _ => "",
    };
    // The table named at `at`, without its schema.
    let table = |at: usize| {
        let at = match all.get(at + 1) {
            Some(Token::Sign('.')) => at + 2,
            _ => at,
        };
        all.get(at)?.name().map(|n| (n, at + 1))
    };
    let after = |w: &str| all.iter().position(|t| t.is(w)).map(|i| i + 1);
    let step = |table: String, blocks, work| Step {
        table,
        blocks,
        work,
    };
    // A foreign key keeps writers out of the table it points at.
    let points: Vec<Step> = (all.iter().enumerate())
        .filter(|(_, t)| t.is("REFERENCES"))
        .filter_map(|(i, _)| Some(step(table(i + 1)?.0, Blocks::Writes, Work::Nothing)))
        .collect();
    let first = skip(1);
    let mut out = match (word(0), word(first)) {
        ("CREATE", "UNIQUE" | "INDEX") => {
            let quiet = all.iter().any(|t| t.is("CONCURRENTLY"));
            let blocks = [Blocks::Writes, Blocks::Nothing][usize::from(quiet)];
            vec![step(table(skip(after("ON")?))?.0, blocks, Work::Indexes)]
        }
        ("CREATE", "TRIGGER" | "CONSTRAINT") => {
            vec![step(table(after("ON")?)?.0, Blocks::Writes, Work::Nothing)]
        }
        (
            "CREATE",
            "TABLE" | "VIEW" | "FUNCTION" | "EXTENSION" | "TYPE" | "SEQUENCE" | "TEMP"
            | "TEMPORARY",
        ) => Vec::new(),
        ("DROP", "VIEW" | "TRIGGER" | "FUNCTION" | "TYPE" | "SEQUENCE" | "EXTENSION") => Vec::new(),
        ("PRAGMA" | "COMMENT" | "ANALYZE" | "SET" | "SELECT", _) => Vec::new(),
        ("DROP", "TABLE") => {
            let name = table(skip(first + 1))?.0;
            vec![step(name, Blocks::ReadsAndWrites, Work::Nothing)]
        }
        ("DROP", "INDEX") if all.iter().any(|t| t.is("CONCURRENTLY")) => Vec::new(),
        ("DROP", "INDEX") => {
            let of = indexed.get(&table(skip(first + 1))?.0);
            let of = of.map(|t| step(t.clone(), Blocks::ReadsAndWrites, Work::Nothing));
            of.into_iter().collect()
        }
        ("UPDATE", _) => vec![step(table(skip(1))?.0, Blocks::Writes, Work::Updates)],
        ("DELETE", _) => vec![step(table(skip(2))?.0, Blocks::Writes, Work::Updates)],
        ("INSERT", _) => match after("FROM") {
            Some(from) => vec![step(table(from)?.0, Blocks::Nothing, Work::Copies)],
            None => Vec::new(),
        },
        ("ALTER", "TABLE") => {
            let (name, at) = table(skip(first + 1))?;
            let rest = &all[at..];
            let mut deep = 0;
            let parts = rest.split(|t| {
                match t {
                    Token::Sign('(') => deep += 1,
                    Token::Sign(')') => deep -= 1,
                    _ => {}
                }
                deep == 0 && *t == Token::Sign(',')
            });
            let parts = parts.map(|p| alters(p, d));
            let parts: Option<Vec<_>> = parts.collect();
            let parts = parts?.into_iter();
            parts.map(|(b, w)| step(name.clone(), b, w)).collect()
        }
        _ => return None,
    };
    out.extend(points);
    Some(out)
}

/// What one part of an `ALTER TABLE` takes.
fn alters(part: &[Token], d: Dialect) -> Option<(Blocks, Work)> {
    let has = |w: &str| part.iter().any(|t| t.is(w));
    let follows = |a: &str, b: &str| part.windows(2).any(|w| w[0].is(a) && w[1].is(b));
    let all = |work| Some((Blocks::ReadsAndWrites, work));
    let word = |at: usize| match part.get(at) {
        Some(Token::Word(w)) => w.as_str(),
        _ => "",
    };
    match (word(0), word(1)) {
        // SQLite writes each row again without it.
        ("DROP", "COLUMN") if d == Dialect::Sqlite => all(Work::Copies),
        ("DROP" | "RENAME" | "ENABLE" | "DISABLE" | "OWNER" | "SET", _) => all(Work::Nothing),
        ("VALIDATE", _) => Some((Blocks::Nothing, Work::Reads)),
        ("ADD", "CONSTRAINT" | "CHECK" | "FOREIGN" | "UNIQUE" | "PRIMARY" | "EXCLUDE") => {
            if follows("NOT", "VALID") {
                all(Work::Nothing)
            } else if has("FOREIGN") {
                Some((Blocks::Writes, Work::Reads))
            } else if has("CHECK") {
                all(Work::Reads)
            } else {
                all(Work::Indexes)
            }
        }
        ("ADD", _) => {
            // A default that is one value for all rows is kept beside them;
            // one that is worked out for each has them all written again.
            let same = [
                "NOW",
                "NULL",
                "CURRENT_TIMESTAMP",
                "CURRENT_DATE",
                "TRUE",
                "FALSE",
            ];
            let default = part.iter().position(|t| t.is("DEFAULT")).map(|i| i + 1);
            let called = default.is_some_and(|i| {
                let fixed = same.iter().any(|w| part.get(i).is_some_and(|t| t.is(w)));
                !fixed && matches!(part.get(i), Some(Token::Word(w)) if !w.starts_with(|c: char| c.is_ascii_digit()))
            });
            let made = has("GENERATED") && !has("VIRTUAL");
            if made || called || word(2).ends_with("SERIAL") {
                all(Work::Copies)
            } else if has("UNIQUE") || has("PRIMARY") {
                all(Work::Indexes)
            } else if has("CHECK") {
                all(Work::Reads)
            } else {
                all(Work::Nothing)
            }
        }
        ("ALTER", _) if has("TYPE") => all(Work::Copies),
        ("ALTER", _) if follows("SET", "NOT") => all(Work::Reads),
        ("ALTER", _) if has("DEFAULT") || follows("DROP", "NOT") => all(Work::Nothing),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKS: &[(&str, Blocks, Work)] = {
        use Blocks::{Nothing as Free, ReadsAndWrites as All, Writes};
        use Work::{Copies, Indexes, Nothing, Reads, Updates};
        &[
            ("ALTER TABLE t ADD COLUMN a text", All, Nothing),
            (
                "ALTER TABLE t ADD COLUMN a boolean NOT NULL DEFAULT false",
                All,
                Nothing,
            ),
            (
                "ALTER TABLE t ADD COLUMN a timestamptz NOT NULL DEFAULT now()",
                All,
                Nothing,
            ),
            ("ALTER TABLE t ADD COLUMN a bigint DEFAULT 5", All, Nothing),
            (
                "ALTER TABLE t ADD COLUMN a text NOT NULL DEFAULT 'x' CHECK (a IN ('x', 'y'))",
                All,
                Reads,
            ),
            (
                "ALTER TABLE t ADD COLUMN a uuid DEFAULT gen_random_uuid()",
                All,
                Copies,
            ),
            (
                "ALTER TABLE t ADD COLUMN a bigint GENERATED ALWAYS AS (n + 1) STORED",
                All,
                Copies,
            ),
            ("ALTER TABLE t ADD COLUMN a text UNIQUE", All, Indexes),
            ("ALTER TABLE t DROP COLUMN body", All, Nothing),
            (
                "ALTER TABLE \"t\" ALTER COLUMN \"title\" DROP NOT NULL",
                All,
                Nothing,
            ),
            ("ALTER TABLE t ALTER COLUMN n SET NOT NULL", All, Reads),
            ("ALTER TABLE t ALTER COLUMN n TYPE int", All, Copies),
            (
                "ALTER TABLE t ADD CONSTRAINT c CHECK (length(title) < 300)",
                All,
                Reads,
            ),
            (
                "ALTER TABLE t ADD CONSTRAINT c CHECK (length(title) < 300) NOT VALID",
                All,
                Nothing,
            ),
            (
                "ALTER TABLE t ADD CONSTRAINT c FOREIGN KEY (team) REFERENCES p (id)",
                Writes,
                Reads,
            ),
            (
                "ALTER TABLE t ADD CONSTRAINT c UNIQUE (team, id)",
                All,
                Indexes,
            ),
            ("CREATE INDEX i ON t (team, n)", Writes, Indexes),
            (
                "CREATE UNIQUE INDEX IF NOT EXISTS i ON ONLY t (id)",
                Writes,
                Indexes,
            ),
            (
                "CREATE INDEX i ON public.t USING gin (to_tsvector('simple', title))",
                Writes,
                Indexes,
            ),
            ("UPDATE t SET n = n + 1", Writes, Updates),
            ("DELETE FROM t WHERE n < 5", Writes, Updates),
            ("CREATE TABLE o AS SELECT 1", Free, Nothing),
            ("DROP TABLE t", All, Nothing),
        ]
    };

    #[test]
    fn a_statement_says_what_it_blocks_and_does() {
        for (sql, blocks, work) in LOCKS {
            let steps = steps(sql, Dialect::Postgres, &Indexed::new()).expect(sql);
            let on = steps.iter().find(|s| s.table == "t");
            let got = on.map_or((Blocks::Nothing, Work::Nothing), |s| (s.blocks, s.work));
            assert_eq!(got, (*blocks, *work), "{sql}");
        }
        assert_eq!(
            steps("DO $$ BEGIN; END $$", Dialect::Postgres, &Indexed::new()),
            None
        );
    }

    /// What each is said to block, by what PostgreSQL locks as it runs.
    #[test]
    #[ignore = "needs Docker"]
    fn postgres_blocks_what_is_said() {
        let mut db = crate::db::scratch_pg().unwrap();
        db.batch(
            "CREATE TABLE p (id uuid PRIMARY KEY);\n\
             CREATE TABLE t (id uuid PRIMARY KEY, team uuid, title text NOT NULL, body text, n bigint);",
        )
        .unwrap();
        for (sql, blocks, work) in LOCKS {
            let sql = sql.replace("public.", "");
            let node = "SELECT max(relfilenode) FROM pg_class WHERE oid = to_regclass('t')";
            let before = db.query(node).unwrap().1;
            db.batch(&format!("BEGIN; {sql}")).unwrap();
            let modes =
                "SELECT DISTINCT mode FROM pg_locks l JOIN pg_class c ON c.oid = l.relation \
                         WHERE pid = pg_backend_pid() AND c.relname = 't'";
            let modes: Vec<String> = db.query(modes).unwrap().1.concat();
            let after = db.query(node).unwrap().1;
            db.batch("ROLLBACK").unwrap();
            let held = |m: &str| modes.iter().any(|x| x == m);
            let got = if held("AccessExclusiveLock") {
                Blocks::ReadsAndWrites
            } else if held("ShareLock") || held("ShareRowExclusiveLock") || held("RowExclusiveLock")
            {
                Blocks::Writes
            } else {
                Blocks::Nothing
            };
            // A dropped table has no name left to look it up by.
            if !sql.starts_with("DROP TABLE") {
                assert_eq!(got, *blocks, "{sql}: {modes:?}");
                assert_eq!(before != after, *work == Work::Copies, "{sql}");
            }
        }
    }

    #[test]
    fn a_lock_lasts_until_its_file_is_done() {
        let size = Size {
            rows: 1e6,
            bytes: 1e8,
        };
        let sizes = Sizes::from([("note".into(), size), ("team".into(), Size::default())]);
        let of = |text: &str, d| judge("0002.sql", text, d, &sizes, &Indexed::new());
        let index = "CREATE INDEX \"i\" ON \"note\" (\"made\");\n";
        let alone = of(index, Dialect::Postgres);
        assert_eq!(alone.blocked.len(), 1);
        assert_eq!(alone.blocked[0].blocks, Blocks::Writes);
        assert_eq!(alone.indexes.len(), 1);
        // The column takes no time, and has readers wait for the index.
        let both = format!("ALTER TABLE \"note\" ADD COLUMN \"made\" BIGINT; -- a; b\n{index}");
        let both = of(&both, Dialect::Postgres);
        assert_eq!(both.blocked.len(), 1, "{both:?}");
        assert_eq!(both.blocked[0].blocks, Blocks::ReadsAndWrites);
        assert!((both.blocked[0].seconds - alone.seconds).abs() < 1e-9);
        // Outside a transaction it blocks nobody.
        let quiet = "-- proton: no transaction\nDROP INDEX CONCURRENTLY IF EXISTS \"i\";\n\
                     CREATE INDEX CONCURRENTLY \"i\" ON \"note\" (\"made\");\n";
        let quiet = of(quiet, Dialect::Postgres);
        assert!(quiet.blocked.is_empty() && quiet.seconds > 0.0, "{quiet:?}");
        // A new table that points at one keeps writers out of that for as long.
        let new = format!("CREATE TABLE a (id UUID REFERENCES \"team\" (id));\n{index}");
        let new = of(&new, Dialect::Postgres);
        let team = new.blocked.iter().find(|b| b.table == "team").unwrap();
        assert!(team.blocks == Blocks::Writes && team.seconds > 0.5);
    }

    #[test]
    fn a_running_database_says_what_it_lacks() {
        let dir = std::env::temp_dir().join(format!("proton-waiting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = dir.join("migrations/sqlite");
        std::fs::create_dir_all(&files).unwrap();
        let write = |name: &str, text: &str| std::fs::write(files.join(name), text).unwrap();
        write("0001_init.sql", "CREATE TABLE note (id INTEGER);");
        write(
            "0002_more.sql",
            "PRAGMA foreign_keys = OFF;\nCREATE TABLE n2 (id INTEGER, a TEXT);\n\
             INSERT INTO n2 (id) SELECT id FROM note;\nDROP TABLE note;\nALTER TABLE n2 RENAME TO note;\n\
             CREATE TRIGGER r AFTER INSERT ON note BEGIN SELECT 1; SELECT 2; END;\nVACUUM;\n",
        );
        let path = dir.join("app.sqlite");
        let mut db = crate::db::open_sqlite(&path).unwrap();
        db.batch(
            "CREATE TABLE note (id INTEGER); CREATE TABLE app_migrations (name TEXT);\n\
             INSERT INTO app_migrations VALUES ('0001_init.sql');\n\
             INSERT INTO note WITH RECURSIVE g(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM g WHERE n < 20000) SELECT n FROM g;",
        )
        .unwrap();
        let r = report(&dir, &format!("sqlite://{}", path.display())).unwrap();
        let names: Vec<&str> = r.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["0002_more.sql"]);
        assert!(r.files[0].seconds > 0.05, "{r:?}");
        assert_eq!(r.files[0].unknown, ["VACUUM;"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

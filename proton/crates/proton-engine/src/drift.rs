//! Drift: do the migration files, as written by people and agents, still
//! give the tables Cedar describes? The generated tables and the migrations
//! are each run in a scratch database (SQLite in memory, Postgres in the
//! local container) and read back from its catalog, then compared.
//!
//! What changes the data that can exist must match Cedar: every field's
//! column, its type, whether it may be NULL, its default, the foreign keys
//! (with the tenant ones tenant isolation relies on), unique and check
//! constraints. Optimizations are free: indexes, extra tables, extra columns
//! that may be NULL or have a default. A constraint Cedar does not have is
//! stricter than the rules and only warned about.

use crate::catalog::{self, Rows, Shape, TableShape};
use anyhow::{Context as _, Result};
use proton_core::sql::{self, Dialect};
use proton_core::Schema;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub code: &'static str,
    /// An error breaks what Cedar says; otherwise a warning.
    pub error: bool,
    pub table: String,
    pub column: Option<String>,
    pub message: String,
    /// The migration that brought it in; none when no migration has the
    /// table or column yet.
    pub file: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub dialect: Dialect,
    pub files: usize,
    pub findings: Vec<Finding>,
}

/// How Postgres ends a constraint that holds for new records only.
const NOT_VALID: &str = " NOT VALID";

/// Widening a column keeps every value Cedar allows.
fn compatible(expected: &str, actual: &str) -> bool {
    expected == actual
        || matches!(
            (expected, actual),
            ("integer", "bigint")
                | ("smallint", "integer")
                | ("smallint", "bigint")
                | ("character varying", "text")
        )
}

fn finding(
    code: &'static str,
    error: bool,
    table: &str,
    column: Option<&str>,
    message: String,
) -> Finding {
    Finding {
        code,
        error,
        table: table.to_string(),
        column: column.map(str::to_string),
        message,
        file: None,
    }
}

/// The differences between the tables Cedar gives and the actual ones.
pub fn compare(expected: &Shape, actual: &Shape) -> Vec<Finding> {
    let mut out = Vec::new();
    for e in expected {
        let t = e.name.as_str();
        let Some(a) = actual.iter().find(|a| a.name == e.name) else {
            out.push(finding(
                "D0101",
                true,
                t,
                None,
                format!("table `{t}` is missing"),
            ));
            continue;
        };
        table(e, a, &mut out);
    }
    out
}

fn table(e: &TableShape, a: &TableShape, out: &mut Vec<Finding>) {
    let t = e.name.as_str();
    for ec in &e.columns {
        let c = ec.name.as_str();
        let Some(ac) = a.columns.iter().find(|x| x.name == ec.name) else {
            out.push(finding(
                "D0102",
                true,
                t,
                Some(c),
                format!("column `{t}.{c}` is missing"),
            ));
            continue;
        };
        if !compatible(&ec.ty, &ac.ty) {
            out.push(finding(
                "D0103",
                true,
                t,
                Some(c),
                format!("`{t}.{c}` is {} where Cedar gives {}", ac.ty, ec.ty),
            ));
        }
        if !ec.nullable && ac.nullable {
            out.push(finding(
                "D0104",
                true,
                t,
                Some(c),
                format!("`{t}.{c}` allows NULL where Cedar requires a value"),
            ));
        }
        if !ec.nullable && ac.unchecked {
            out.push(finding("D0111", true, t, Some(c), format!("`{t}.{c}` requires a value of new records only: `ALTER TABLE {t} VALIDATE CONSTRAINT` checks the ones from before")));
        }
        if ec.nullable && !ac.nullable {
            out.push(finding(
                "D0105",
                true,
                t,
                Some(c),
                format!("`{t}.{c}` requires a value Cedar leaves optional"),
            ));
        }
        match (&ec.default, &ac.default) {
            (Some(_), None) if !ac.nullable => out.push(finding(
                "D0106",
                true,
                t,
                Some(c),
                format!("`{t}.{c}` has no default, so creating a record without it fails"),
            )),
            (Some(x), Some(y)) if x != y => out.push(finding(
                "D0201",
                false,
                t,
                Some(c),
                format!("`{t}.{c}` defaults to {y} where Cedar says {x}"),
            )),
            _ => {}
        }
    }
    for ac in a
        .columns
        .iter()
        .filter(|ac| !e.columns.iter().any(|x| x.name == ac.name))
    {
        if !ac.nullable && ac.default.is_none() {
            out.push(finding("D0107", true, t, Some(&ac.name), format!("extra column `{t}.{}` requires a value, so records Cedar allows cannot be created", ac.name)));
        }
    }
    let unique = |v: &Vec<String>| {
        v.iter()
            .filter(|i| i.starts_with("unique "))
            .cloned()
            .collect::<Vec<_>>()
    };
    for (code, what, mine, theirs) in [
        ("D0108", "foreign key", &e.keys, &a.keys),
        (
            "D0109",
            "unique constraint",
            &unique(&e.indexes),
            &unique(&a.indexes),
        ),
        ("D0110", "check", &e.checks, &a.checks),
    ] {
        for k in mine.iter().filter(|k| !theirs.contains(k)) {
            if theirs.contains(&format!("{k}{NOT_VALID}")) {
                out.push(finding("D0111", true, t, None, format!("{what} {k} was never checked against the records from before it: `ALTER TABLE {t} VALIDATE CONSTRAINT` does that")));
                continue;
            }
            let tenant = code == "D0108" && k.contains(", ");
            out.push(finding(
                code,
                true,
                t,
                None,
                format!(
                    "{what} {k} is missing{}",
                    if tenant {
                        " (tenant isolation relies on it)"
                    } else {
                        ""
                    }
                ),
            ));
        }
    }
    for (code, what, mine, theirs) in [
        ("D0202", "foreign key", &a.keys, &e.keys),
        (
            "D0203",
            "unique constraint",
            &unique(&a.indexes),
            &unique(&e.indexes),
        ),
        ("D0204", "check", &a.checks, &e.checks),
    ] {
        let known = |k: &String| {
            let checked = k.strip_suffix(NOT_VALID).unwrap_or(k);
            theirs.iter().any(|t| t == checked)
        };
        for k in mine.iter().filter(|k| !known(k)) {
            out.push(finding(code, false, t, None, format!("extra {what} {k} is stricter than Cedar: some records it allows cannot be stored")));
        }
    }
}

/// Findings of the last step, each with the migration that brought it in:
/// the first step of the run of steps at the end that all have it.
pub fn findings(expected: &Shape, steps: &[(String, Shape)]) -> Vec<Finding> {
    let Some((_, last)) = steps.last() else {
        return Vec::new();
    };
    let per: Vec<Vec<Finding>> = steps.iter().map(|(_, s)| compare(expected, s)).collect();
    compare(expected, last)
        .into_iter()
        .map(|mut f| {
            let mut first = steps.len() - 1;
            while first > 0 && per[first - 1].contains(&f) {
                first -= 1;
            }
            // Missing from the start: not migrated yet, rather than undone.
            let pending = first == 0 && matches!(f.code, "D0101" | "D0102");
            f.file = (!pending).then(|| steps[first].0.clone());
            f
        })
        .collect()
}

/// A scratch database to replay SQL into.
enum Scratch {
    Sqlite(rusqlite::Connection),
    Pg(Box<postgres::Client>, String),
}

impl Scratch {
    fn new(d: Dialect) -> Result<Scratch> {
        Ok(match d {
            Dialect::Sqlite => {
                let conn = rusqlite::Connection::open_in_memory()?;
                crate::sandbox::add_regexp(&conn)?;
                Scratch::Sqlite(conn)
            }
            Dialect::Postgres => {
                let mut c = crate::pg::connect(&crate::pg::local_url()?)?;
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos();
                let schema = format!("proton_drift_{}_{nanos}", std::process::id());
                c.batch_execute(&format!(
                    "CREATE SCHEMA {schema}; SET search_path TO {schema};"
                ))?;
                Scratch::Pg(Box::new(c), schema)
            }
        })
    }

    fn batch(&mut self, sql: &str) -> Result<()> {
        match self {
            Scratch::Sqlite(c) => c.execute_batch(sql)?,
            Scratch::Pg(c, _) => c.batch_execute(sql)?,
        }
        Ok(())
    }

    fn query(&mut self, q: &str) -> Result<Rows> {
        match self {
            Scratch::Sqlite(c) => {
                let mut stmt = c.prepare(q)?;
                let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
                let n = cols.len();
                let rows = stmt
                    .query_map([], |r| {
                        (0..n)
                            .map(|i| {
                                Ok(match r.get::<_, rusqlite::types::Value>(i)? {
                                    rusqlite::types::Value::Null => "NULL".into(),
                                    rusqlite::types::Value::Integer(v) => v.to_string(),
                                    rusqlite::types::Value::Real(v) => v.to_string(),
                                    rusqlite::types::Value::Text(t) => t,
                                    rusqlite::types::Value::Blob(b) => {
                                        format!("<{} bytes>", b.len())
                                    }
                                })
                            })
                            .collect::<rusqlite::Result<Vec<String>>>()
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((cols, rows))
            }
            Scratch::Pg(c, _) => {
                let mut rows = Vec::new();
                for m in c.simple_query(q)? {
                    if let postgres::SimpleQueryMessage::Row(r) = m {
                        rows.push(
                            (0..r.len())
                                .map(|i| r.get(i).unwrap_or("NULL").to_string())
                                .collect(),
                        );
                    }
                }
                Ok((Vec::new(), rows))
            }
        }
    }

    fn shape(&mut self, d: Dialect) -> Result<Shape> {
        catalog::shape(d, &mut |q| self.query(q))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Scratch::Pg(c, schema) = self {
            let _ = c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"));
        }
    }
}

/// No database of the dialect to try the migrations on: for PostgreSQL, none
/// running here. Not a fault of the migrations.
#[derive(Debug)]
pub struct Unavailable(Dialect);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no {:?} database to try the migrations on", self.0)
    }
}

/// Check the migrations of dialect `d` against the schema; none when the
/// project has no migrations for it.
pub fn check(root: &Path, schema: &Schema, d: Dialect) -> Result<Option<Report>> {
    let dir = root.join("migrations").join(match d {
        Dialect::Sqlite => "sqlite",
        Dialect::Postgres => "postgres",
    });
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sql"))
        .filter_map(|e| {
            Some((
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).ok()?,
            ))
        })
        .collect();
    if files.is_empty() {
        return Ok(None);
    }
    files.sort();
    let mut gen = Scratch::new(d).context(Unavailable(d))?;
    gen.batch(&sql::ddl(schema, d))
        .context("creating the generated tables")?;
    let expected = gen.shape(d)?;
    drop(gen);
    let mut db = Scratch::new(d)?;
    let mut steps = Vec::new();
    for (name, text) in &files {
        db.batch(&proton_core::migrate::script(text))
            .with_context(|| format!("running {name}"))?;
        steps.push((name.clone(), db.shape(d)?));
    }
    Ok(Some(Report {
        dialect: d,
        files: files.len(),
        findings: findings(&expected, &steps),
    }))
}

/// What differs between the tables of the database at `url` and those the
/// schema gives, and the database's name. Only reads it; the schema's tables
/// are made in a scratch database.
pub fn check_database(schema: &Schema, url: &str) -> Result<(String, Vec<Finding>)> {
    let mut db = crate::db::open_read_only(url)?;
    let d = db.dialect();
    let mut gen = Scratch::new(d).context(Unavailable(d))?;
    gen.batch(&sql::ddl(schema, d))
        .context("creating the generated tables")?;
    Ok((db.describe(), compare(&gen.shape(d)?, &db.shape()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Schema {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        proton_core::project::load(&dir).unwrap().schema.unwrap()
    }

    /// A project folder holding the projects example's schema and the given
    /// SQLite migrations.
    fn project(tag: &str, files: &[(&str, String)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("proton-drift-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("migrations/sqlite")).unwrap();
        for (n, t) in files {
            std::fs::write(dir.join("migrations/sqlite").join(n), t).unwrap();
        }
        dir
    }

    #[test]
    fn generated_migrations_do_not_drift() {
        let s = schema();
        let dir = project("clean", &[("0001_init.sql", sql::ddl(&s, Dialect::Sqlite))]);
        let r = check(&dir, &s, Dialect::Sqlite).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.findings.is_empty(), "{:#?}", r.findings);
    }

    #[test]
    fn edits_that_break_cedar_are_found_with_their_file() {
        let s = schema();
        let init = sql::ddl(&s, Dialect::Sqlite);
        // An index is an optimization; a nullable notes column is harmless.
        let fine =
            "CREATE INDEX task_title ON task (title);\nALTER TABLE task ADD COLUMN notes TEXT;";
        // Rebuilding task without NOT NULL on title, without its tenant key,
        // and with an extra required column.
        let task = init
            .split("CREATE TABLE \"task\"")
            .nth(1)
            .unwrap()
            .split(");")
            .next()
            .unwrap();
        let loose = task
            .replace("\"title\" TEXT NOT NULL", "\"title\" TEXT,\n  \"code\" TEXT NOT NULL")
            .replace(",\n  FOREIGN KEY (\"workspace_id\", \"project_id\") REFERENCES \"project\" (\"workspace_id\", id)", "");
        let bad = format!("DROP TABLE task;\nCREATE TABLE \"task\"{loose});");
        let dir = project(
            "edits",
            &[
                ("0001_init.sql", init),
                ("0002_fine.sql", fine.into()),
                ("0003_bad.sql", bad),
            ],
        );
        let r = check(&dir, &s, Dialect::Sqlite).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let got: Vec<(&str, Option<&str>, Option<&str>)> = r
            .findings
            .iter()
            .map(|f| (f.code, f.column.as_deref(), f.file.as_deref()))
            .collect();
        assert!(
            got.contains(&("D0104", Some("title"), Some("0003_bad.sql"))),
            "{got:?}"
        );
        assert!(
            got.contains(&("D0107", Some("code"), Some("0003_bad.sql"))),
            "{got:?}"
        );
        assert!(
            r.findings
                .iter()
                .any(|f| f.code == "D0108" && f.message.contains("tenant isolation")),
            "{:#?}",
            r.findings
        );
        assert!(
            !got.iter().any(|g| g.1 == Some("notes")),
            "an extra nullable column is fine"
        );
    }

    #[test]
    fn a_running_database_is_compared_and_not_changed() {
        let s = schema();
        let dir = project("live", &[]);
        let file = dir.join("app.db");
        let url = format!("sqlite://{}", file.display());
        let mut c = crate::db::open_sqlite(&file).unwrap();
        c.batch(&sql::ddl(&s, Dialect::Sqlite)).unwrap();
        let (name, found) = check_database(&s, &url).unwrap();
        assert!(name.ends_with("app.db") && found.is_empty(), "{found:?}");
        c.batch("ALTER TABLE task RENAME COLUMN title TO heading")
            .unwrap();
        let (_, found) = check_database(&s, &url).unwrap();
        assert!(found.iter().any(|f| f.code == "D0102" && f.error));

        let mut look = crate::db::open_read_only(&url).unwrap();
        assert!(look.batch("DELETE FROM task").is_err());
        let gone = format!("sqlite://{}", dir.join("none.db").display());
        assert!(check_database(&s, &gone).is_err());
        assert!(!dir.join("none.db").exists(), "looking made a database");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A constraint added `NOT VALID` holds for new records only, so the proofs
    /// may not go by it.
    #[test]
    #[ignore = "needs a Postgres server"]
    fn a_constraint_postgres_has_not_checked_is_found() {
        let s = schema();
        let base = crate::pg::local_url().unwrap();
        let name = format!("proton_live_{}", std::process::id());
        let mut server = crate::db::connect_pg(&base).unwrap();
        server.batch(&format!("CREATE SCHEMA {name}")).unwrap();
        let sep = if base.contains('?') { '&' } else { '?' };
        let url = format!("{base}{sep}options=-c%20search_path%3D{name}");
        let mut c = crate::db::connect_pg(&url).unwrap();
        c.batch(&sql::ddl(&s, Dialect::Postgres)).unwrap();
        let clean = check_database(&s, &url).unwrap().1;
        let key = "FOREIGN KEY (workspace_id, project_id) REFERENCES project (workspace_id, id)";
        c.batch(&format!(
            "DO $$ DECLARE n name; BEGIN
               SELECT conname INTO n FROM pg_constraint
               WHERE conrelid = 'task'::regclass AND contype = 'f' AND cardinality(conkey) = 2;
               EXECUTE format('ALTER TABLE task DROP CONSTRAINT %I', n);
             END $$;
             ALTER TABLE task ADD CONSTRAINT late {key} NOT VALID"
        ))
        .unwrap();
        let unchecked = check_database(&s, &url).unwrap().1;
        // Before PostgreSQL 18 a column requires a value of every record.
        let (_, version) = c.query("SHOW server_version_num").unwrap();
        let by_column = version[0][0].parse::<u32>().unwrap() >= 180_000;
        let mut required = Vec::new();
        if by_column {
            c.batch(
                "ALTER TABLE task ALTER project_id DROP NOT NULL;
                 ALTER TABLE task ADD CONSTRAINT given NOT NULL project_id NOT VALID",
            )
            .unwrap();
            required = check_database(&s, &url).unwrap().1;
            c.batch("ALTER TABLE task VALIDATE CONSTRAINT given")
                .unwrap();
        }
        c.batch("ALTER TABLE task VALIDATE CONSTRAINT late")
            .unwrap();
        let checked = check_database(&s, &url).unwrap().1;
        let mut look = crate::db::open_read_only(&url).unwrap();
        let refused = look.batch("DELETE FROM task").is_err();
        server
            .batch(&format!("DROP SCHEMA {name} CASCADE"))
            .unwrap();
        assert!(
            clean.is_empty() && checked.is_empty(),
            "{clean:?} {checked:?}"
        );
        assert!(refused);
        let codes: Vec<_> = unchecked.iter().map(|f| (f.code, f.error)).collect();
        assert_eq!(codes, [("D0111", true)], "{unchecked:?}");
        let of: Vec<_> = (required.iter())
            .filter(|f| f.code == "D0111")
            .map(|f| f.column.as_deref())
            .collect();
        assert!(
            !by_column || of.contains(&Some("project_id")),
            "{required:?}"
        );
    }

    #[test]
    fn a_table_no_migration_has_is_pending() {
        let s = schema();
        let init = sql::ddl(&s, Dialect::Sqlite);
        let without = init
            .split("CREATE TABLE \"task\"")
            .next()
            .unwrap()
            .to_string();
        let dir = project("pending", &[("0001_init.sql", without)]);
        let r = check(&dir, &s, Dialect::Sqlite).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let task = r
            .findings
            .iter()
            .find(|f| f.code == "D0101" && f.table == "task")
            .unwrap();
        assert_eq!(task.file, None, "not migrated yet, rather than undone");
    }
}

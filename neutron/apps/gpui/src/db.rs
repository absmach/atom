//! A real database to exercise the project on: a SQLite file or a Postgres
//! server. Migrations are applied once each (recorded in
//! `neutron_migrations`); seed files run whenever asked.

use anyhow::{Context as _, Result};
use neutron_core::sql::Dialect;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub enum Conn {
    Sqlite(rusqlite::Connection, PathBuf),
    Pg(postgres::Client, String),
}

pub type Rows = (Vec<String>, Vec<Vec<String>>);

/// Open the SQLite file, creating it (and its folder) when missing.
pub fn open_sqlite(path: &Path) -> Result<Conn> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let c = rusqlite::Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    c.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(Conn::Sqlite(c, path.to_path_buf()))
}

/// Connect to a Postgres server; the description leaves the password out.
pub fn connect_pg(url: &str) -> Result<Conn> {
    let mut cfg: postgres::Config = url.parse().context("not a Postgres URL")?;
    cfg.connect_timeout(Duration::from_secs(5));
    let host = cfg
        .get_hosts()
        .first()
        .map(|h| match h {
            postgres::config::Host::Tcp(h) => h.clone(),
            #[cfg(unix)]
            postgres::config::Host::Unix(p) => p.display().to_string(),
        })
        .unwrap_or_default();
    let name = format!(
        "Postgres {}@{host}/{}",
        cfg.get_user().unwrap_or(""),
        cfg.get_dbname().unwrap_or("")
    );
    let client = cfg.connect(postgres::NoTls).context("connecting to Postgres")?;
    Ok(Conn::Pg(client, name))
}

impl Conn {
    pub fn dialect(&self) -> Dialect {
        match self {
            Conn::Sqlite(..) => Dialect::Sqlite,
            Conn::Pg(..) => Dialect::Postgres,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Conn::Sqlite(_, p) => format!("SQLite {}", p.display()),
            Conn::Pg(_, name) => name.clone(),
        }
    }

    /// Run a script of statements.
    pub fn batch(&mut self, sql: &str) -> Result<()> {
        match self {
            Conn::Sqlite(c, _) => c.execute_batch(sql)?,
            Conn::Pg(c, _) => c.batch_execute(sql)?,
        }
        Ok(())
    }

    /// Run one query; every value comes back as text.
    pub fn query(&mut self, sql: &str) -> Result<Rows> {
        match self {
            Conn::Sqlite(c, _) => {
                let mut stmt = c.prepare(sql)?;
                let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
                let n = cols.len();
                let rows = stmt
                    .query_map([], |r| {
                        (0..n)
                            .map(|i| {
                                use rusqlite::types::ValueRef as V;
                                Ok(match r.get_ref(i)? {
                                    V::Null => "NULL".to_string(),
                                    V::Integer(v) => v.to_string(),
                                    V::Real(v) => v.to_string(),
                                    V::Text(t) => String::from_utf8_lossy(t).into_owned(),
                                    V::Blob(b) => format!("<{} bytes>", b.len()),
                                })
                            })
                            .collect::<rusqlite::Result<Vec<String>>>()
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((cols, rows))
            }
            Conn::Pg(c, _) => {
                let mut cols = Vec::new();
                let mut rows = Vec::new();
                for m in c.simple_query(sql)? {
                    if let postgres::SimpleQueryMessage::Row(r) = m {
                        if cols.is_empty() {
                            cols = r.columns().iter().map(|c| c.name().to_string()).collect();
                        }
                        rows.push((0..r.len()).map(|i| r.get(i).unwrap_or("NULL").to_string()).collect());
                    }
                }
                Ok((cols, rows))
            }
        }
    }

    /// The migrations already applied.
    pub fn applied(&mut self) -> Result<Vec<String>> {
        self.batch("CREATE TABLE IF NOT EXISTS neutron_migrations (name TEXT PRIMARY KEY)")?;
        Ok(self
            .query("SELECT name FROM neutron_migrations ORDER BY name")?
            .1
            .into_iter()
            .filter_map(|r| r.into_iter().next())
            .collect())
    }

    /// Apply one migration and record it, together.
    pub fn apply(&mut self, name: &str, sql: &str) -> Result<()> {
        let name = name.replace('\'', "''");
        // SQLite rebuilds tables to change columns; foreign keys must be off
        // meanwhile, which only takes effect outside a transaction.
        let sqlite = matches!(self, Conn::Sqlite(..));
        if sqlite {
            self.batch("PRAGMA foreign_keys = OFF;")?;
        }
        let r = self
            .batch(&format!(
                "BEGIN;\n{sql}\n;\nINSERT INTO neutron_migrations (name) VALUES ('{name}');\nCOMMIT;"
            ))
            .with_context(|| format!("applying {name}"))
            .inspect_err(|_| {
                let _ = self.batch("ROLLBACK;");
            });
        if sqlite {
            self.batch("PRAGMA foreign_keys = ON;")?;
        }
        r
    }
}

/// A column as the database reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub nullable: bool,
    pub default: Option<String>,
}

/// A table as the database reports it: columns, foreign keys and indexes.
#[derive(Clone, Debug, PartialEq)]
pub struct TableShape {
    pub name: String,
    pub columns: Vec<Column>,
    pub keys: Vec<String>,
    pub indexes: Vec<String>,
}

/// Every table but Neutron's own bookkeeping, by name.
pub type Shape = Vec<TableShape>;

/// An empty SQLite database in memory, to replay migrations into.
pub fn memory() -> Result<Conn> {
    let c = rusqlite::Connection::open_in_memory()?;
    Ok(Conn::Sqlite(c, PathBuf::from(":memory:")))
}

/// A fresh schema in the local Postgres container (the one `neutron test
/// --pg` uses), started when needed; drop it with [`Conn::drop_scratch`].
pub fn scratch_pg() -> Result<Conn> {
    let url = neutron_cli::pg::local_url().context("starting the local Postgres container")?;
    let mut c = connect_pg(&url)?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let schema = format!("neutron_shape_{}_{nanos}", std::process::id());
    c.batch(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema};"))?;
    Ok(c)
}

fn quote(s: &str) -> String {
    s.replace('\'', "''")
}

impl Conn {
    /// The tables as they stand, read from the database's own catalog.
    pub fn shape(&mut self) -> Result<Shape> {
        let first = |rows: Rows| rows.1.into_iter().filter_map(|r| r.into_iter().next()).collect::<Vec<String>>();
        match self {
            Conn::Sqlite(..) => {
                let names = first(self.query(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'neutron_migrations' ORDER BY name",
                )?);
                let mut out = Vec::new();
                for t in names {
                    let q = quote(&t);
                    let columns = self
                        .query(&format!("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{q}')"))?
                        .1
                        .into_iter()
                        .map(|r| Column { name: r[0].clone(), ty: r[1].to_lowercase(), nullable: r[2] == "0" && r[4] == "0", default: Some(r[3].clone()).filter(|d| d != "NULL") })
                        .collect();
                    // Composite keys come one row per column, numbered by id.
                    let mut keys: Vec<(String, Vec<String>, String, Vec<String>)> = Vec::new();
                    for r in self.query(&format!("SELECT id, \"from\", \"table\", \"to\" FROM pragma_foreign_key_list('{q}') ORDER BY id, seq"))?.1 {
                        match keys.iter_mut().find(|k| k.0 == r[0]) {
                            Some(k) => {
                                k.1.push(r[1].clone());
                                k.3.push(r[3].clone());
                            }
                            None => keys.push((r[0].clone(), vec![r[1].clone()], r[2].clone(), vec![r[3].clone()])),
                        }
                    }
                    let keys = keys.into_iter().map(|(_, f, t, to)| format!("({}) → {t} ({})", f.join(", "), to.join(", "))).collect();
                    let mut indexes = Vec::new();
                    for r in self.query(&format!("SELECT name, \"unique\", origin FROM pragma_index_list('{q}') ORDER BY name"))?.1 {
                        if r[2] == "pk" {
                            continue;
                        }
                        let cols = first(self.query(&format!("SELECT name FROM pragma_index_info('{}') ORDER BY seqno", quote(&r[0])))?);
                        let unique = if r[1] == "1" { "unique " } else { "" };
                        indexes.push(format!("{unique}({})", cols.join(", ")));
                    }
                    out.push(TableShape { name: t, columns, keys, indexes });
                }
                Ok(out)
            }
            Conn::Pg(..) => {
                let names = first(self.query(
                    "SELECT table_name FROM information_schema.tables WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' AND table_name <> 'neutron_migrations' ORDER BY 1",
                )?);
                let mut out = Vec::new();
                for t in names {
                    let q = quote(&t);
                    let columns = self
                        .query(&format!("SELECT column_name, data_type, is_nullable, column_default FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = '{q}' ORDER BY ordinal_position"))?
                        .1
                        .into_iter()
                        .map(|r| Column { name: r[0].clone(), ty: r[1].clone(), nullable: r[2] == "YES", default: Some(r[3].clone()).filter(|d| d != "NULL") })
                        .collect();
                    let keys = first(self.query(&format!(
                        "SELECT pg_get_constraintdef(c.oid) FROM pg_constraint c JOIN pg_class t ON t.oid = c.conrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
                         WHERE n.nspname = current_schema() AND t.relname = '{q}' AND c.contype = 'f' ORDER BY 1"
                    ))?)
                    .into_iter()
                    .map(|k| k.replace("FOREIGN KEY ", "").replace(" REFERENCES ", " → "))
                    .collect();
                    let indexes = first(self.query(&format!(
                        "SELECT indexdef FROM pg_indexes WHERE schemaname = current_schema() AND tablename = '{q}' AND indexname NOT LIKE '%_pkey' ORDER BY indexname"
                    ))?)
                    .into_iter()
                    .map(|d| {
                        let unique = if d.starts_with("CREATE UNIQUE") { "unique " } else { "" };
                        format!("{unique}{}", d.split(" USING btree ").nth(1).unwrap_or(&d))
                    })
                    .collect();
                    out.push(TableShape { name: t, columns, keys, indexes });
                }
                Ok(out)
            }
        }
    }

    /// Drop a Postgres scratch schema; nothing for SQLite in memory.
    pub fn drop_scratch(&mut self) {
        if let Conn::Pg(..) = self {
            let _ = self.batch("DO $$ BEGIN EXECUTE 'DROP SCHEMA ' || quote_ident(current_schema()) || ' CASCADE'; END $$;");
        }
    }
}

/// The `.sql` files of a folder, by name.
pub fn sql_files(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sql"))
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).ok()?)))
        .collect();
    out.sort();
    out
}

pub fn dialect_dir(d: Dialect) -> &'static str {
    match d {
        Dialect::Sqlite => "sqlite",
        Dialect::Postgres => "postgres",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_migrations_once_and_runs_seeds() {
        let path = std::env::temp_dir().join(format!("neutron-db-test-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = open_sqlite(&path).unwrap();
        let ddl = "CREATE TABLE note (id INTEGER PRIMARY KEY, body TEXT NOT NULL);";
        assert!(c.applied().unwrap().is_empty());
        c.apply("0001_init.sql", ddl).unwrap();
        assert_eq!(c.applied().unwrap(), ["0001_init.sql"]);
        // A failing migration leaves nothing behind.
        assert!(c.apply("0002_bad.sql", "CREATE TABLE note (id INTEGER);").is_err());
        assert_eq!(c.applied().unwrap(), ["0001_init.sql"]);
        c.batch("DELETE FROM note; INSERT INTO note VALUES (1, 'hi'), (2, NULL);").unwrap_err();
        c.batch("DELETE FROM note; INSERT INTO note VALUES (1, 'hi'), (2, 'there');").unwrap();
        let shape = c.shape().unwrap();
        assert_eq!(shape.len(), 1, "neutron_migrations is left out");
        assert_eq!(shape[0].columns.iter().map(|c| (c.name.as_str(), c.nullable)).collect::<Vec<_>>(), [("id", false), ("body", false)]);
        let (cols, rows) = c.query("SELECT id, body FROM note ORDER BY id").unwrap();
        assert_eq!(cols, ["id", "body"]);
        assert_eq!(rows, [["1", "hi"], ["2", "there"]]);
        drop(c);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn relaxing_not_null_rebuilds_sqlite_tables_and_keeps_rows() {
        use neutron_core::migrate::{diff, render};
        use neutron_core::sql::Table;
        let table = |null: &str| Table {
            name: "booking".into(),
            columns: vec![
                ("id".into(), "id INTEGER PRIMARY KEY".into()),
                ("customer_id".into(), format!("\"customer_id\" INTEGER{null}")),
            ],
            constraints: vec!["FOREIGN KEY (\"customer_id\") REFERENCES \"user\" (id)".into()],
            indexes: vec![("booking_ix0".into(), "CREATE INDEX \"booking_ix0\" ON \"booking\" (\"customer_id\");".into())],
        };
        let (old, new) = (table(" NOT NULL"), table(""));
        let pg = render("t", &diff(std::slice::from_ref(&old), std::slice::from_ref(&new), Dialect::Postgres));
        assert!(pg.contains("ALTER TABLE \"booking\" ALTER COLUMN \"customer_id\" DROP NOT NULL;"), "{pg}");
        let sql = render("t", &diff(std::slice::from_ref(&old), std::slice::from_ref(&new), Dialect::Sqlite));

        let path = std::env::temp_dir().join(format!("neutron-rebuild-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = open_sqlite(&path).unwrap();
        c.batch("CREATE TABLE \"user\" (id INTEGER PRIMARY KEY); INSERT INTO \"user\" VALUES (1);").unwrap();
        c.batch(&old.create()).unwrap();
        // A table pointing at the rebuilt one keeps its rows and its key.
        c.batch("CREATE TABLE review (id INTEGER PRIMARY KEY, booking_id INTEGER NOT NULL REFERENCES booking (id)); INSERT INTO booking VALUES (7, 1); INSERT INTO review VALUES (1, 7);").unwrap();
        assert!(c.batch("INSERT INTO booking VALUES (8, NULL)").is_err());
        assert!(c.applied().unwrap().is_empty());
        c.apply("0002_customer_optional.sql", &sql).unwrap();
        c.batch("INSERT INTO booking VALUES (8, NULL)").unwrap();
        assert_eq!(c.query("SELECT count(*) FROM booking").unwrap().1, [["2"]]);
        assert_eq!(c.query("SELECT count(*) FROM review").unwrap().1, [["1"]]);
        assert!(c.query("PRAGMA foreign_key_check").unwrap().1.is_empty());
        assert!(c.batch("INSERT INTO review VALUES (2, 99)").is_err(), "foreign keys are on again");
        drop(c);
        let _ = std::fs::remove_file(&path);
    }

    /// Needs Docker: `cargo test -p neutron-gpui -- --ignored`.
    #[test]
    #[ignore]
    fn reads_the_shape_of_a_postgres_schema() {
        let mut c = scratch_pg().unwrap();
        c.batch("CREATE TABLE org (id BIGINT PRIMARY KEY, name TEXT NOT NULL);\n\
                 CREATE TABLE doc (id BIGINT PRIMARY KEY, org_id BIGINT NOT NULL REFERENCES org (id), title TEXT DEFAULT 'x');\n\
                 CREATE INDEX doc_org ON doc (org_id, title);").unwrap();
        let shape = c.shape().unwrap();
        c.drop_scratch();
        let doc = shape.iter().find(|t| t.name == "doc").unwrap();
        assert_eq!(doc.columns[2].nullable, true);
        assert_eq!(doc.columns[2].default.as_deref(), Some("'x'::text"));
        assert_eq!(doc.keys, ["(org_id) → org(id)"]);
        assert_eq!(doc.indexes, ["(org_id, title)"]);
    }
}
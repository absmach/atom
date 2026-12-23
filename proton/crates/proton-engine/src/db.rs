//! A real database to exercise the project on: a SQLite file or a Postgres
//! server. Migrations are applied once each and recorded as Atom does, in
//! `app_migrations`; seed files too, in `proton_seeds`.

use anyhow::{Context as _, Result};
use proton_core::sql::Dialect;
use sha2::{Digest as _, Sha256};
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
    let c =
        rusqlite::Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    c.execute_batch("PRAGMA foreign_keys = ON;")?;
    // The generated tables check patterns with it.
    crate::sandbox::add_regexp(&c)?;
    Ok(Conn::Sqlite(c, path.to_path_buf()))
}

/// Open the database at `url`, as Atom's `DATABASE_URL` names it, to look at:
/// it refuses every write.
pub fn open_read_only(url: &str) -> Result<Conn> {
    let Some(path) = url.strip_prefix("sqlite:") else {
        let mut c = connect_pg(url)?;
        c.batch("SET default_transaction_read_only = on")?;
        return Ok(c);
    };
    let path = Path::new(path.strip_prefix("//").unwrap_or(path));
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let c = rusqlite::Connection::open_with_flags(path, flags)
        .with_context(|| format!("opening {}", path.display()))?;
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
    let client = cfg
        .connect(postgres::NoTls)
        .context("connecting to Postgres")?;
    Ok(Conn::Pg(client, name))
}

/// SQLite's error for a bad statement quotes the whole script: keep what is
/// wrong and where.
fn short(e: rusqlite::Error) -> anyhow::Error {
    match e {
        rusqlite::Error::SqlInputError {
            msg, sql, offset, ..
        } => {
            let at = usize::try_from(offset).ok().and_then(|o| sql.get(o..));
            match at.and_then(|s| s.lines().next()).map(str::trim) {
                Some(near) if !near.is_empty() => {
                    let near: String = near.chars().take(80).collect();
                    anyhow::anyhow!("{msg}, near: {near}")
                }
                _ => anyhow::anyhow!(msg),
            }
        }
        e => e.into(),
    }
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
            Conn::Sqlite(c, _) => c.execute_batch(sql).map_err(short)?,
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
                        rows.push(
                            (0..r.len())
                                .map(|i| r.get(i).unwrap_or("NULL").to_string())
                                .collect(),
                        );
                    }
                }
                Ok((cols, rows))
            }
        }
    }

    /// The migrations already applied, with their checksums, as Atom records
    /// them: it goes on from here when it starts.
    pub fn applied(&mut self) -> Result<Vec<(String, String)>> {
        let (bytes, time) = match self.dialect() {
            Dialect::Postgres => ("BYTEA", "TIMESTAMPTZ NOT NULL DEFAULT now()"),
            Dialect::Sqlite => (
                "BLOB",
                "TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')",
            ),
        };
        self.ledger("app_migrations", bytes, time)
    }

    /// The seed files already loaded, with their checksums.
    pub fn seeded(&mut self) -> Result<Vec<(String, String)>> {
        match self.dialect() {
            Dialect::Postgres => self.ledger("proton_seeds", "BYTEA", "TIMESTAMPTZ DEFAULT now()"),
            Dialect::Sqlite => {
                self.ledger("proton_seeds", "BLOB", "TEXT DEFAULT CURRENT_TIMESTAMP")
            }
        }
    }

    fn ledger(&mut self, table: &str, bytes: &str, time: &str) -> Result<Vec<(String, String)>> {
        self.batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
               name TEXT PRIMARY KEY,
               checksum {bytes} NOT NULL,
               applied_at {time}
             )"
        ))?;
        let hex = match self.dialect() {
            Dialect::Postgres => "upper(encode(checksum, 'hex'))",
            Dialect::Sqlite => "hex(checksum)",
        };
        let rows = self.query(&format!("SELECT name, {hex} FROM {table} ORDER BY name"))?;
        Ok(rows
            .1
            .into_iter()
            .filter_map(|r| <[String; 2]>::try_from(r).ok())
            .map(|[name, sum]| (name, sum))
            .collect())
    }

    /// The statement that records the file called `name`, whose checksum is
    /// `sum`, in `table`.
    fn record(&self, table: &str, name: &str, sum: &str) -> String {
        let sum = match self.dialect() {
            Dialect::Postgres => format!("'\\x{sum}'"),
            Dialect::Sqlite => format!("x'{sum}'"),
        };
        let name = name.replace('\'', "''");
        format!("INSERT INTO {table} (name, checksum) VALUES ('{name}', {sum});")
    }

    /// Load one seed file and record it, together. Its parts run one by one:
    /// SQLite copies what is left of a script at each statement of it.
    pub fn seed(&mut self, seed: &crate::seeds::Script) -> Result<()> {
        let record = self.record("proton_seeds", &seed.name, &seed.sum);
        self.batch("BEGIN;")?;
        (seed.parts.iter().try_for_each(|sql| self.batch(sql)))
            .and_then(|()| self.batch(&format!("{record}\nCOMMIT;")))
            .with_context(|| format!("loading {}", seed.name))
            .inspect_err(|_| {
                let _ = self.batch("ROLLBACK;");
            })
    }

    /// Apply one migration and record it, together. One meant to run outside
    /// a transaction builds its indexes the plain way here.
    pub fn apply(&mut self, name: &str, sql: &str) -> Result<()> {
        let record = self.record("app_migrations", name, &checksum(sql));
        self.change(sql, &record)
            .with_context(|| format!("applying {name}"))
    }

    /// Follow a draft this database has to its version of now.
    pub fn follow(&mut self, step: &crate::draft::Step) -> Result<()> {
        let name = step.name.replace('\'', "''");
        let record = format!(
            "DELETE FROM app_migrations WHERE name = '{name}';\n{}",
            self.record("app_migrations", &step.name, &checksum(&step.text))
        );
        self.change(&step.sql, &record).with_context(|| {
            format!(
                "the database cannot follow the draft {}: reset it",
                step.name
            )
        })
    }

    /// Run a migration's `sql` and the statement that records it, together.
    fn change(&mut self, sql: &str, record: &str) -> Result<()> {
        let sql = proton_core::migrate::script(sql);
        // SQLite rebuilds tables to change columns; foreign keys must be off
        // meanwhile, which only takes effect outside a transaction.
        let sqlite = matches!(self, Conn::Sqlite(..));
        if sqlite {
            self.batch("PRAGMA foreign_keys = OFF;")?;
        }
        let r = self
            .batch(&format!("BEGIN;\n{sql}\n;\n{record}\nCOMMIT;"))
            .inspect_err(|_| {
                let _ = self.batch("ROLLBACK;");
            });
        if sqlite {
            self.batch("PRAGMA foreign_keys = ON;")?;
        }
        r
    }
}

pub use crate::catalog::{Column, Shape, TableShape};

/// An empty SQLite database in memory, to replay migrations into.
pub fn memory() -> Result<Conn> {
    let c = rusqlite::Connection::open_in_memory()?;
    crate::sandbox::add_regexp(&c)?;
    Ok(Conn::Sqlite(c, PathBuf::from(":memory:")))
}

/// A fresh schema in the local Postgres container (the one `proton test
/// --pg` uses), started when needed; drop it with [`Conn::drop_scratch`].
pub fn scratch_pg() -> Result<Conn> {
    let url = crate::pg::local_url().context("starting the local Postgres container")?;
    let mut c = connect_pg(&url)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let schema = format!("proton_shape_{}_{nanos}", std::process::id());
    c.batch(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema};"
    ))?;
    Ok(c)
}

impl Conn {
    /// The tables as they stand, read from the database's own catalog.
    pub fn shape(&mut self) -> Result<Shape> {
        let d = self.dialect();
        crate::catalog::shape(d, &mut |q| self.query(q))
    }

    /// The names of all there is, but Proton's own records.
    pub fn anything(&mut self) -> Result<Vec<String>> {
        let d = self.dialect();
        crate::catalog::anything(d, &mut |q| self.query(q))
    }

    pub fn indexes(&mut self) -> Result<Vec<crate::indexes::Found>> {
        let d = self.dialect();
        crate::catalog::indexes(d, &mut |q| self.query(q))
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
        .filter_map(|e| {
            Some((
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).ok()?,
            ))
        })
        .collect();
    out.sort();
    out
}

/// SHA-256 as Atom keeps it, in upper-case hex.
pub fn checksum(text: &str) -> String {
    format!("{:X}", Sha256::digest(text.as_bytes()))
}

/// Each file's name and checksum, as a ledger has them.
pub fn checksums(files: &[(String, String)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(n, t)| (n.clone(), checksum(t)))
        .collect()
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

    /// A table that gets a key, a default that is worked out or a condition is
    /// made anew: its rows, what refers to it and what reads it stay.
    #[test]
    fn a_table_is_rebuilt_around_its_rows() {
        let tables = |note: &str| {
            let c = proton_core::schema::compile(&[proton_core::Source {
                name: "schema/app.cedarschema".into(),
                text: format!(
                    r#"@tenant entity Shop {{ name: String }};
                       entity Folder {{ shop: Shop, name: String }};
                       @indexes("title") entity Note {{ shop: Shop, title: String{note} }};
                       entity Line {{ shop: Shop, @on_delete("cascade") note: Note }};"#
                ),
            }]);
            let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
            proton_core::sql::tables(&schema, Dialect::Sqlite)
        };
        let (old, new) = (tables(""), tables(", folder?: Folder, @created made: Long"));
        let mut db = memory().unwrap();
        let made: String = old.iter().map(|t| t.create()).collect();
        db.batch(&format!(
            "{made} CREATE VIEW titles AS SELECT title FROM note;
             INSERT INTO shop (id, name) VALUES (1, 'a'), (2, 'b');
             INSERT INTO folder (id, shop_id, name) VALUES (7, 1, 'f');
             INSERT INTO note (id, shop_id, title) VALUES (3, 1, 't');
             INSERT INTO line (id, shop_id, note_id) VALUES (4, 1, 3);"
        ))
        .unwrap();
        let changes = proton_core::migrate::diff(&old, &new, Dialect::Sqlite);
        assert!(changes.iter().all(|c| !c.commented), "{changes:?}");
        let sql: Vec<String> = changes.into_iter().map(|c| c.sql).collect();
        db.change(&sql.join("\n"), "SELECT 1;").unwrap();
        let mut one = |sql: &str| db.query(sql).unwrap().1[0][0].clone();
        assert_eq!(
            one("SELECT count(*) FROM line JOIN note ON note.id = note_id"),
            "1"
        );
        assert_eq!(one("SELECT title FROM titles"), "t");
        assert_eq!(one("SELECT made > 0 FROM note"), "1");
        assert_eq!(
            one("SELECT count(*) FROM sqlite_master WHERE name = 'note_title_ix'"),
            "1"
        );
        // The key holds, and within the tenant.
        assert!(db.batch("UPDATE note SET folder_id = 9").is_err());
        assert!(db.batch("UPDATE note SET folder_id = 7").is_ok());
        assert!(db.batch("UPDATE note SET shop_id = 2").is_err());
    }

    #[test]
    fn applies_migrations_once_and_runs_seeds() {
        let path =
            std::env::temp_dir().join(format!("proton-db-test-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = open_sqlite(&path).unwrap();
        let ddl = "CREATE TABLE note (id INTEGER PRIMARY KEY, body TEXT NOT NULL);";
        assert!(c.applied().unwrap().is_empty());
        c.apply("0001_init.sql", ddl).unwrap();
        let ran = [("0001_init.sql".to_string(), checksum(ddl))];
        assert_eq!(c.applied().unwrap(), ran);
        // A failing migration leaves nothing behind.
        assert!(c
            .apply("0002_bad.sql", "CREATE TABLE note (id INTEGER);")
            .is_err());
        assert_eq!(c.applied().unwrap(), ran);
        // Nor does a failing seed file.
        assert!(c.seeded().unwrap().is_empty());
        let seed = |second: &str| crate::seeds::Script {
            name: "1.toml".into(),
            sum: checksum("the file"),
            parts: vec![
                "INSERT INTO note VALUES (1, 'hi');".into(),
                format!("INSERT INTO note VALUES (2, {second});"),
            ],
        };
        c.seed(&seed("NULL")).unwrap_err();
        assert!(c.seeded().unwrap().is_empty());
        c.seed(&seed("'there'")).unwrap();
        assert_eq!(
            c.seeded().unwrap(),
            [("1.toml".to_string(), checksum("the file"))]
        );
        let shape = c.shape().unwrap();
        assert_eq!(shape.len(), 1, "the ledger is left out");
        assert_eq!(
            shape[0]
                .columns
                .iter()
                .map(|c| (c.name.as_str(), c.nullable))
                .collect::<Vec<_>>(),
            [("id", false), ("body", false)]
        );
        let (cols, rows) = c.query("SELECT id, body FROM note ORDER BY id").unwrap();
        assert_eq!(cols, ["id", "body"]);
        assert_eq!(rows, [["1", "hi"], ["2", "there"]]);
        drop(c);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sqlite_checks_patterns_and_names_the_mistake() {
        let mut c = memory().unwrap();
        c.batch("CREATE TABLE shop (slug TEXT CHECK (slug REGEXP '^[a-z-]+$'));")
            .unwrap();
        c.batch("INSERT INTO shop VALUES ('my-shop');").unwrap();
        assert!(c.batch("INSERT INTO shop VALUES ('My shop');").is_err());
        let e = c
            .batch("CREATE TABLE a (id INTEGER);\nSELECT missing FROM shop;\nSELECT 1;")
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "no such column: missing, near: missing FROM shop;"
        );
    }

    #[test]
    fn relaxing_not_null_rebuilds_sqlite_tables_and_keeps_rows() {
        use proton_core::migrate::{diff, render};
        use proton_core::sql::Table;
        let table = |null: &str| Table {
            name: "booking".into(),
            columns: vec![
                ("id".into(), "id INTEGER PRIMARY KEY".into()),
                (
                    "customer_id".into(),
                    format!("\"customer_id\" INTEGER{null}"),
                ),
            ],
            constraints: vec!["FOREIGN KEY (\"customer_id\") REFERENCES \"user\" (id)".into()],
            indexes: vec![(
                "booking_ix0".into(),
                "CREATE INDEX \"booking_ix0\" ON \"booking\" (\"customer_id\");".into(),
            )],
        };
        let (old, new) = (table(" NOT NULL"), table(""));
        let pg = render(
            "t",
            &diff(
                std::slice::from_ref(&old),
                std::slice::from_ref(&new),
                Dialect::Postgres,
            ),
        );
        assert!(
            pg.contains("ALTER TABLE \"booking\" ALTER COLUMN \"customer_id\" DROP NOT NULL;"),
            "{pg}"
        );
        let sql = render(
            "t",
            &diff(
                std::slice::from_ref(&old),
                std::slice::from_ref(&new),
                Dialect::Sqlite,
            ),
        );

        let path =
            std::env::temp_dir().join(format!("proton-rebuild-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = open_sqlite(&path).unwrap();
        c.batch("CREATE TABLE \"user\" (id INTEGER PRIMARY KEY); INSERT INTO \"user\" VALUES (1);")
            .unwrap();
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
        assert!(
            c.batch("INSERT INTO review VALUES (2, 99)").is_err(),
            "foreign keys are on again"
        );
        drop(c);
        let _ = std::fs::remove_file(&path);
    }

    /// Needs Docker: `cargo test -p proton-cli -- --ignored`.
    #[test]
    #[ignore]
    fn reads_the_shape_of_a_postgres_schema() {
        let mut c = scratch_pg().unwrap();
        c.batch("CREATE TABLE org (id BIGINT PRIMARY KEY, name TEXT NOT NULL);\n\
                 CREATE TABLE doc (id BIGINT PRIMARY KEY, org_id BIGINT NOT NULL REFERENCES org (id), title TEXT DEFAULT 'x');\n\
                 CREATE INDEX doc_org ON doc (org_id, title);\n\
                 CREATE INDEX doc_title ON doc USING hash (title);\n\
                 CREATE FUNCTION named() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.title := 'named'; RETURN NEW; END $$;\n\
                 CREATE TRIGGER doc_named BEFORE INSERT ON doc FOR EACH ROW EXECUTE FUNCTION named();\n\
                 ALTER TABLE doc DISABLE TRIGGER doc_named;").unwrap();
        let shape = c.shape().unwrap();
        let tables = crate::explore::tables(&mut c).unwrap();
        c.drop_scratch();
        let doc = shape.iter().find(|t| t.name == "doc").unwrap();
        assert!(doc.columns[2].nullable);
        assert_eq!(doc.columns[2].default.as_deref(), Some("'x'::text"));
        assert_eq!(doc.keys, ["(org_id) → org(id)"]);
        assert_eq!(doc.indexes, ["(org_id, title)", "hash (title)"]);
        // Foreign keys have triggers of their own, which nobody wrote.
        assert!(tables[1].triggers.is_empty());
        let [named] = &tables[0].triggers[..] else {
            panic!("{:?}", tables[0].triggers)
        };
        assert!(named.name == "doc_named" && !named.enabled && !named.built_in);
        assert!(named.definition.contains("BEFORE INSERT ON"));
        assert!((named.function.as_deref()).is_some_and(|f| f.contains("NEW.title := 'named'")));
    }
}

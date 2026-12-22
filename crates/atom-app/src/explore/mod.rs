//! The database as an administrator looks at it: its tables, and SQL of
//! their own on it. Nothing here asks who is asking; the caller must. What a
//! statement may do and how a table is described is shared with Proton
//! ([`proton_core::explore`]); this is the driver.
//!
//! A statement runs on a connection that is closed after it, since it may
//! leave settings behind, and for at most [`LONGEST`]. Unless it may write,
//! the database itself refuses to change anything for it.
//!
//! With [`Sight`]s it sees what they say of the tables, not the tables: on
//! its connection, a temporary view stands before each table it names.

mod postgres;
mod sqlite;

use futures_util::{Stream, StreamExt as _};
pub use proton_core::explore::{listed, Naming, Page, Query, SeenAs, Sight, Table, Tables};
use proton_core::{
    explore::{self as shared, Cells, Refusal, Veil, MOST_ROWS},
    sql::Dialect,
};
use sqlx::{Column as _, Either};

use atom_core::db::{Database, DbConn};

#[derive(Debug)]
pub enum Refused {
    /// It would change the database, or is several statements, and may not.
    Writes,
    /// What the database says is wrong with it.
    Statement(String),
    Database(sqlx::Error),
}

impl From<Refusal> for Refused {
    fn from(why: Refusal) -> Self {
        match why {
            Refusal::Writes => Self::Writes,
            Refusal::Statement(why) => Self::Statement(why),
        }
    }
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        let sqlx::Error::Database(d) = &e else {
            return Self::Database(e);
        };
        Refusal::of(d.code().as_deref(), d.message(), postgres::hint(&**d)).into()
    }
}

fn dialect(db: &Database) -> Dialect {
    match db {
        Database::Postgres(_) => Dialect::Postgres,
        Database::Sqlite(_) => Dialect::Sqlite,
    }
}

/// The tables, by name.
pub async fn tables(db: &Database) -> Result<Vec<Table>, sqlx::Error> {
    let mut conn = db.acquire().await?;
    let mut catalog: [Vec<Cells>; 5] = Default::default();
    for (rows, sql) in catalog.iter_mut().zip(shared::catalog(dialect(db))) {
        *rows = all(&mut conn, sql).await?;
    }
    let mut out = shared::tables(catalog, dialect(db));
    for sql in shared::counts(&out) {
        let rows = all(&mut conn, &sql).await?;
        shared::counted(&mut out, &rows);
    }
    Ok(out)
}

/// Run `sql`. Without `write` it is one statement that changes nothing, and
/// the answer starts after `skip` rows; with it, it may be several, and all
/// of them happen or none. With `sights` it only reads, and only those.
pub async fn run(
    db: &Database,
    sql: &str,
    write: bool,
    (skip, limit): (usize, usize),
    names: &[Naming],
    sights: Option<&[Sight]>,
) -> Result<Page, Refused> {
    let limit = limit.min(MOST_ROWS);
    if shared::verb(sql).is_empty() {
        return Err(Refused::Statement("there is no statement to run".into()));
    }
    let rows = (skip, limit);
    let Some(sights) = sights else {
        return run_past(db, sql, write, rows, names, None).await;
    };
    let relations = {
        let mut conn = db.acquire().await?;
        all(&mut conn, shared::relations(dialect(db))).await?
    };
    let veil = shared::veil(sights, (sql, write), relations, dialect(db))?;
    match run_past(db, sql, false, rows, names, Some(&veil)).await {
        Err(Refused::Writes) => Err(shared::only_reads().into()),
        page => page.map(|page| Page {
            unruled: veil.unruled,
            ..page
        }),
    }
}

async fn run_past(
    db: &Database,
    sql: &str,
    write: bool,
    rows: (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
    match db.acquire().await? {
        DbConn::Postgres(c) => postgres::run(c, sql, write, rows, names, veil).await,
        DbConn::Sqlite(c) => {
            let Database::Sqlite(at) = db else {
                unreachable!("a SQLite connection comes from a SQLite database")
            };
            sqlite::run(c, &at.location, sql, write, rows, names, veil).await
        }
    }
}

/// `limit` rows after `skip` of the last statement that gives any, or of
/// the only one when `only` that is wanted.
pub(super) async fn take<Q: Affected, R: sqlx::Row>(
    said: impl Stream<Item = Result<Either<Q, R>, sqlx::Error>> + Unpin,
    cells: fn(&R) -> Vec<Option<String>>,
    rows: (usize, usize),
    only: bool,
) -> Result<Page, sqlx::Error> {
    let mut taken = Taken::default();
    taken.take(said, cells, rows, only).await?;
    Ok(taken.page())
}

/// What the statements so far gave: the rows of the last with any, and what
/// all of them changed.
#[derive(Default)]
pub(super) struct Taken {
    page: Page,
    results: usize,
    changed: u64,
}

impl Taken {
    pub(super) async fn take<Q: Affected, R: sqlx::Row>(
        &mut self,
        mut said: impl Stream<Item = Result<Either<Q, R>, sqlx::Error>> + Unpin,
        cells: fn(&R) -> Vec<Option<String>>,
        (skip, limit): (usize, usize),
        only: bool,
    ) -> Result<(), sqlx::Error> {
        let (mut at, mut fresh) = (0, true);
        while let Some(next) = said.next().await {
            match next? {
                Either::Left(done) => {
                    self.results += 1;
                    self.changed += done.affected();
                    fresh = true;
                }
                Either::Right(row) => {
                    if std::mem::take(&mut fresh) {
                        at = 0;
                        self.page = Page {
                            columns: row.columns().iter().map(|c| c.name().into()).collect(),
                            ..Page::default()
                        };
                    }
                    at += 1;
                    if at > skip + limit {
                        self.page.more = true;
                    } else if at > skip {
                        self.page.rows.push(cells(&row));
                    }
                }
            }
            // What writes has to run to its end.
            if self.page.more && only {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn page(self) -> Page {
        // PostgreSQL counts the rows a `SELECT` gives too.
        let changed = (self.results < 2 || self.page.columns.is_empty()).then_some(self.changed);
        Page {
            changed,
            ..self.page
        }
    }
}

pub(super) trait Affected {
    fn affected(&self) -> u64;
}

/// Every row of a query of this module's own.
async fn all(conn: &mut DbConn, sql: &str) -> Result<Vec<Cells>, sqlx::Error> {
    if sql.is_empty() {
        return Ok(Vec::new());
    }
    match conn {
        DbConn::Postgres(c) => postgres::all(c, sql).await,
        DbConn::Sqlite(c) => sqlite::all(c, sql).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atom_core::config::DbPoolConfig;

    async fn shop() -> Database {
        let db = Database::connect("sqlite::memory:", &DbPoolConfig::default())
            .await
            .expect("a database in memory");
        let sql = "
            CREATE TABLE shop (id BLOB PRIMARY KEY, name TEXT NOT NULL);
            CREATE TABLE item (id INTEGER PRIMARY KEY, shop_id BLOB NOT NULL REFERENCES shop (id), price REAL, open BOOLEAN DEFAULT 1);
            CREATE INDEX item_price ON item (price);
            CREATE TRIGGER item_free AFTER INSERT ON item WHEN NEW.price IS NULL BEGIN UPDATE item SET price = 0 WHERE id = NEW.id; END;
            INSERT INTO shop VALUES (x'00000000000040008000000000000001', 'Acme'), (x'00000000000040008000000000000002', 'Bolt');
            INSERT INTO item (shop_id, price) SELECT id, 1.5 FROM shop;";
        run(&db, sql, true, (0, 10), &[], None)
            .await
            .expect("the shop");
        db
    }

    #[tokio::test]
    async fn the_tables_say_what_they_hold_and_name() {
        let tables = tables(&shop().await).await.expect("tables");
        let names: Vec<_> = tables.iter().map(|t| (t.name.as_str(), t.rows)).collect();
        assert_eq!(names, [("item", Some(2)), ("shop", Some(2))]);
        let shop = &tables[0].columns[1];
        assert_eq!(shop.references.as_deref(), Some("shop"));
        assert!(!shop.nullable && !shop.primary && tables[0].columns[0].primary);
        assert_eq!(tables[0].columns[3].default.as_deref(), Some("1"));
        assert_eq!(tables[0].indexes[0].name, "item_price");
        let trigger = &tables[0].triggers[0];
        assert!(trigger.name == "item_free" && trigger.enabled && !trigger.built_in);
        assert!(trigger.definition.contains("SET price = 0") && trigger.function.is_none());
        assert!(tables[1].triggers.is_empty());
    }

    #[tokio::test]
    async fn a_page_comes_as_text_with_the_names_of_records() {
        let of = Naming {
            column: "shop_id".into(),
            table: "shop".into(),
            label: "name".into(),
        };
        let sql = "SELECT * FROM item ORDER BY id; -- all";
        let page = run(&shop().await, sql, false, (1, 1), &[of], None).await;
        let page = page.expect("a page");
        assert_eq!(page.columns, ["id", "shop_id", "price", "open"]);
        let bolt = "00000000-0000-4000-8000-000000000002";
        let row: Vec<_> = page.rows[0].iter().map(|v| v.as_deref()).collect();
        assert_eq!(row, [Some("2"), Some(bolt), Some("1.5"), Some("1")]);
        assert_eq!(page.names["shop_id"][bolt].label, "Bolt");
        assert!(!page.more && page.changed.is_none());
    }

    #[tokio::test]
    async fn only_a_write_changes_anything() {
        let db = shop().await;
        for sql in [
            "DELETE FROM item",
            "WITH x AS (SELECT 1) DELETE FROM item RETURNING id",
            "SELECT 1; DELETE FROM item",
            "PRAGMA query_only = OFF",
            "/* SELECT */ DROP TABLE item",
        ] {
            let r = run(&db, sql, false, (0, 10), &[], None).await;
            assert!(matches!(r, Err(Refused::Writes)), "{sql}: {r:?}");
        }
        let r = run(
            &db,
            "DELETE FROM item; SELECT nope",
            true,
            (0, 10),
            &[],
            None,
        )
        .await;
        assert!(matches!(r, Err(Refused::Statement(_))), "{r:?}");
        // SQLite refuses a COMMIT of the batch's own, however it is hidden.
        let halfway =
            "CREATE TABLE kept (begin ATOMIC); INSERT INTO kept VALUES (1); COMMIT; SELECT nope";
        let r = run(&db, halfway, true, (0, 10), &[], None).await;
        assert!(
            matches!(&r, Err(Refused::Statement(m)) if m.contains("COMMIT")),
            "{r:?}"
        );
        let kept = "SELECT count(*) FROM sqlite_master WHERE name = 'kept'";
        let page = run(&db, kept, false, (0, 10), &[], None).await;
        assert_eq!(page.expect("a count").rows, [[Some("0".to_string())]]);
        let count = "SELECT count(*) FROM item";
        let page = run(&db, count, false, (0, 10), &[], None)
            .await
            .expect("a count");
        assert_eq!(page.rows, [[Some("2".to_string())]]);
        let page = run(&db, "DELETE FROM item", true, (0, 10), &[], None).await;
        assert_eq!(page.expect("deleted").changed, Some(2));
        let page = run(&db, "SELECT * FROM item", false, (0, 10), &[], None).await;
        let page = page.expect("an empty page");
        assert_eq!((page.rows.len(), page.columns.len()), (0, 4));
    }

    /// 100 rows of 100,000 the caller may see, through what it may see.
    #[tokio::test]
    #[ignore = "a measure, not a check"]
    async fn bench_a_page_of_many_visible_rows() {
        let db = shop().await;
        let fill =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000)
            INSERT INTO item (shop_id, price) SELECT x'00000000000040008000000000000001', i FROM n";
        run(&db, fill, true, (0, 10), &[], None).await.unwrap();
        let sights = [Sight {
            table: "item".into(),
            columns: vec!["id".into(), "shop_id".into(), "price".into()],
            sql: "SELECT id, shop_id, price FROM \"item\" WHERE price > 0".into(),
        }];
        let mut took = Vec::new();
        for _ in 0..9 {
            let t = std::time::Instant::now();
            let page = run(
                &db,
                "SELECT * FROM item",
                false,
                (0, 100),
                &[],
                Some(&sights),
            );
            assert_eq!(page.await.unwrap().rows.len(), 100);
            took.push(t.elapsed());
        }
        took.sort();
        eprintln!(
            "BENCH a page through the caller's view: median {:?}",
            took[4]
        );
    }

    #[tokio::test]
    async fn with_sights_it_sees_what_they_say_and_only_reads() {
        let db = shop().await;
        let sights = [Sight {
            table: "shop".into(),
            columns: vec!["id".into(), "name".into()],
            // It reads a table that is itself veiled.
            sql: "SELECT id, CASE WHEN EXISTS (SELECT 1 FROM item) THEN 'seen' END AS name FROM shop WHERE name = 'Acme'".into(),
        }];
        let ask = |sql: &'static str| run(&db, sql, false, (0, 10), &[], Some(&sights));
        let page = ask("SELECT s.name, i.id FROM Shop s LEFT JOIN \"item\" i ON i.shop_id = s.id");
        let page = page.await.expect("a page");
        assert_eq!(page.rows, [[Some("seen".to_string()), None]]);
        assert_eq!(page.unruled, ["item"]);
        let page = ask("SELECT 'item' -- item\n FROM shop").await;
        assert!(page.expect("no table but shop").unruled.is_empty());
        // However SQLite reads the name, the table is read only through the veil.
        for around in [
            "SELECT * FROM 'main' /* x */ . shop",
            "SELECT * FROM (SELECT * FROM 'main'.'shop')",
        ] {
            let r = ask(around).await;
            assert!(
                matches!(&r, Err(Refused::Statement(m)) if m.contains("through their rules")),
                "{around}: {r:?}"
            );
        }
        for around in ["SELECT * FROM main.shop", "SELECT * FROM \"main\" . shop"] {
            let r = ask(around).await;
            assert!(
                matches!(&r, Err(Refused::Statement(m)) if m.contains("main.")),
                "{r:?}"
            );
        }
        for (sql, write) in [
            ("DELETE FROM shop", false),
            ("DELETE FROM shop", true),
            ("DROP TABLE shop", false),
        ] {
            let r = run(&db, sql, write, (0, 10), &[], Some(&sights)).await;
            assert!(
                matches!(&r, Err(Refused::Statement(m)) if m.contains("only reads")),
                "{r:?}"
            );
        }
        // The connection, which is the database here, is as it was.
        let all = run(&db, "SELECT name FROM shop", false, (0, 10), &[], None).await;
        assert_eq!(all.expect("all").rows.len(), 2);
    }
}

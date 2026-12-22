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

use std::{ffi::CStr, ptr, time::Instant};

use futures_util::{Stream, StreamExt as _};
use libsqlite3_sys as ffi;
pub use proton_core::explore::{listed, Naming, Page, Query, SeenAs, Sight, Table, Tables};
use proton_core::{
    explore::{self as shared, Cells, Reading, Refusal, Veil, LONGEST, MOST_ROWS},
    sql::Dialect,
};
use sqlx::{
    postgres::{PgDatabaseError, PgRow},
    sqlite::SqliteRow,
    Column as _, Either, Executor as _, PgConnection, Row as _, SqliteConnection, Statement as _,
    TypeInfo as _, ValueRef as _,
};

use atom_core::db::{sqlite::SqliteLocation, Database, DbConn};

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
        let hint = d
            .try_downcast_ref::<PgDatabaseError>()
            .and_then(|p| p.hint());
        Refusal::of(d.code().as_deref(), d.message(), hint).into()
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
    let mut catalog: [Vec<Cells>; 4] = Default::default();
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
    let veil = shared::veil(sights, (sql, write), names, relations, dialect(db))?;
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
    (skip, limit): (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
    match db.acquire().await? {
        DbConn::Postgres(mut c) => {
            c.close_on_drop();
            // The views come first; from then on nothing may change.
            let access = match write || veil.is_some() {
                true => "READ WRITE",
                false => "READ ONLY",
            };
            let limits = LONGEST.as_millis();
            (&mut *c)
                .execute(&*format!(
                    "BEGIN {access}; SET LOCAL statement_timeout = {limits}"
                ))
                .await?;
            if write {
                let page = take((&mut *c).fetch_many(sql), pg, (0, limit), false).await?;
                (&mut *c).execute("COMMIT").await?;
                return Ok(page);
            }
            if let Some(veil) = veil {
                let put = format!("{}; SET TRANSACTION READ ONLY", veil.put);
                (&mut *c).execute(&*put).await?;
            }
            let mut page = read_pg(&mut c, sql, skip, limit).await?;
            for n in names {
                let Some(sql) = shared::naming(&page, n, Dialect::Postgres) else {
                    continue;
                };
                let found = (&mut *c).fetch_all(&*sql).await;
                let found = found.map(|rows| rows.iter().map(pg).collect());
                // Only the names are lost, and with the transaction the rest.
                let Ok(found) = found else { break };
                page.name(n, found);
            }
            Ok(page)
        }
        DbConn::Sqlite(mut c) => {
            let Database::Sqlite(at) = db else {
                unreachable!("a SQLite connection comes from a SQLite database")
            };
            // The database in memory is its connection.
            let memory = at.location == SqliteLocation::Memory;
            if !memory {
                c.close_on_drop();
            }
            let started = Instant::now();
            c.lock_handle()
                .await?
                .set_progress_handler(10_000, move || started.elapsed() < LONGEST);
            let page = async {
                if let Some(veil) = veil {
                    (&mut *c).execute(&*veil.put).await?;
                }
                match write {
                    true => write_lite(&mut c, sql, limit).await,
                    false => read_lite(&mut c, sql, (skip, limit), names).await,
                }
            }
            .await;
            if memory {
                c.lock_handle().await?.remove_progress_handler();
                (&mut *c).execute("PRAGMA query_only = OFF").await?;
                if let Some(veil) = veil {
                    (&mut *c).execute(&*veil.lift).await?;
                }
            }
            page
        }
    }
}

async fn read_pg(
    c: &mut PgConnection,
    sql: &str,
    skip: usize,
    limit: usize,
) -> Result<Page, Refused> {
    // Takes a single statement, so none can end the transaction.
    let one = match (&mut *c).prepare(sql).await {
        Err(sqlx::Error::Database(d)) if d.message().contains("multiple commands") => {
            return Err(Refused::Writes)
        }
        one => one?,
    };
    if let Some(Either::Right(1..)) | Some(Either::Left([_, ..])) = one.parameters() {
        let why = "write the values in place of $1, $2, …";
        return Err(Refused::Statement(why.into()));
    }
    let columns: Vec<String> = one.columns().iter().map(|c| c.name().into()).collect();
    let mut page = match shared::reading(sql, Dialect::Postgres) {
        Some(Reading::Paged) if !columns.is_empty() => {
            let open = format!("DECLARE page NO SCROLL CURSOR FOR {sql}");
            match (&mut *c).execute(&*open).await {
                // It is well formed, as it was prepared: a `WITH` that writes.
                Err(sqlx::Error::Database(d)) if d.code().as_deref() == Some("42601") => {
                    return Err(Refused::Writes)
                }
                opened => opened?,
            };
            if skip > 0 {
                let past = format!("MOVE FORWARD {skip} FROM page");
                (&mut *c).execute(&*past).await?;
            }
            let next = format!("FETCH {} FROM page", limit + 1);
            take((&mut *c).fetch_many(&*next), pg, (0, limit), true).await?
        }
        Some(Reading::Whole) => take((&mut *c).fetch_many(sql), pg, (0, MOST_ROWS), true).await?,
        _ => return Err(Refused::Writes),
    };
    page.columns = columns;
    page.changed = None;
    Ok(page)
}

async fn read_lite(
    c: &mut SqliteConnection,
    sql: &str,
    (skip, limit): (usize, usize),
    names: &[Naming],
) -> Result<Page, Refused> {
    let columns = reads(c, sql).await?.ok_or(Refused::Writes)?;
    (&mut *c).execute("PRAGMA query_only = ON").await?;
    let mut page = take((&mut *c).fetch_many(sql), lite, (skip, limit), true).await?;
    page.columns = columns;
    page.changed = None;
    for n in names {
        if let Some(sql) = shared::naming(&page, n, Dialect::Sqlite) {
            let found = (&mut *c).fetch_all(&*sql).await;
            let found = found.unwrap_or_default().iter().map(lite).collect();
            page.name(n, found);
        }
    }
    Ok(page)
}

async fn write_lite(c: &mut SqliteConnection, sql: &str, limit: usize) -> Result<Page, Refused> {
    (&mut *c).execute("BEGIN IMMEDIATE").await?;
    let page = async {
        let before = total_changes(c).await?;
        let mut page = take((&mut *c).fetch_many(sql), lite, (0, limit), false).await?;
        page.changed = Some(total_changes(c).await?.saturating_sub(before));
        (&mut *c).execute("COMMIT").await?;
        Ok(page)
    }
    .await;
    if page.is_err() {
        // Its own error is the one to tell; it may have ended it already.
        let _ = (&mut *c).execute("ROLLBACK").await;
    }
    page
}

async fn total_changes(c: &mut SqliteConnection) -> Result<u64, sqlx::Error> {
    let row = c.fetch_one("SELECT total_changes()").await?;
    Ok(row.try_get_unchecked::<i64, _>(0)?.unsigned_abs())
}

/// The columns of `sql` when it is one statement that only reads.
async fn reads(c: &mut SqliteConnection, sql: &str) -> Result<Option<Vec<String>>, Refused> {
    if shared::reading(sql, Dialect::Sqlite).is_none() {
        return Ok(None);
    }
    let length = i32::try_from(sql.len())
        .map_err(|_| Refused::Statement("the statement is too long".into()))?;
    let mut handle = c.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr();
    let mut stmt = ptr::null_mut();
    let mut tail = ptr::null();
    // SAFETY: the handle is locked, so `db` is open and used here alone.
    // SQLite reads `length` bytes of `sql`, and `tail` points into them. The
    // statement is finalized before it leaves, and its strings are copied.
    unsafe {
        let text = sql.as_ptr().cast();
        let code = ffi::sqlite3_prepare_v2(db, text, length, &mut stmt, &mut tail);
        if code != ffi::SQLITE_OK {
            let why = CStr::from_ptr(ffi::sqlite3_errmsg(db));
            return Err(Refused::Statement(why.to_string_lossy().into_owned()));
        }
        let read = usize::try_from(tail.cast::<u8>().offset_from(sql.as_ptr())).unwrap_or(0);
        let more = !shared::verb(&sql[read..]).is_empty();
        let count = ffi::sqlite3_column_count(stmt);
        let only = ffi::sqlite3_stmt_readonly(stmt) != 0 && count > 0 && !more;
        let columns = (0..count).map(|i| {
            let name = ffi::sqlite3_column_name(stmt, i);
            match name.is_null() {
                true => String::new(),
                false => CStr::from_ptr(name).to_string_lossy().into_owned(),
            }
        });
        let columns = columns.collect();
        ffi::sqlite3_finalize(stmt);
        Ok(only.then_some(columns))
    }
}

/// `limit` rows after `skip` of the last statement that gives any, or of
/// the only one when `only` that is wanted.
async fn take<Q: Affected, R: sqlx::Row>(
    mut said: impl Stream<Item = Result<Either<Q, R>, sqlx::Error>> + Unpin,
    cells: fn(&R) -> Vec<Option<String>>,
    (skip, limit): (usize, usize),
    only: bool,
) -> Result<Page, sqlx::Error> {
    let mut page = Page::default();
    let (mut at, mut results, mut changed, mut fresh) = (0, 0, 0, true);
    while let Some(next) = said.next().await {
        match next? {
            Either::Left(done) => {
                results += 1;
                changed += done.affected();
                fresh = true;
            }
            Either::Right(row) => {
                if std::mem::take(&mut fresh) {
                    at = 0;
                    page = Page {
                        columns: row.columns().iter().map(|c| c.name().into()).collect(),
                        ..Page::default()
                    };
                }
                at += 1;
                if at > skip + limit {
                    page.more = true;
                } else if at > skip {
                    page.rows.push(cells(&row));
                }
            }
        }
        // What writes has to run to its end.
        if page.more && only {
            break;
        }
    }
    // PostgreSQL counts the rows a `SELECT` gives too.
    page.changed = (results < 2 || page.columns.is_empty()).then_some(changed);
    Ok(page)
}

trait Affected {
    fn affected(&self) -> u64;
}

impl Affected for sqlx::postgres::PgQueryResult {
    fn affected(&self) -> u64 {
        self.rows_affected()
    }
}

impl Affected for sqlx::sqlite::SqliteQueryResult {
    fn affected(&self) -> u64 {
        self.rows_affected()
    }
}

/// Every row of a query of this module's own.
async fn all(conn: &mut DbConn, sql: &str) -> Result<Vec<Vec<Option<String>>>, sqlx::Error> {
    if sql.is_empty() {
        return Ok(Vec::new());
    }
    Ok(match conn {
        DbConn::Postgres(c) => {
            let rows = (&mut **c).fetch_all(sql).await?;
            rows.iter().map(pg).collect()
        }
        DbConn::Sqlite(c) => {
            let rows = (&mut **c).fetch_all(sql).await?;
            rows.iter().map(lite).collect()
        }
    })
}

/// The values of a row that came as text, as unprepared statements give it.
fn pg(row: &PgRow) -> Vec<Option<String>> {
    let cell = |i| {
        let value = row.try_get_raw(i).ok().filter(|v| !v.is_null())?;
        Some(shared::cut(value.as_str().ok()?))
    };
    (0..row.len()).map(cell).collect()
}

fn lite(row: &SqliteRow) -> Vec<Option<String>> {
    let cell = |i| {
        let value = row.try_get_raw(i).ok().filter(|v| !v.is_null())?;
        let kind = value.type_info().name().to_string();
        match kind.as_str() {
            "INTEGER" => row
                .try_get_unchecked::<i64, _>(i)
                .ok()
                .map(|n| n.to_string()),
            "REAL" => row
                .try_get_unchecked::<f64, _>(i)
                .ok()
                .map(|n| n.to_string()),
            "BLOB" => row.try_get_unchecked::<&[u8], _>(i).ok().map(shared::blob),
            _ => row.try_get_unchecked::<&str, _>(i).ok().map(shared::cut),
        }
    };
    (0..row.len()).map(cell).collect()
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

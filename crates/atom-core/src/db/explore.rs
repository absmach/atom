//! The database as an administrator looks at it: its tables, and SQL of
//! their own on it. Nothing here asks who is asking; the caller must.
//!
//! A statement runs on a connection that is closed after it, since it may
//! leave settings behind, and for at most [`LONGEST`]. Unless it may write,
//! the database itself refuses to change anything for it.
//!
//! With [`Sight`]s it sees what they say of the tables, not the tables: on
//! its connection, a temporary view stands before each table it names.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::CStr,
    iter::Peekable,
    ptr,
    str::Chars,
    time::{Duration, Instant},
};

use futures_util::{Stream, StreamExt as _};
use libsqlite3_sys as ffi;
use serde::{Deserialize, Serialize};
use sqlx::{
    postgres::{PgDatabaseError, PgRow},
    sqlite::SqliteRow,
    Column as _, Either, Executor as _, PgConnection, Row as _, SqliteConnection, Statement as _,
    TypeInfo as _, ValueRef as _,
};
use uuid::Uuid;

use super::{sqlite::SqliteLocation, Database, DbConn};

/// How long a statement may take.
pub const LONGEST: Duration = Duration::from_secs(10);
/// The most rows of one answer.
pub const MOST_ROWS: usize = 1000;
/// The most characters of one value.
const MOST_TEXT: usize = 20_000;
/// A PostgreSQL table larger than this is not counted, but estimated.
const COUNTED_BYTES: i64 = 16 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Table {
    pub name: String,
    pub rows: Option<i64>,
    /// `rows` is what PostgreSQL last estimated.
    pub estimated: bool,
    pub columns: Vec<Column>,
    pub checks: Vec<String>,
    pub indexes: Vec<Index>,
}

#[derive(Debug, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub primary: bool,
    /// The table whose record it names.
    pub references: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Index {
    pub name: String,
    pub definition: String,
    pub unique: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Page {
    pub columns: Vec<String>,
    /// As text; `None` is NULL.
    pub rows: Vec<Vec<Option<String>>>,
    /// There are more after these.
    pub more: bool,
    /// How many rows it changed, where it may and that is known.
    pub changed: Option<u64>,
    /// What the records are called that a column names: by column, then id.
    pub names: HashMap<String, HashMap<String, Name>>,
    /// Tables the statement names that no [`Sight`] is about: it saw them empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unruled: Vec<String>,
}

/// What there is to see of `table`: what `sql` gives, with the `columns` it
/// says of it, and NULL in any other.
#[derive(Clone, Debug)]
pub struct Sight {
    pub table: String,
    pub columns: Vec<String>,
    pub sql: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Name {
    pub table: String,
    pub label: String,
}

/// The records of `table` that `column` of an answer names are called by
/// their `label`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Naming {
    pub column: String,
    pub table: String,
    pub label: String,
}

#[derive(Debug)]
pub enum Refused {
    /// It would change the database, or is several statements, and may not.
    Writes,
    /// What the database says is wrong with it.
    Statement(String),
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        let sqlx::Error::Database(d) = &e else {
            return Self::Database(e);
        };
        match d.code().as_deref() {
            // A read-only transaction, or a cursor over a `WITH` that writes.
            Some("25006") => return Self::Writes,
            Some("0A000") if d.message().contains("data-modifying") => return Self::Writes,
            // PostgreSQL's statement timeout, and SQLite's interrupt.
            Some("57014" | "9") => {
                return Self::Statement(format!("stopped after {} seconds", LONGEST.as_secs()))
            }
            _ => {}
        }
        let hint = d
            .try_downcast_ref::<PgDatabaseError>()
            .and_then(|p| p.hint());
        Self::Statement(match hint {
            Some(hint) => format!("{} ({hint})", d.message()),
            None => d.message().to_string(),
        })
    }
}

/// The tables, by name.
pub async fn tables(db: &Database) -> Result<Vec<Table>, sqlx::Error> {
    let mut conn = db.acquire().await?;
    let mut out: Vec<Table> = Vec::new();
    for mut r in all(&mut conn, columns_sql(db)).await? {
        let mut next = || r.remove(0);
        let name = next().unwrap_or_default();
        let column = Column {
            name: next().unwrap_or_default(),
            ty: next().unwrap_or_default(),
            nullable: yes(&next()),
            default: next(),
            primary: yes(&next()),
            references: next(),
        };
        match out.last_mut().filter(|t| t.name == name) {
            Some(t) => t.columns.push(column),
            None => out.push(Table {
                name,
                rows: None,
                estimated: false,
                columns: vec![column],
                checks: Vec::new(),
                indexes: Vec::new(),
            }),
        }
    }
    let at: HashMap<String, usize> = (out.iter().enumerate())
        .map(|(i, t)| (t.name.clone(), i))
        .collect();
    for r in all(&mut conn, indexes_sql(db)).await? {
        let [Some(table), Some(name), Some(definition), unique] = &r[..] else {
            continue;
        };
        if let Some(&i) = at.get(table) {
            out[i].indexes.push(Index {
                name: name.clone(),
                definition: definition.clone(),
                unique: yes(unique),
            });
        }
    }
    if let DbConn::Postgres(_) = conn {
        for r in all(&mut conn, PG_CHECKS).await? {
            if let [Some(table), Some(check)] = &r[..] {
                if let Some(&i) = at.get(table) {
                    out[i].checks.push(check.clone());
                }
            }
        }
        for r in all(&mut conn, PG_SIZES).await? {
            let [Some(table), Some(estimate), Some(bytes)] = &r[..] else {
                continue;
            };
            let (estimate, bytes) = (estimate.parse::<i64>(), bytes.parse::<i64>());
            let large = bytes.is_ok_and(|b| b > COUNTED_BYTES);
            if let (Some(&i), true) = (at.get(table), large) {
                out[i].estimated = true;
                out[i].rows = estimate.ok().filter(|n| *n >= 0);
            }
        }
    }
    let count: Vec<String> = (out.iter().enumerate())
        .filter(|(_, t)| !t.estimated)
        .map(|(i, t)| format!("SELECT {i}, count(*) FROM {}", ident(&t.name)))
        .collect();
    // SQLite takes at most 500 of these at once.
    for some in count.chunks(200) {
        for r in all(&mut conn, &some.join(" UNION ALL ")).await? {
            if let [Some(i), Some(n)] = &r[..] {
                if let Some(t) = i.parse::<usize>().ok().and_then(|i| out.get_mut(i)) {
                    t.rows = n.parse().ok();
                }
            }
        }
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
    if verb(sql).is_empty() {
        return Err(Refused::Statement("there is no statement to run".into()));
    }
    let rows = (skip, limit);
    let Some(sights) = sights else {
        return run_past(db, sql, write, rows, names, None).await;
    };
    let only = || {
        let why = "as someone else, SQL only reads: a write would go past their rules";
        Refused::Statement(why.into())
    };
    // PostgreSQL would speak of the view it finds before the table.
    if write || ["insert", "update", "delete", "merge"].contains(&verb(sql).as_str()) {
        return Err(only());
    }
    let veil = veil(db, sights, sql, names).await?;
    match run_past(db, sql, false, rows, names, Some(&veil)).await {
        Err(Refused::Writes) => Err(only()),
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
                let Some(sql) = naming(&page, n, literal_pg) else {
                    continue;
                };
                let found = (&mut *c).fetch_all(&*sql).await;
                let found = found.map(|rows| rows.iter().map(pg).collect());
                // Only the names are lost, and with the transaction the rest.
                let Ok(found) = found else { break };
                named(&mut page, n, found);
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

/// The views that stand before the tables a statement names.
struct Veil {
    put: String,
    /// Takes them away again, where the connection stays.
    lift: String,
    unruled: Vec<String>,
}

async fn veil(
    db: &Database,
    sights: &[Sight],
    sql: &str,
    names: &[Naming],
) -> Result<Veil, Refused> {
    let mut conn = db.acquire().await?;
    let (relations, temp) = match db {
        // What a table gives is worked out as it is read, or, on SQLite,
        // once: a view there would read the views and not the tables.
        Database::Postgres(_) => (PG_RELATIONS, "VIEW"),
        Database::Sqlite(_) => (LITE_RELATIONS, "TABLE"),
    };
    let mut there: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut home = String::new();
    for r in all(&mut conn, relations).await? {
        if let [Some(schema), Some(table), Some(column), Some(ty)] = &r[..] {
            home.clone_from(schema);
            let columns = there.entry(table.clone()).or_default();
            columns.push((column.clone(), ty.clone()));
        }
    }
    let said = words(sql);
    if said
        .iter()
        .any(|(w, of)| *of && w.eq_ignore_ascii_case(&home))
    {
        return Err(Refused::Statement(format!(
            "as someone else, name a table without `{home}.`: with it, the statement would go past their rules"
        )));
    }
    let stated = |t: &str| said.iter().any(|(w, _)| w.eq_ignore_ascii_case(t));
    let named = |t: &str| stated(t) || names.iter().any(|n| n.table == t);
    let (mut first, mut then, mut lift, mut unruled) = (vec![], vec![], vec![], vec![]);
    for (i, (table, columns)) in there.iter().enumerate().filter(|(_, (t, _))| named(t)) {
        let sight = sights.iter().find(|s| s.table == *table);
        let select: Vec<String> = (columns.iter())
            .map(|(name, ty)| {
                let column = ident(name);
                match sight.is_some_and(|s| s.columns.contains(name)) {
                    true => format!("r.{column}"),
                    false if ty.is_empty() => format!("NULL AS {column}"),
                    false => format!("CAST(NULL AS {ty}) AS {column}"),
                }
            })
            .collect();
        let select = select.join(", ");
        let rows = match sight {
            Some(s) => format!("SELECT {select} FROM ({}) r", s.sql),
            None => format!("SELECT {select} WHERE 1 = 0"),
        };
        if sight.is_none() && stated(table) {
            unruled.push(table.clone());
        }
        // All of them read the tables before any takes a table's name.
        first.push(format!("CREATE TEMP {temp} veil_{i} AS {rows}"));
        let table = ident(table);
        then.push(format!(
            "CREATE TEMP VIEW {table} AS SELECT * FROM veil_{i}"
        ));
        lift.push(format!(
            "DROP VIEW IF EXISTS temp.{table}; DROP TABLE IF EXISTS temp.veil_{i}"
        ));
    }
    first.append(&mut then);
    // Never nothing, which a database may not take for a statement.
    first.push("SELECT 1".into());
    lift.push("SELECT 1".into());
    Ok(Veil {
        put: first.join("; "),
        lift: lift.join("; "),
        unruled,
    })
}

/// The words of `sql` outside its strings and comments, names in quotes
/// among them, and whether a dot follows each.
fn words(sql: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut chars = sql.chars().peekable();
    // Past the closing `end`, which doubled stands for itself.
    fn quoted(chars: &mut Peekable<Chars>, end: char) -> String {
        let mut text = String::new();
        while let Some(c) = chars.next() {
            if c == end && chars.next_if_eq(&end).is_none() {
                break;
            }
            text.push(c);
        }
        text
    }
    // Whether a word was the last thing, but for blanks and comments.
    let mut after = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                quoted(&mut chars, c);
            }
            '-' if chars.next_if_eq(&'-').is_some() => {
                chars.by_ref().take_while(|c| *c != '\n').for_each(drop);
                continue;
            }
            '/' if chars.next_if_eq(&'*').is_some() => {
                while let Some(c) = chars.next() {
                    if c == '*' && chars.next_if_eq(&'/').is_some() {
                        break;
                    }
                }
                continue;
            }
            '.' if after => {
                if let Some(last) = out.last_mut() {
                    last.1 = true;
                }
            }
            // SQLite takes the marks of others too.
            '"' | '`' => out.push((quoted(&mut chars, c), false)),
            '[' => out.push((quoted(&mut chars, ']'), false)),
            c if c.is_alphanumeric() || c == '_' => {
                let mut word = c.to_string();
                while let Some(c) = chars.next_if(|c| c.is_alphanumeric() || "_$".contains(*c)) {
                    word.push(c);
                }
                out.push((word, false));
            }
            c if c.is_whitespace() => continue,
            _ => {}
        }
        after = !matches!(c, '\'' | '.') && (c.is_alphanumeric() || "_\"`[".contains(c));
    }
    out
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
    let mut page = match verb(sql).as_str() {
        "select" | "values" | "table" | "with" if !columns.is_empty() => {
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
        "explain" | "show" => take((&mut *c).fetch_many(sql), pg, (0, MOST_ROWS), true).await?,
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
        if let Some(sql) = naming(&page, n, literal_lite) {
            let found = (&mut *c).fetch_all(&*sql).await;
            let found = found.unwrap_or_default().iter().map(lite).collect();
            named(&mut page, n, found);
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
    if !["select", "values", "with", "explain", "pragma"].contains(&verb(sql).as_str()) {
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
        let more = !verb(&sql[read..]).is_empty();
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
        Some(short(value.as_str().ok()?))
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
            "BLOB" => {
                let bytes = row.try_get_unchecked::<&[u8], _>(i).ok()?;
                Some(match Uuid::from_slice(bytes) {
                    Ok(id) => id.to_string(),
                    Err(_) => short(&format!("x'{}'", hex::encode(bytes))),
                })
            }
            _ => row.try_get_unchecked::<&str, _>(i).ok().map(short),
        }
    };
    (0..row.len()).map(cell).collect()
}

fn short(text: &str) -> String {
    match text.char_indices().nth(MOST_TEXT) {
        Some((end, _)) => format!(
            "{}… ({} characters in all)",
            &text[..end],
            text.chars().count()
        ),
        None => text.to_string(),
    }
}

/// The query for what the records are called that `n` is about.
fn naming(page: &Page, n: &Naming, literal: fn(&str) -> String) -> Option<String> {
    let at = page.columns.iter().position(|c| *c == n.column)?;
    let mut ids: Vec<&str> = page.rows.iter().filter_map(|r| r[at].as_deref()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return None;
    }
    let ids: Vec<String> = ids.into_iter().map(literal).collect();
    let (label, table) = (ident(&n.label), ident(&n.table));
    let ids = ids.join(", ");
    Some(format!(
        "SELECT id, {label} FROM {table} WHERE id IN ({ids})"
    ))
}

fn named(page: &mut Page, n: &Naming, found: Vec<Vec<Option<String>>>) {
    let names = page.names.entry(n.column.clone()).or_default();
    for mut r in found {
        if let (Some(Some(label)), Some(Some(id))) = (r.pop(), r.pop()) {
            let table = n.table.clone();
            names.insert(id, Name { table, label });
        }
    }
}

fn literal_pg(value: &str) -> String {
    // What a backslash means then does not depend on a setting.
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

/// An id that reads as a UUID may be kept as its bytes, or as text.
fn literal_lite(value: &str) -> String {
    let text = format!("'{}'", value.replace('\'', "''"));
    match Uuid::parse_str(value) {
        Ok(id) => format!("x'{}', {text}", id.simple()),
        Err(_) if value.parse::<i64>().is_ok() => format!("{value}, {text}"),
        Err(_) => text,
    }
}

fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn yes(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("t" | "1" | "true"))
}

/// The first word of a statement, past its comments; empty when there is
/// none.
fn verb(sql: &str) -> String {
    let blank = |c: char| c.is_whitespace() || c == ';' || c == '(';
    let mut rest = sql.trim_start_matches(blank);
    loop {
        rest = match (rest.strip_prefix("--"), rest.strip_prefix("/*")) {
            (Some(r), _) => r.split_once('\n').map_or("", |r| r.1),
            (_, Some(r)) => r.split_once("*/").map_or("", |r| r.1),
            _ => break,
        }
        .trim_start_matches(blank);
    }
    let end = rest.find(|c: char| !c.is_ascii_alphabetic());
    match end {
        // Not a word: the database says what is wrong with it.
        Some(0) => "?".into(),
        end => rest[..end.unwrap_or(rest.len())].to_lowercase(),
    }
}

fn columns_sql(db: &Database) -> &'static str {
    match db {
        Database::Postgres(_) => PG_COLUMNS,
        Database::Sqlite(_) => LITE_COLUMNS,
    }
}

fn indexes_sql(db: &Database) -> &'static str {
    match db {
        Database::Postgres(_) => PG_INDEXES,
        Database::Sqlite(_) => LITE_INDEXES,
    }
}

/// A foreign key over several columns names the record by the one that holds
/// its id.
const PG_COLUMNS: &str = "
SELECT t.relname, a.attname, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull,
       pg_get_expr(d.adbin, d.adrelid),
       EXISTS (SELECT FROM pg_index x WHERE x.indrelid = t.oid AND x.indisprimary AND a.attnum = ANY (x.indkey)),
       (SELECT r.relname FROM pg_constraint f
          JOIN pg_class r ON r.oid = f.confrelid
          CROSS JOIN LATERAL unnest(f.conkey, f.confkey) AS k (mine, theirs)
          JOIN pg_attribute o ON o.attrelid = f.confrelid AND o.attnum = k.theirs
         WHERE f.contype = 'f' AND f.conrelid = t.oid AND k.mine = a.attnum AND o.attname = 'id'
         ORDER BY f.oid LIMIT 1)
  FROM pg_class t
  JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped
  LEFT JOIN pg_attrdef d ON d.adrelid = t.oid AND d.adnum = a.attnum
 WHERE t.relnamespace = current_schema()::regnamespace AND t.relkind IN ('r', 'p') AND NOT t.relispartition
 ORDER BY t.relname, a.attnum";

/// What a statement can read by name: tables and views, with their columns.
const PG_RELATIONS: &str = "
SELECT current_schema(), t.relname, a.attname, format_type(a.atttypid, a.atttypmod)
  FROM pg_class t
  JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped
 WHERE t.relnamespace = current_schema()::regnamespace AND t.relkind IN ('r', 'p', 'v', 'm')
 ORDER BY t.relname, a.attnum";

const LITE_RELATIONS: &str = "
SELECT 'main', t.name, c.name, lower(c.type)
  FROM sqlite_master t JOIN pragma_table_info(t.name) c
 WHERE t.type IN ('table', 'view') AND t.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
 ORDER BY t.name, c.cid";

const PG_INDEXES: &str = "
SELECT t.relname, i.relname, pg_get_indexdef(i.oid), x.indisunique
  FROM pg_index x
  JOIN pg_class t ON t.oid = x.indrelid
  JOIN pg_class i ON i.oid = x.indexrelid
 WHERE t.relnamespace = current_schema()::regnamespace
 ORDER BY 1, NOT x.indisprimary, 2";

const PG_CHECKS: &str = "
SELECT t.relname, pg_get_constraintdef(c.oid)
  FROM pg_constraint c JOIN pg_class t ON t.oid = c.conrelid
 WHERE c.contype = 'c' AND t.relnamespace = current_schema()::regnamespace
 ORDER BY 1, c.conname";

const PG_SIZES: &str = "
SELECT relname, reltuples::bigint, pg_table_size(oid)
  FROM pg_class
 WHERE relnamespace = current_schema()::regnamespace AND relkind IN ('r', 'p')";

const LITE_COLUMNS: &str = "
SELECT t.name, c.name, lower(c.type), c.\"notnull\" = 0 AND c.pk = 0, c.dflt_value, c.pk > 0,
       (SELECT f.\"table\" FROM pragma_foreign_key_list(t.name) f
         WHERE f.\"from\" = c.name AND coalesce(f.\"to\", 'id') = 'id' LIMIT 1)
  FROM sqlite_master t JOIN pragma_table_info(t.name) c
 WHERE t.type = 'table' AND t.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
 ORDER BY t.name, c.cid";

const LITE_INDEXES: &str = "
SELECT t.name, i.name,
       coalesce((SELECT sql FROM sqlite_master WHERE type = 'index' AND name = i.name),
                (SELECT 'UNIQUE (' || group_concat(name, ', ') || ')'
                   FROM (SELECT name FROM pragma_index_info(i.name) ORDER BY seqno))),
       i.\"unique\"
  FROM sqlite_master t JOIN pragma_index_list(t.name) i
 WHERE t.type = 'table'
 ORDER BY t.name, i.origin <> 'pk', i.name";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DbPoolConfig;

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

    #[test]
    fn words_are_what_is_not_text() {
        let sql = "SELECT a.b, 'c''d.' FROM \"e\"\"f\" . g -- h\n/* i. */ , [j]";
        let said = words(sql);
        let said: Vec<_> = said.iter().map(|(w, of)| (w.as_str(), *of)).collect();
        assert_eq!(
            said,
            [
                ("SELECT", false),
                ("a", true),
                ("b", false),
                ("FROM", false),
                ("e\"f", true),
                ("g", false),
                ("j", false)
            ]
        );
    }

    #[test]
    fn a_verb_is_found_past_comments() {
        assert_eq!(verb(" -- one\n/* two */ (Select 1)"), "select");
        assert_eq!(verb("; -- nothing"), "");
        assert_eq!(verb("1"), "?");
    }
}

//! The explorer on SQLite.

use std::{ffi::CStr, ptr, time::Instant};

use atom_core::db::sqlite::SqliteLocation;
use libsqlite3_sys as ffi;
use proton_core::explore::{self as shared, Cells, Naming, Page, Veil, LONGEST};
use proton_core::sql::Dialect;
use sqlx::{
    pool::PoolConnection,
    sqlite::{SqliteQueryResult, SqliteRow},
    Executor as _, Row as _, Sqlite, SqliteConnection, TypeInfo as _, ValueRef as _,
};

use super::{take, Affected, Refused};

/// Run `sql` as [`super::run`] says, on a connection of its own, or on the
/// database's one when it is in memory.
pub(super) async fn run(
    mut c: PoolConnection<Sqlite>,
    at: &SqliteLocation,
    sql: &str,
    write: bool,
    (skip, limit): (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
    // The database in memory is its connection.
    let memory = *at == SqliteLocation::Memory;
    if !memory {
        c.close_on_drop();
    }
    let started = Instant::now();
    c.lock_handle()
        .await?
        .set_progress_handler(10_000, move || started.elapsed() < LONGEST);
    let page = async {
        if let Some(veil) = veil {
            probe(&mut c, sql, veil).await?;
            (&mut *c).execute(&*veil.put).await?;
        }
        match write {
            true => write_lite(&mut c, sql, limit).await,
            false => read_lite(&mut c, sql, (skip, limit), names).await,
        }
    }
    .await;
    if memory {
        allow(&mut c, None).await?;
        c.lock_handle().await?.remove_progress_handler();
        (&mut *c).execute("PRAGMA query_only = OFF").await?;
        if let Some(veil) = veil {
            (&mut *c).execute(&*veil.lift).await?;
        }
    }
    page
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
        allow(c, Some(Rule::Batch)).await?;
        let page = take((&mut *c).fetch_many(sql), lite, (0, limit), false).await;
        allow(c, None).await?;
        let mut page = page?;
        page.changed = Some(total_changes(c).await?.saturating_sub(before));
        (&mut *c).execute("COMMIT").await?;
        Ok(page)
    }
    .await;
    if page.is_err() {
        let _ = allow(c, None).await;
        // Its own error is the one to tell; it may have ended it already.
        let _ = (&mut *c).execute("ROLLBACK").await;
    }
    page
}

/// What SQLite lets a person's statements do, decided as it reads each.
#[derive(Clone, Copy)]
enum Rule {
    /// A batch runs in Atom's transaction: none of its own.
    Batch,
    /// As someone else, read with the veil's probe: no table of `main`.
    Probe,
}

unsafe extern "C" fn batch(
    _: *mut std::ffi::c_void,
    action: i32,
    _: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
) -> i32 {
    match action {
        ffi::SQLITE_TRANSACTION => ffi::SQLITE_DENY,
        _ => ffi::SQLITE_OK,
    }
}

unsafe extern "C" fn probe_read(
    _: *mut std::ffi::c_void,
    action: i32,
    table: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
    database: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
) -> i32 {
    if action != ffi::SQLITE_READ {
        return ffi::SQLITE_OK;
    }
    // SAFETY: SQLite passes null or a string that lives through the call.
    let text = |p: *const std::ffi::c_char| unsafe {
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy())
    };
    let table = text(table).unwrap_or_default();
    match shared::probed_read(text(database).as_deref(), &table) {
        true => ffi::SQLITE_OK,
        false => ffi::SQLITE_DENY,
    }
}

/// Read `sql` with views of the veil's names that read nothing, and SQLite
/// refusing any table of `main`: what it reads there it names itself, past
/// the veil. SQLite tells, as it reads the names, whatever way they are
/// written. The probe goes again either way.
async fn probe(c: &mut SqliteConnection, sql: &str, veil: &Veil) -> Result<(), Refused> {
    (&mut *c).execute(&*veil.probe).await?;
    let read = async {
        allow(c, Some(Rule::Probe)).await?;
        let read = reads(c, sql).await;
        allow(c, None).await?;
        read
    }
    .await;
    (&mut *c).execute(&*veil.lift).await?;
    match read {
        // SQLite's word for what its authorizer refused.
        Err(Refused::Statement(why)) if why.contains("prohibited") => {
            Err(shared::past_veil(&why).into())
        }
        r => r.map(drop),
    }
}

/// Let SQLite hold the statements read from now on to `rule`, or to nothing.
/// Setting it again has SQLite read its prepared statements anew.
async fn allow(c: &mut SqliteConnection, rule: Option<Rule>) -> Result<(), sqlx::Error> {
    let mut handle = c.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr();
    let hook = rule.map(|r| match r {
        Rule::Batch => batch as unsafe extern "C" fn(_, _, _, _, _, _) -> _,
        Rule::Probe => probe_read,
    });
    // SAFETY: the handle is locked, so `db` is open and used here alone; the
    // hooks are plain functions that keep nothing.
    unsafe { ffi::sqlite3_set_authorizer(db, hook, ptr::null_mut()) };
    Ok(())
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

/// Every row of `sql`.
pub(super) async fn all(c: &mut SqliteConnection, sql: &str) -> Result<Vec<Cells>, sqlx::Error> {
    let rows = c.fetch_all(sql).await?;
    Ok(rows.iter().map(lite).collect())
}

impl Affected for SqliteQueryResult {
    fn affected(&self) -> u64 {
        self.rows_affected()
    }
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

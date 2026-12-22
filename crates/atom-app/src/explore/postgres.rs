//! The explorer on PostgreSQL.

use proton_core::explore::{
    self as shared, Cells, Naming, Page, Reading, Veil, LONGEST, MOST_ROWS,
};
use proton_core::sql::Dialect;
use sqlx::{
    error::DatabaseError,
    pool::PoolConnection,
    postgres::{PgDatabaseError, PgQueryResult, PgRow},
    Column as _, Either, Executor as _, PgConnection, Postgres, Row as _, Statement as _,
    ValueRef as _,
};

use super::{take, Affected, Refused, Taken};

/// What PostgreSQL suggests doing about an error.
pub(super) fn hint(d: &dyn DatabaseError) -> Option<&str> {
    d.try_downcast_ref::<PgDatabaseError>()
        .and_then(|p| p.hint())
}

/// Run `sql` as [`super::run`] says, on a connection of its own.
pub(super) async fn run(
    mut c: PoolConnection<Postgres>,
    sql: &str,
    write: bool,
    (skip, limit): (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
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
        let mut taken = Taken::default();
        for one in shared::statements(sql) {
            // PostgreSQL prepares one command: none hides behind its first word.
            match (&mut *c).prepare(one.sql).await {
                Err(e) if several(&e) => return Err(shared::not_apart().into()),
                prepared => prepared?,
            };
            if let Some(why) = one.own_transaction() {
                return Err(why.into());
            }
            let said = (&mut *c).fetch_many(one.sql);
            taken.take(said, pg, (0, limit), false).await?;
        }
        (&mut *c).execute("COMMIT").await?;
        return Ok(taken.page());
    }
    if let Some(veil) = veil {
        probe(&mut c, sql, veil).await?;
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

/// Whether PostgreSQL was given several commands to prepare as one.
fn several(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(d) if d.message().contains("multiple commands"))
}

/// Have PostgreSQL say what `sql` reads, with views of the veil's names that
/// read nothing: a table of the app is there only by the statement's own
/// naming it, past the veil, whatever way it is written.
async fn probe(c: &mut PgConnection, sql: &str, veil: &Veil) -> Result<(), Refused> {
    if shared::reading(sql, Dialect::Postgres).is_none() {
        return Err(Refused::Writes);
    }
    let put = format!("SAVEPOINT probe; {}", veil.probe);
    (&mut *c).execute(&*put).await?;
    match (&mut *c).prepare(sql).await {
        Err(e) if several(&e) => return Err(Refused::Writes),
        prepared => prepared?,
    };
    if let Some(using) = shared::using(sql)? {
        match (&mut *c).execute(&*using).await {
            // It is well formed, as it was prepared: a `WITH` that writes.
            Err(sqlx::Error::Database(d))
                if d.code().is_some_and(|c| shared::NO_VIEW.contains(&&*c)) =>
            {
                return Err(Refused::Writes)
            }
            made => made?,
        };
        let used: Vec<Cells> = all(c, shared::USED).await?;
        if let Some(why) = shared::past(&used) {
            return Err(why.into());
        }
    }
    (&mut *c).execute("ROLLBACK TO probe").await?;
    Ok(())
}

async fn read_pg(
    c: &mut PgConnection,
    sql: &str,
    skip: usize,
    limit: usize,
) -> Result<Page, Refused> {
    // Takes a single statement, so none can end the transaction.
    let one = match (&mut *c).prepare(sql).await {
        Err(e) if several(&e) => return Err(Refused::Writes),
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

/// Every row of `sql`.
pub(super) async fn all(c: &mut PgConnection, sql: &str) -> Result<Vec<Cells>, sqlx::Error> {
    let rows = c.fetch_all(sql).await?;
    Ok(rows.iter().map(pg).collect())
}

impl Affected for PgQueryResult {
    fn affected(&self) -> u64 {
        self.rows_affected()
    }
}

/// The values of a row that came as text, as unprepared statements give it.
fn pg(row: &PgRow) -> Vec<Option<String>> {
    let cell = |i| {
        let value = row.try_get_raw(i).ok().filter(|v| !v.is_null())?;
        Some(shared::cut(value.as_str().ok()?))
    };
    (0..row.len()).map(cell).collect()
}

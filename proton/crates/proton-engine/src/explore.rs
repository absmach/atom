//! A database to look around in: its tables and what they point at, their
//! rows a page at a time, and the records around one. What a statement may do
//! and how a table is described is shared with Atom ([`proton_core::explore`]);
//! this is the driver, and what only Studio's explorer asks for.

use crate::db::Conn;
use anyhow::{Context as _, Result};
use postgres::SimpleQueryMessage as Message;
use proton_core::access::{self, Access, Ask};
use proton_core::contract::AccessContext;
use proton_core::explore::{self as shared, Cells, Reading, Veil, LONGEST, MOST_ROWS};
pub use proton_core::explore::{
    Column, Index, Name, Naming, Page, Query, Refusal, SeenAs, Sight, Table,
};
use proton_core::project::Project;
use proton_core::schema::{Runtime, Schema};
use proton_core::sql::{ident, Dialect};
use rusqlite::fallible_iterator::FallibleIterator as _;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

/// What an id of a seed starts with; its number follows, in hex.
const SEEDED: &str = "00000000-0000-4000-8000-";

/// The number a seed gave the record with this id, when a seed made it.
pub fn number_of(id: &str) -> Option<i64> {
    i64::from_str_radix(id.strip_prefix(SEEDED)?, 16).ok()
}
/// What is said of a statement that would do more than read.
pub const READS: &str = "This would change the database, and the editor only reads.";
/// The columns that name a record, the best first.
const NAMES: [&str; 8] = [
    "name", "title", "label", "subject", "email", "alias", "filename", "code",
];

/// The rows of a table a person asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Rows with these values, or with none.
    pub only: Vec<(String, Option<String>)>,
    /// Text any column holds, or a seed's `#12`.
    pub find: String,
    /// A column, and whether from its end.
    pub sort: Option<(String, bool)>,
}

/// The tables with their references and row counts, by name.
pub fn tables(c: &mut Conn) -> Result<Vec<Table>> {
    let d = c.dialect();
    let mut catalog: [Vec<Cells>; 5] = Default::default();
    for (rows, sql) in catalog.iter_mut().zip(shared::catalog(d)) {
        if !sql.is_empty() {
            *rows = all(c, sql)?;
        }
    }
    let mut out = shared::tables(catalog, d);
    for sql in shared::counts(&out) {
        let rows = all(c, &sql)?;
        shared::counted(&mut out, &rows);
    }
    Ok(out)
}

/// Every row of a query of Proton's own.
fn all(c: &mut Conn, sql: &str) -> Result<Vec<Cells>> {
    match c {
        Conn::Sqlite(c, _) => {
            let mut stmt = c.prepare(sql)?;
            let rows = stmt.query_map([], cells)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        }
        Conn::Pg(c, _) => Ok(rows_of(c.simple_query(sql)?)),
    }
}

/// What Studio's own explorer asks of a table.
pub trait Shown {
    fn label(&self) -> Option<&str>;
    fn chosen(&self, column: &str) -> bool;
    fn select(&self, v: &View, d: Dialect) -> String;
}

impl Shown for Table {
    /// The column that names its records.
    fn label(&self) -> Option<&str> {
        NAMES.into_iter().find(|n| self.column(n).is_some())
    }

    /// Whether a check lets a column hold only one of a few values.
    fn chosen(&self, column: &str) -> bool {
        self.checks.iter().any(|c| {
            let of = c
                .trim_start_matches("CHECK")
                .trim_start_matches(['(', ' ', '"']);
            let rest = of
                .strip_prefix(column)
                .unwrap_or("")
                .trim_start_matches(['"', ')']);
            rest.starts_with(" IN (") || rest.starts_with(" = ANY")
        })
    }

    /// The query for the rows of `v`.
    fn select(&self, v: &View, d: Dialect) -> String {
        let mut cond: Vec<String> = v
            .only
            .iter()
            .filter_map(|(c, v)| {
                let c = self.column(c)?;
                Some(match v {
                    None => format!("{} IS NULL", ident(&c.name)),
                    Some(v) => format!("{} = {}", ident(&c.name), literal(v, &c.ty, d)),
                })
            })
            .collect();
        let find = v.find.trim();
        let seed = find.strip_prefix('#').and_then(|n| n.parse::<u64>().ok());
        if let (Some(n), Some(id)) = (seed, self.column("id")) {
            let id = literal(&format!("{SEEDED}{n:012x}"), &id.ty, d);
            cond.push(format!("id = {id}"));
        } else if !find.is_empty() {
            let text = find.replace('\'', "''").replace('%', "\\%");
            let like = |c: &Column| match (d, c.ty.as_str()) {
                (Dialect::Sqlite, "blob") => None,
                (Dialect::Sqlite, _) => {
                    Some(format!("{} LIKE '%{text}%' ESCAPE '\\'", ident(&c.name)))
                }
                (_, "bytea") => None,
                (_, "text") => Some(format!("{} ILIKE '%{text}%'", ident(&c.name))),
                _ => Some(format!("{}::text ILIKE '%{text}%'", ident(&c.name))),
            };
            let any: Vec<String> = self.columns.iter().filter_map(like).collect();
            if !any.is_empty() {
                cond.push(format!("({})", any.join("\n    OR ")));
            }
        }
        // On a line, while it is short.
        let line = if cond.is_empty() { ' ' } else { '\n' };
        let mut sql = format!("SELECT * FROM {}", ident(&self.name));
        if !cond.is_empty() {
            sql.push_str(&format!("\nWHERE {}", cond.join("\n  AND ")));
        }
        // The newest first where that is known; the id last, so that pages
        // follow each other.
        let mut order = Vec::new();
        match &v.sort {
            Some((c, end)) => {
                order.push(format!("{}{}", ident(c), if *end { " DESC" } else { "" }));
            }
            None if self.column("created_at").is_some() => {
                order.push("\"created_at\" DESC".to_string());
            }
            None => {}
        }
        let by_id = order.first().is_some_and(|o| o.starts_with("\"id\""));
        if self.column("id").is_some() && !by_id {
            order.push("id".into());
        }
        if !order.is_empty() {
            sql.push_str(&format!("{line}ORDER BY {}", order.join(", ")));
        }
        sql
    }
}

/// The columns, in any table, that name records of `t`: a caller is named by
/// those that name any kind of caller too.
pub fn incoming<'a>(all: &'a [Table], t: &Table) -> Vec<(&'a Table, &'a Column)> {
    let names = |c: &Column| {
        let to = c.to();
        to == Some(t.name.as_str()) || (t.kind().is_some() && to == Some("principals"))
    };
    all.iter()
        // A caller's own row in `principals` is itself.
        .flat_map(|x| x.columns.iter().map(move |c| (x, c)))
        .filter(|(_, c)| names(c))
        .collect()
}

/// `value` of a column of type `ty`, as SQL.
pub fn literal(value: &str, ty: &str, d: Dialect) -> String {
    let hex = value.replace('-', "");
    if d == Dialect::Sqlite && ty == "blob" && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("x'{hex}'");
    }
    format!("'{}'", value.replace('\'', "''"))
}

/// The id a seed's record `n` gets, as SQL.
pub fn seeded(n: u64, runtime: Runtime, d: Dialect) -> String {
    match runtime {
        Runtime::Atom => literal(&format!("{SEEDED}{n:012x}"), "blob", d),
        Runtime::Proton => n.to_string(),
    }
}

/// An id as a person reads it: a seed's by the number its file gives it,
/// another by its start.
pub fn short(id: &str) -> String {
    match id.strip_prefix(SEEDED).map(|n| u64::from_str_radix(n, 16)) {
        Some(Ok(n)) => format!("#{n}"),
        _ if id.len() == 36 => format!("{}…", &id[..8]),
        _ => id.to_string(),
    }
}

/// The names of the records `ids` of `t`, where it has a column for them.
pub fn labels(c: &mut Conn, t: &Table, ids: &BTreeSet<String>) -> Result<HashMap<String, String>> {
    let (Some(label), Some(id)) = (t.label(), t.column("id")) else {
        return Ok(HashMap::new());
    };
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let d = c.dialect();
    let list: Vec<String> = ids.iter().map(|i| literal(i, &id.ty, d)).collect();
    let sql = format!(
        "SELECT id, {} FROM {} WHERE id IN ({})",
        ident(label),
        ident(&t.name),
        list.join(", ")
    );
    let page = read(c, &sql, 0, ids.len())?;
    let pairs = page.rows.into_iter().filter_map(|mut r| {
        let name = r.pop()??;
        Some((r.pop()??, name))
    });
    Ok(pairs.collect())
}

/// A record that another names: the table it is in, and what it is called.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub table: String,
    pub label: Option<String>,
}

/// The records named by the rows of `page`, by id: of the table `t`, or of
/// any query, whose columns are then taken for those of the same name.
pub fn named(
    c: &mut Conn,
    all: &[Table],
    t: Option<&Table>,
    page: &Page,
) -> Result<HashMap<String, Named>> {
    let mut ids: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for (i, name) in page.columns.iter().enumerate() {
        let to: BTreeSet<&str> = match t {
            Some(t) => t.column(name).and_then(|c| c.to()).into_iter().collect(),
            None => all.iter().filter_map(|t| t.column(name)?.to()).collect(),
        };
        if let (1, Some(to)) = (to.len(), to.first()) {
            let of = page.rows.iter().filter_map(|r| r[i].clone());
            ids.entry(to).or_default().extend(of);
        }
    }
    let mut out = HashMap::new();
    for (to, ids) in ids {
        for id in &ids {
            let table = to.to_string();
            out.insert(id.clone(), Named { table, label: None });
        }
        // A caller of any kind is a record of its own kind's table.
        let any = to == "principals";
        for t in all
            .iter()
            .filter(|t| t.name == to || (any && t.kind().is_some()))
        {
            // What a query calls by such a name may be something else.
            for (id, label) in labels(c, t, &ids).unwrap_or_default() {
                let table = t.name.clone();
                out.insert(
                    id,
                    Named {
                        table,
                        label: Some(label),
                    },
                );
            }
        }
    }
    Ok(out)
}

/// How many records of other tables name the record `id` of `t`: by table
/// and column, those that do.
pub fn around(
    c: &mut Conn,
    all: &[Table],
    t: &Table,
    id: &str,
) -> Result<Vec<(String, String, i64)>> {
    let d = c.dialect();
    let mut out = Vec::new();
    for (from, col) in incoming(all, t) {
        let sql = format!(
            "SELECT count(*) FROM {} WHERE {} = {}",
            ident(&from.name),
            ident(&col.name),
            literal(id, &col.ty, d)
        );
        let n = read(c, &sql, 0, 1)?;
        let n = n
            .rows
            .first()
            .and_then(|r| r.first()?.as_ref()?.parse().ok());
        if let Some(n) = n.filter(|n| *n > 0) {
            out.push((from.name.clone(), col.name.clone(), n));
        }
    }
    Ok(out)
}

/// Why a statement did not run, or what broke.
#[derive(Debug)]
pub enum Refused {
    Refusal(Refusal),
    Broken(anyhow::Error),
}

impl From<Refusal> for Refused {
    fn from(why: Refusal) -> Self {
        Self::Refusal(why)
    }
}

impl From<anyhow::Error> for Refused {
    fn from(e: anyhow::Error) -> Self {
        Self::Broken(e)
    }
}

impl From<postgres::Error> for Refused {
    fn from(e: postgres::Error) -> Self {
        match e.as_db_error() {
            Some(d) => Refusal::of(Some(d.code().code()), d.message(), d.hint()).into(),
            None => Self::Broken(e.into()),
        }
    }
}

impl From<rusqlite::Error> for Refused {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::Error::{SqlInputError, SqliteFailure};
        match &e {
            SqliteFailure(f, said) => {
                let code = f.extended_code.to_string();
                let said = said.clone().unwrap_or_else(|| f.to_string());
                Refusal::of(Some(&code), &said, None).into()
            }
            SqlInputError { msg, .. } => Refusal::statement(msg).into(),
            _ => Self::Broken(e.into()),
        }
    }
}

impl From<Refused> for anyhow::Error {
    fn from(why: Refused) -> Self {
        match why {
            Refused::Refusal(Refusal::Writes) => anyhow::anyhow!(READS),
            Refused::Refusal(Refusal::Statement(why)) => anyhow::anyhow!(why),
            Refused::Broken(e) => e,
        }
    }
}

/// Answer `q`: a statement that changes nothing, `q.limit` of its rows after
/// `q.offset`; or with `q.write` any number of them, all of which happen or
/// none. `schema` is the app's, for what others may read.
pub fn ask(c: &mut Conn, schema: Option<&Schema>, q: &Query) -> Result<Page, Refused> {
    if shared::verb(&q.sql).is_empty() {
        return Err(Refusal::statement("there is no statement to run").into());
    }
    let veil = match &q.seen_as {
        Some(of) => Some(veil(c, schema, of, q)?),
        None => None,
    };
    let past = (q.offset, q.limit.min(MOST_ROWS));
    let page = match (&mut *c, q.write) {
        (Conn::Pg(c, _), true) => write_pg(c, &q.sql, past.1),
        (Conn::Pg(c, _), false) => read_pg(c, &q.sql, past, &q.names, veil.as_ref()),
        (Conn::Sqlite(c, _), write) => {
            let started = Instant::now();
            c.progress_handler(10_000, Some(move || started.elapsed() > LONGEST));
            let page = match write {
                true => write_lite(c, &q.sql, past.1),
                false => veiled(c, &q.sql, past, &q.names, veil.as_ref()),
            };
            c.progress_handler(0, None::<fn() -> bool>);
            page
        }
    };
    match (page, veil) {
        (Err(Refused::Refusal(Refusal::Writes)), Some(_)) => Err(shared::only_reads().into()),
        (Ok(page), Some(veil)) => Ok(Page {
            unruled: veil.unruled,
            ..page
        }),
        (page, _) => page,
    }
}

/// The access context of a caller of the app, from the database itself.
fn whom(
    c: &mut Conn,
    schema: &Schema,
    of: &SeenAs,
    relations: &[Cells],
) -> Result<AccessContext, Refused> {
    let d = c.dialect();
    let no = |why: String| Refused::from(Refusal::Statement(why));
    if schema.runtime != Runtime::Atom {
        return Err(no("only an app on Atom has callers to see as".into()));
    }
    let platform = (relations.iter()).any(|r| r[1].as_deref() == Some("platform_roles"));
    let who = shared::caller_sql(schema, of, platform, d).map_err(no)?;
    let who = all(c, &who)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    shared::context(schema, of, &who, now).map_err(no)
}

/// What a caller of the app may do with a record, and why.
pub fn access(c: &mut Conn, schema: &Schema, ask: &Ask) -> Result<Access, Refused> {
    let no = |why: String| Refused::from(Refusal::Statement(why));
    let relations = all(c, shared::relations(c.dialect()))?;
    let ctx = whom(c, schema, &ask.of, &relations)?;
    let survey = access::survey(schema, &ask.model, &ask.id, &ctx, c.dialect()).map_err(no)?;
    let rows = all(c, &survey.sql)?;
    let row = rows.first().map_or(&[][..], |r| r);
    let held = row.iter().map(|c| c.as_deref() == Some("1")).collect();
    Ok(survey.answer(held))
}

/// What stands before the tables for `of`.
fn veil(c: &mut Conn, schema: Option<&Schema>, of: &SeenAs, q: &Query) -> Result<Veil, Refused> {
    let d = c.dialect();
    let no = |why: String| Refused::from(Refusal::Statement(why));
    let schema = schema.ok_or_else(|| no("the app's rules do not compile".into()))?;
    let relations = all(c, shared::relations(d))?;
    let ctx = whom(c, schema, of, &relations)?;
    let sights = shared::sights(schema, &ctx, d).map_err(no)?;
    Ok(shared::veil(&sights, (&q.sql, q.write), relations, d)?)
}

/// Run one query that changes nothing: `limit` of its rows, after `skip`.
pub fn read(c: &mut Conn, sql: &str, skip: usize, limit: usize) -> Result<Page> {
    run(c, sql, false, (skip, limit))
}

/// Run what a person wrote: a query, or, where changes are allowed, anything.
pub fn run(c: &mut Conn, sql: &str, allow: bool, (skip, limit): (usize, usize)) -> Result<Page> {
    let mut q = Query {
        sql: sql.into(),
        write: false,
        offset: skip,
        limit,
        names: Vec::new(),
        seen_as: None,
    };
    match ask(c, None, &q) {
        Err(Refused::Refusal(Refusal::Writes)) if allow => {
            q.write = true;
            Ok(ask(c, None, &q)?)
        }
        page => Ok(page?),
    }
}

/// Whether PostgreSQL was given several commands to prepare as one.
fn several(e: &postgres::Error) -> bool {
    e.as_db_error()
        .is_some_and(|d| d.message().contains("multiple commands"))
}

/// Have PostgreSQL say what `sql` reads, with views of the veil's names that
/// read nothing: a table of the app is there only by the statement's own
/// naming it, past the veil, whatever way it is written.
fn probe_pg(t: &mut postgres::Transaction, sql: &str, veil: &Veil) -> Result<(), Refused> {
    if shared::reading(sql, Dialect::Postgres).is_none() {
        return Err(Refusal::Writes.into());
    }
    t.batch_execute(&format!("SAVEPOINT probe; {}", veil.probe))?;
    match t.prepare(sql) {
        Err(e) if several(&e) => return Err(Refusal::Writes.into()),
        prepared => prepared?,
    };
    if let Some(using) = shared::using(sql)? {
        match t.batch_execute(&using) {
            // It is well formed, as it was prepared: a `WITH` that writes.
            Err(e) if (e.code()).is_some_and(|c| shared::NO_VIEW.contains(&c.code())) => {
                return Err(Refusal::Writes.into())
            }
            made => made?,
        }
        if let Some(why) = shared::past(&rows_of(t.simple_query(shared::USED)?)) {
            return Err(why.into());
        }
    }
    Ok(t.batch_execute("ROLLBACK TO probe")?)
}

fn read_pg(
    c: &mut postgres::Client,
    sql: &str,
    (skip, limit): (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
    // Rolled back as it goes out of scope. The views come first; from then on
    // nothing may change.
    let mut t = c.build_transaction().read_only(veil.is_none()).start()?;
    let limits = LONGEST.as_millis();
    t.batch_execute(&format!("SET LOCAL statement_timeout = {limits}"))?;
    if let Some(veil) = veil {
        probe_pg(&mut t, sql, veil)?;
        t.batch_execute(&format!("{}; SET TRANSACTION READ ONLY", veil.put))?;
    }
    // Takes a single statement, so none can end the transaction.
    let one = match t.prepare(sql) {
        Err(e) if several(&e) => return Err(Refusal::Writes.into()),
        one => one?,
    };
    if !one.params().is_empty() {
        return Err(Refusal::statement("write the values in place of $1, $2, …").into());
    }
    let columns: Vec<String> = one.columns().iter().map(|c| c.name().into()).collect();
    let rows = match shared::reading(sql, Dialect::Postgres) {
        Some(Reading::Paged) if !columns.is_empty() => {
            match t.batch_execute(&format!("DECLARE page NO SCROLL CURSOR FOR {sql}")) {
                // It is well formed, as it was prepared: a `WITH` that writes.
                Err(e) if e.code().is_some_and(|c| c.code() == "42601") => {
                    return Err(Refusal::Writes.into())
                }
                opened => opened?,
            }
            if skip > 0 {
                t.batch_execute(&format!("MOVE FORWARD {skip} FROM page"))?;
            }
            rows_of(t.simple_query(&format!("FETCH {} FROM page", limit + 1))?)
        }
        Some(Reading::Whole) => rows_of(t.simple_query(sql)?),
        _ => return Err(Refusal::Writes.into()),
    };
    let mut page = paged(columns, rows, limit);
    for n in names {
        if let Some(sql) = shared::naming(&page, n, Dialect::Postgres) {
            // Only the names are lost, and with the transaction the rest.
            let Ok(found) = t.simple_query(&sql) else {
                break;
            };
            page.name(n, rows_of(found));
        }
    }
    Ok(page)
}

fn paged(columns: Vec<String>, mut rows: Vec<Cells>, limit: usize) -> Page {
    let more = rows.len() > limit;
    rows.truncate(limit);
    Page {
        columns,
        rows,
        more,
        ..Page::default()
    }
}

fn write_pg(c: &mut postgres::Client, sql: &str, limit: usize) -> Result<Page, Refused> {
    let mut t = c.transaction()?;
    let limits = LONGEST.as_millis();
    t.batch_execute(&format!("SET LOCAL statement_timeout = {limits}"))?;
    let mut said = Vec::new();
    for one in shared::statements(sql) {
        // PostgreSQL prepares one command: none hides behind its first word.
        match t.prepare(one.sql) {
            Err(e) if several(&e) => return Err(shared::not_apart().into()),
            prepared => prepared?,
        };
        if let Some(why) = one.own_transaction() {
            return Err(why.into());
        }
        said.extend(t.simple_query(one.sql)?);
    }
    let (mut results, mut changed, mut fresh) = (0, 0, true);
    let (mut columns, mut rows) = (Vec::new(), Vec::new());
    for next in said {
        match next {
            Message::Row(r) => {
                if std::mem::take(&mut fresh) {
                    columns = r.columns().iter().map(|c| c.name().into()).collect();
                    rows.clear();
                }
                // What writes has to run to its end.
                if rows.len() <= limit {
                    rows.push(cells_pg(&r));
                }
            }
            Message::CommandComplete(n) => {
                (results, changed, fresh) = (results + 1, changed + n, true);
            }
            _ => {}
        }
    }
    t.commit()?;
    // PostgreSQL counts the rows a `SELECT` gives too.
    let changed = (results < 2 || columns.is_empty()).then_some(changed);
    Ok(Page {
        changed,
        ..paged(columns, rows, limit)
    })
}

fn rows_of(said: Vec<Message>) -> Vec<Cells> {
    let rows = said.iter().filter_map(|m| match m {
        Message::Row(r) => Some(cells_pg(r)),
        _ => None,
    });
    rows.collect()
}

fn cells_pg(r: &postgres::SimpleQueryRow) -> Cells {
    (0..r.len()).map(|i| r.get(i).map(shared::cut)).collect()
}

/// [`read_lite`] behind a veil, on a connection that is then as it was.
fn veiled(
    c: &rusqlite::Connection,
    sql: &str,
    past: (usize, usize),
    names: &[Naming],
    veil: Option<&Veil>,
) -> Result<Page, Refused> {
    let page = (|| {
        if let Some(veil) = veil {
            probe(c, sql, veil)?;
            c.execute_batch(&veil.put)?;
        }
        c.execute_batch("PRAGMA query_only = ON")?;
        read_lite(c, sql, past, names)
    })();
    c.progress_handler(0, None::<fn() -> bool>);
    c.execute_batch("PRAGMA query_only = OFF")?;
    if let Some(veil) = veil {
        c.execute_batch(&veil.lift)?;
    }
    page
}

fn read_lite(
    c: &rusqlite::Connection,
    sql: &str,
    (skip, limit): (usize, usize),
    names: &[Naming],
) -> Result<Page, Refused> {
    if shared::reading(sql, Dialect::Sqlite).is_none() {
        return Err(Refusal::Writes.into());
    }
    let mut each = rusqlite::Batch::new(c, sql);
    let Some(mut stmt) = each.next()? else {
        return Err(Refusal::Writes.into());
    };
    let columns: Vec<String> = stmt.column_names().iter().map(|n| n.to_string()).collect();
    let more = !matches!(each.next(), Ok(None));
    if more || columns.is_empty() || !stmt.readonly() {
        return Err(Refusal::Writes.into());
    }
    let rows = stmt.query_map([], cells)?.skip(skip).take(limit + 1);
    let rows = rows.collect::<rusqlite::Result<_>>()?;
    let mut page = paged(columns, rows, limit);
    for n in names {
        if let Some(sql) = shared::naming(&page, n, Dialect::Sqlite) {
            let found = c.prepare(&sql).and_then(|mut s| {
                let rows = s.query_map([], cells)?;
                rows.collect::<rusqlite::Result<_>>()
            });
            page.name(n, found.unwrap_or_default());
        }
    }
    Ok(page)
}

/// Read `sql` with views of the veil's names that read nothing, and SQLite
/// refusing any table of `main`: what it reads there it names itself, past
/// the veil. SQLite tells, as it reads the names, whatever way they are
/// written. The probe goes again either way.
fn probe(c: &rusqlite::Connection, sql: &str, veil: &Veil) -> Result<(), Refused> {
    c.execute_batch(&veil.probe)?;
    c.authorizer(Some(|a: AuthContext<'_>| match a.action {
        AuthAction::Read { table_name, .. }
            if !shared::probed_read(a.database_name, table_name) =>
        {
            Authorization::Deny
        }
        _ => Authorization::Allow,
    }));
    let read = rusqlite::Batch::new(c, sql).next().map(drop);
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    c.execute_batch(&veil.lift)?;
    match read {
        // SQLite's word for what its authorizer refused.
        Err(e) if e.to_string().contains("prohibited") => {
            Err(shared::past_veil(&e.to_string()).into())
        }
        r => r.map_err(Into::into),
    }
}

/// A batch runs in Studio's transaction: SQLite takes none of its own.
fn in_one(a: AuthContext<'_>) -> Authorization {
    match a.action {
        AuthAction::Transaction { .. } => Authorization::Deny,
        _ => Authorization::Allow,
    }
}

fn write_lite(c: &rusqlite::Connection, sql: &str, limit: usize) -> Result<Page, Refused> {
    c.execute_batch("BEGIN IMMEDIATE")?;
    c.authorizer(Some(in_one));
    let page = (|| {
        let before = c.total_changes();
        let mut page = Page::default();
        let mut each = rusqlite::Batch::new(c, sql);
        while let Some(mut stmt) = each.next()? {
            let columns = stmt.column_names().iter().map(|n| n.to_string()).collect();
            let (mut rows, mut said) = (Vec::new(), stmt.query([])?);
            while let Some(r) = said.next()? {
                // What writes has to run to its end.
                if rows.len() <= limit {
                    rows.push(cells(r)?);
                }
            }
            if !rows.is_empty() {
                page = paged(columns, rows, limit);
            }
        }
        page.changed = Some(c.total_changes() - before);
        c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        c.execute_batch("COMMIT")?;
        Ok(page)
    })();
    c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    if page.is_err() {
        // Its own error is the one to tell; it may have ended it already.
        let _ = c.execute_batch("ROLLBACK");
    }
    page
}

fn cells(r: &rusqlite::Row) -> rusqlite::Result<Cells> {
    (0..r.as_ref().column_count())
        .map(|i| {
            Ok(match r.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(v) => Some(v.to_string()),
                ValueRef::Real(v) => Some(v.to_string()),
                ValueRef::Text(t) => Some(shared::cut(&String::from_utf8_lossy(t))),
                ValueRef::Blob(b) => Some(shared::blob(b)),
            })
        })
        .collect()
}

/// The test fixtures as a database of their own, in memory.
pub fn fixtures(root: &Path, p: &Project) -> Result<Conn> {
    let schema = p.schema.as_ref().context("the sources do not compile")?;
    let (ddl, _) = crate::migrations::tables_sql(root, schema, Dialect::Sqlite)?;
    let mut c = crate::db::memory()?;
    c.batch(&ddl)?;
    if let Some(suite) = &p.suite {
        for sql in crate::seeds::render(schema, suite, Dialect::Sqlite)? {
            c.batch(&sql)?;
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LITE: &str = "
        CREATE TABLE principals (id BLOB PRIMARY KEY, kind TEXT, UNIQUE (id, kind));
        CREATE TABLE human (id BLOB PRIMARY KEY, kind TEXT NOT NULL DEFAULT 'human', name TEXT, shop_id BLOB, UNIQUE (shop_id, id),
          FOREIGN KEY (id, kind) REFERENCES principals (id, kind));
        CREATE TABLE note (id BLOB PRIMARY KEY, shop_id BLOB, owner_id BLOB, title TEXT, n INTEGER, created_at INTEGER,
          FOREIGN KEY (shop_id, owner_id) REFERENCES human (shop_id, id));
        CREATE TABLE member (id BLOB PRIMARY KEY, who_kind TEXT, who_id BLOB REFERENCES principals (id));
        INSERT INTO principals VALUES
          (x'00000000000040008000000000000007', 'human'), (x'00000000000040008000000000000008', 'human');
        INSERT INTO human (id, name) VALUES
          (x'00000000000040008000000000000007', 'Ada'), (x'00000000000040008000000000000008', NULL);
        INSERT INTO note VALUES
          (x'00000000000040008000000000000011', NULL, x'00000000000040008000000000000007', '100% it''s', 1, 5),
          (x'00000000000040008000000000000012', NULL, x'00000000000040008000000000000007', 'plain', 2, 6),
          (x'00000000000040008000000000000013', NULL, NULL, 'plain', 3, 6);
        INSERT INTO member VALUES (x'00000000000040008000000000000001', 'human', x'00000000000040008000000000000007');";

    fn look_around(c: &mut Conn) {
        let d = c.dialect();
        let all = tables(c).unwrap();
        let get = |n: &str| all.iter().find(|t| t.name == n).unwrap();
        let (note, human) = (get("note"), get("human"));
        assert_eq!(note.rows, Some(3));
        assert_eq!(human.kind(), Some("human"));
        assert_eq!(human.column("id").unwrap().to(), None);
        assert_eq!(note.column("owner_id").unwrap().to(), Some("human"));
        assert_eq!(note.column("shop_id").unwrap().to(), None);
        let mut titles = |v: View| -> Vec<String> {
            let p = read(c, &note.select(&v, d), 0, 10).unwrap();
            let id = p.columns.iter().position(|c| c == "id").unwrap();
            p.rows
                .iter()
                .map(|r| short(r[id].as_ref().unwrap()))
                .collect()
        };
        let find = |s: &str| View {
            find: s.into(),
            ..View::default()
        };
        // The newest first, then by id.
        assert_eq!(titles(View::default()), ["#18", "#19", "#17"]);
        assert_eq!(titles(find("PLAIN")), ["#18", "#19"]);
        assert_eq!(titles(find("0% it's")), ["#17"]);
        assert_eq!(titles(find("#19")), ["#19"]);
        let ada = "00000000-0000-4000-8000-000000000007".to_string();
        let v = View {
            only: vec![("owner_id".into(), Some(ada.clone()))],
            sort: Some(("n".into(), true)),
            ..View::default()
        };
        assert_eq!(titles(v), ["#18", "#17"]);
        let v = View {
            only: vec![("owner_id".into(), None)],
            ..View::default()
        };
        assert_eq!(titles(v), ["#19"]);
        // A page, and the next.
        let sql = note.select(&View::default(), d);
        let (a, b) = (read(c, &sql, 0, 2).unwrap(), read(c, &sql, 2, 2).unwrap());
        assert_eq!(
            (a.rows.len(), a.more, b.rows.len(), b.more),
            (2, true, 1, false)
        );
        assert_eq!(b.rows[0][1], None);
        let names = labels(c, human, &BTreeSet::from([ada.clone()])).unwrap();
        assert_eq!(names[&ada], "Ada");
        let page = read(c, &sql, 0, 5).unwrap();
        let is = Named {
            table: "human".into(),
            label: Some("Ada".into()),
        };
        assert_eq!(
            named(c, &all, Some(note), &page).unwrap(),
            HashMap::from([(ada.clone(), is.clone())])
        );
        // Any kind of caller, from a query of one's own.
        let page = read(c, "SELECT who_id, 1 AS owner_id FROM member", 0, 5).unwrap();
        assert_eq!(named(c, &all, None, &page).unwrap()[&ada], is);
        let near = around(c, &all, human, &ada).unwrap();
        assert_eq!(
            near,
            [
                ("member".into(), "who_id".into(), 1),
                ("note".into(), "owner_id".into(), 2)
            ]
        );
        // Reading changes nothing, however it is asked.
        for sql in [
            "DELETE FROM note",
            "DELETE FROM note RETURNING id",
            "SELECT 1; DELETE FROM note",
            "COMMIT; DELETE FROM note",
            "-- nothing",
            "",
        ] {
            assert!(read(c, sql, 0, 5).is_err(), "{sql}");
        }
        assert_eq!(
            read(c, "/* a */ -- b\nSELECT count(*) FROM note;", 0, 5)
                .unwrap()
                .rows[0][0]
                .as_deref(),
            Some("3")
        );
        // Changes are all made, or none.
        assert!(run(
            c,
            "UPDATE note SET n = 9; SELECT nothing_here",
            true,
            (0, 5)
        )
        .is_err());
        let left = |c: &mut Conn| {
            read(c, "SELECT id FROM note WHERE n = 9", 0, 5)
                .unwrap()
                .rows
                .len()
        };
        assert_eq!(left(c), 0);
        assert_eq!(
            run(
                c,
                "UPDATE note SET n = 9 WHERE title = 'plain'",
                true,
                (0, 5)
            )
            .unwrap()
            .changed,
            Some(2)
        );
        assert_eq!(left(c), 2);
        // Committed halfway, the rest could not be undone with it.
        let halfway = run(c, "DELETE FROM note; COMMIT; SELECT nothing", true, (0, 5));
        assert!(halfway.unwrap_err().to_string().contains("COMMIT"));
        assert_eq!(left(c), 2);
        assert!(run(c, "DELETE FROM note", false, (0, 5)).is_err());
        assert_eq!(
            run(c, "SELECT id FROM note", true, (0, 5)).unwrap().changed,
            None
        );
        assert_eq!(
            run(c, "DELETE FROM note", true, (0, 5)).unwrap().changed,
            Some(3)
        );
    }

    #[test]
    fn a_sqlite_database_is_looked_around_in() {
        let mut c = crate::db::memory().unwrap();
        c.batch(LITE).unwrap();
        look_around(&mut c);
        let slow =
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t) SELECT n FROM t";
        assert_eq!(read(&mut c, slow, 0, 3).unwrap().rows.len(), 3);
    }

    /// Needs Docker: `cargo test -p proton-cli -- --ignored`.
    #[test]
    #[ignore]
    fn a_postgres_database_is_looked_around_in() {
        let mut c = crate::db::scratch_pg().unwrap();
        let ddl = LITE.replace("BLOB", "UUID");
        let mut out = String::new();
        for (i, part) in ddl.split("x'").enumerate() {
            match (i, part.split_once('\'')) {
                (1.., Some((hex, rest))) => {
                    let h = [
                        &hex[..8],
                        &hex[8..12],
                        &hex[12..16],
                        &hex[16..20],
                        &hex[20..],
                    ];
                    out.push_str(&format!("'{}'{rest}", h.join("-")));
                }
                _ => out.push_str(part),
            }
        }
        c.batch(&out).unwrap();
        look_around(&mut c);
        let plan = read(&mut c, "EXPLAIN SELECT * FROM note", 0, 1).unwrap();
        assert_eq!(plan.columns, ["QUERY PLAN"]);
        c.drop_scratch();
    }

    /// Needs Docker, as above.
    #[test]
    #[ignore]
    fn postgres_itself_holds_a_batch_and_a_veil() {
        let mut conn = crate::db::scratch_pg().unwrap();
        conn.batch(
            "CREATE TABLE tag (id int, name text); INSERT INTO tag VALUES (1, 'a'), (2, 'b')",
        )
        .unwrap();
        let home = conn.query("SELECT current_schema()").unwrap().1[0][0].clone();
        let count = |c: &mut Conn| c.query("SELECT count(*) FROM tag").unwrap().1[0][0].clone();
        for hidden in [
            "CREATE FUNCTION begin() RETURNS int LANGUAGE sql AS 'SELECT 1'",
            "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC SELECT 1 AS case; END",
            "SELECT 1 /* /* */ */",
            "SELECT 1 -- a\r",
        ] {
            let sql = format!("{hidden}; INSERT INTO tag VALUES (3, 'c'); COMMIT; SELECT nope");
            let r = run(&mut conn, &sql, true, (0, 5));
            assert!(r.unwrap_err().to_string().contains("COMMIT"), "{sql}");
            assert_eq!(count(&mut conn), "2", "{sql}");
        }
        let odd = run(&mut conn, "SELECT 1 €", true, (0, 5)).unwrap();
        assert_eq!(odd.columns, ["€"]);
        let sql = "CREATE FUNCTION g() RETURNS int BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 7 END; END;
            DO $$ BEGIN PERFORM 1; END $$;
            SAVEPOINT a; DELETE FROM tag; ROLLBACK TO a;
            CREATE TABLE more (n int); INSERT INTO more SELECT g(); SELECT n FROM more; -- done";
        let page = run(&mut conn, sql, true, (0, 5)).unwrap();
        assert_eq!(page.rows, [[Some("7".to_string())]]);
        assert_eq!(count(&mut conn), "2");

        let relations = all(&mut conn, shared::relations(Dialect::Postgres)).unwrap();
        let sight = shared::Sight {
            table: "tag".into(),
            columns: vec!["id".into(), "name".into()],
            sql: "SELECT id, name FROM tag WHERE id = 1".into(),
        };
        let mut see = |sql: &str| {
            let relations = relations.clone();
            let veil = shared::veil(
                std::slice::from_ref(&sight),
                (sql, false),
                relations,
                Dialect::Postgres,
            )?;
            let Conn::Pg(c, _) = &mut conn else {
                unreachable!("a Postgres database")
            };
            read_pg(c, sql, (0, 5), &[], Some(&veil))
        };
        let escaped = format!("U&\"\\{:04X}{}\"", home.as_bytes()[0], &home[1..]);
        for past in [
            format!("SELECT id FROM {home}.tag"),
            format!("SELECT id FROM {home} /* /* */ */ . tag"),
            format!("SELECT id FROM {escaped}.tag"),
            format!("EXPLAIN SELECT id FROM {escaped}.tag"),
            format!("WITH t AS (SELECT * FROM {escaped}.tag) SELECT count(*) FROM t"),
            format!("SELECT query_to_xml('SELECT id FROM {home}.tag', true, true, '')"),
            "SELECT U&\"query\\005Fto_xml\"('SELECT 1', true, true, '')".into(),
            "SELECT g()".into(),
            "SELECT most_common_vals::text FROM pg_stats".into(),
        ] {
            assert!(see(&past).is_err(), "{past}");
        }
        for (sql, rows) in [
            ("SELECT id FROM tag;", 1),
            (
                "SELECT a.id, b.id, ROW(1, 2), NULL FROM tag a JOIN tag b USING (id) -- all",
                1,
            ),
            (
                "WITH t AS (SELECT * FROM tag) SELECT t FROM t ORDER BY id LIMIT 3",
                1,
            ),
            ("SELECT (SELECT max(id) FROM tag), lower('query_to_xml')", 1),
            ("TABLE tag", 1),
            ("VALUES (1), (2)", 2),
            ("SELECT count(*) FROM pg_class", 1),
            ("SHOW work_mem", 1),
        ] {
            let page = see(sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
            assert_eq!(page.rows.len(), rows, "{sql}");
        }
        assert!(!see("EXPLAIN (COSTS off) SELECT id FROM tag")
            .unwrap()
            .rows
            .is_empty());
        let writes = "WITH t AS (DELETE FROM more RETURNING n) SELECT * FROM t";
        assert!(see(writes).is_err());
        conn.drop_scratch();
    }

    #[test]
    fn a_column_of_few_values_is_known_by_its_check() {
        let of = |check: &str| Table {
            name: "order".into(),
            columns: Vec::new(),
            checks: vec![check.into()],
            rows: None,
            estimated: false,
            indexes: Vec::new(),
            triggers: vec![],
        };
        let status = |check: &str| of(check).chosen("status");
        assert!(status(
            "CHECK ((status = ANY (ARRAY['open'::text, 'paid'::text])))"
        ));
        assert!(status("CHECK (\"status\" IN ('open', 'paid'))"));
        assert!(!status("CHECK (length(\"status\") BETWEEN 1 AND 64)"));
        assert!(!status("CHECK (\"status_note\" IN ('a'))"));
    }

    #[test]
    fn ids_are_short() {
        assert_eq!(short("00000000-0000-4000-8000-0000000f4246"), "#1000006");
        assert_eq!(short("3f0c1a2b-1111-4222-8333-444455556666"), "3f0c1a2b…");
        assert_eq!(short("12"), "12");
        let id = |r, d| seeded(10, r, d);
        assert_eq!(id(Runtime::Proton, Dialect::Sqlite), "10");
        assert_eq!(
            id(Runtime::Atom, Dialect::Sqlite),
            "x'0000000000004000800000000000000a'"
        );
        assert_eq!(
            id(Runtime::Atom, Dialect::Postgres),
            "'00000000-0000-4000-8000-00000000000a'"
        );
    }
}

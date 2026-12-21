//! A database to look around in: its tables and what they point at, their
//! rows a page at a time, and the records around one. Reading is only ever
//! that: a query here changes nothing, ends after a while and returns a page.

use crate::db::Conn;
use anyhow::{bail, ensure, Context as _, Result};
use postgres::SimpleQueryMessage as Message;
use proton_core::project::Project;
use proton_core::schema::Runtime;
use proton_core::sql::{ident, Dialect};
use rusqlite::types::ValueRef;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// How long a query may take.
const LONGEST: Duration = Duration::from_secs(10);
/// What an id of a seed starts with; its number follows, in hex.
const SEEDED: &str = "00000000-0000-4000-8000-";
/// What is said of a statement that would do more than read.
pub const READS: &str = "This would change the database, and the editor only reads.";
/// The columns that name a record, the best first.
const NAMES: [&str; 8] = [
    "name", "title", "label", "subject", "email", "alias", "filename", "code",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// The table whose record it names.
    pub to: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub checks: Vec<String>,
    pub rows: Option<i64>,
    /// The kind of caller its records are, on Atom.
    pub kind: Option<String>,
}

/// Rows as a query gives them; `None` is NULL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// There are more after these.
    pub more: bool,
    /// How many rows it changed, where it may.
    pub changed: Option<u64>,
}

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
    let mut out = Vec::new();
    for t in c.shape()? {
        let count = format!("SELECT count(*) FROM {}", ident(&t.name));
        let rows = read(c, &count, 0, 1).ok();
        let rows = rows.and_then(|p| p.rows.first()?.first()?.as_ref()?.parse().ok());
        let to: HashMap<String, String> = t.keys.iter().filter_map(|k| reference(k)).collect();
        let kind = t.columns.iter().find(|c| c.name == "kind").and_then(|c| {
            let text = c.default.as_ref()?.strip_prefix('\'')?;
            Some(text.split_once('\'')?.0.to_string())
        });
        let columns = t.columns.into_iter().map(|c| Column {
            to: to.get(&c.name).filter(|_| c.name != "id").cloned(),
            name: c.name,
            ty: c.ty,
            nullable: c.nullable,
            default: c.default,
        });
        out.push(Table {
            columns: columns.collect(),
            name: t.name,
            checks: t.checks,
            rows,
            kind: kind.filter(|_| to.get("id").is_some_and(|t| t == "principals")),
        });
    }
    Ok(out)
}

/// The column of a foreign key that holds the other record's id, and its
/// table: `(shop_id, owner_id) → "human" (tenant_id, id)`.
fn reference(key: &str) -> Option<(String, String)> {
    let (from, to) = key.split_once(" → ")?;
    let (table, rest) = to.split_once('(')?;
    let list = |s: &str| -> Vec<String> {
        s.trim_matches(['(', ')', ' '])
            .split(',')
            .map(|c| c.trim().trim_matches('"').to_string())
            .collect()
    };
    let at = list(rest.split_once(')')?.0)
        .iter()
        .position(|c| c == "id")?;
    let table = table.trim().trim_matches('"').to_string();
    Some((list(from).into_iter().nth(at)?, table))
}

impl Table {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// The column that names its records.
    pub fn label(&self) -> Option<&str> {
        NAMES.into_iter().find(|n| self.column(n).is_some())
    }

    /// Whether a check lets a column hold only one of a few values.
    pub fn chosen(&self, column: &str) -> bool {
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
    pub fn select(&self, v: &View, d: Dialect) -> String {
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
        let to = c.to.as_deref();
        to == Some(t.name.as_str()) || (t.kind.is_some() && to == Some("principals"))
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
            Some(t) => t
                .column(name)
                .and_then(|c| c.to.as_deref())
                .into_iter()
                .collect(),
            None => all
                .iter()
                .filter_map(|t| t.column(name)?.to.as_deref())
                .collect(),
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
            .filter(|t| t.name == to || (any && t.kind.is_some()))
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

/// The first word of a statement, past its comments.
fn verb(sql: &str) -> String {
    let mut rest = sql.trim_start();
    loop {
        rest = match (rest.strip_prefix("--"), rest.strip_prefix("/*")) {
            (Some(r), _) => r.split_once('\n').map_or("", |r| r.1).trim_start(),
            (_, Some(r)) => r.split_once("*/").map_or("", |r| r.1).trim_start(),
            _ => break,
        };
    }
    let end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    rest[..end].to_lowercase()
}

/// Run one query that changes nothing: `limit` of its rows, after `skip`.
pub fn read(c: &mut Conn, sql: &str, skip: usize, limit: usize) -> Result<Page> {
    let verb = verb(sql);
    ensure!(!verb.is_empty(), "there is no query to run");
    match c {
        Conn::Sqlite(c, _) => {
            c.execute_batch("PRAGMA query_only = ON;")?;
            let page = in_time(c, |c| lite(c, sql, skip, limit));
            c.execute_batch("PRAGMA query_only = OFF;")?;
            page
        }
        Conn::Pg(c, _) => {
            // Rolled back as it goes out of scope.
            let mut t = c.build_transaction().read_only(true).start()?;
            t.batch_execute(&format!(
                "SET LOCAL statement_timeout = {}",
                LONGEST.as_millis()
            ))?;
            // Takes a single statement, so none can end the transaction.
            let one = t.prepare(sql).map_err(said)?;
            ensure!(
                one.params().is_empty(),
                "write the values in place of $1, $2, …"
            );
            let columns: Vec<String> = one.columns().iter().map(|c| c.name().into()).collect();
            ensure!(!columns.is_empty(), "{READS}");
            if ["explain", "show"].contains(&verb.as_str()) {
                return Ok(taken(
                    columns,
                    t.simple_query(sql).map_err(said)?,
                    usize::MAX,
                ));
            }
            t.batch_execute(&format!("DECLARE page NO SCROLL CURSOR FOR {sql}"))
                .map_err(said)?;
            if skip > 0 {
                t.batch_execute(&format!("MOVE FORWARD {skip} FROM page"))
                    .map_err(said)?;
            }
            let next = format!("FETCH {} FROM page", limit + 1);
            Ok(taken(columns, t.simple_query(&next).map_err(said)?, limit))
        }
    }
}

/// Run what a person wrote: a query, or, where changes are allowed, anything.
pub fn run(c: &mut Conn, sql: &str, allow: bool, limit: usize) -> Result<Page> {
    // `WITH` may start either.
    let reads = ["select", "values", "table", "explain", "show"];
    match allow && !reads.contains(&verb(sql).as_str()) {
        true => write(c, sql, limit),
        false => read(c, sql, 0, limit),
    }
}

/// Run statements that may change the database, all of them or none, and
/// return up to `limit` rows of what they return.
pub fn write(c: &mut Conn, sql: &str, limit: usize) -> Result<Page> {
    ensure!(!verb(sql).is_empty(), "there is no statement to run");
    match c {
        Conn::Sqlite(c, _) => {
            c.execute_batch("BEGIN IMMEDIATE;")?;
            let before = c.total_changes();
            let page = in_time(c, |c| {
                let one = c.prepare(sql).map(|s| s.column_count() > 0);
                match one {
                    Ok(true) => lite(c, sql, 0, limit),
                    Ok(false) | Err(rusqlite::Error::MultipleStatement) => {
                        c.execute_batch(sql)?;
                        Ok(Page::default())
                    }
                    Err(e) => Err(e.into()),
                }
            });
            match page.and_then(|p| Ok((p, c.execute_batch("COMMIT;")?))) {
                Ok((mut page, ())) => {
                    page.changed = Some(c.total_changes() - before);
                    Ok(page)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK;");
                    Err(e)
                }
            }
        }
        Conn::Pg(c, _) => {
            let mut t = c.transaction()?;
            t.batch_execute(&format!(
                "SET LOCAL statement_timeout = {}",
                LONGEST.as_millis()
            ))?;
            let said_back = t.simple_query(sql).map_err(said)?;
            t.commit().map_err(said)?;
            let changed = said_back.iter().map(|m| match m {
                Message::CommandComplete(n) => *n,
                _ => 0,
            });
            let changed = changed.sum();
            let mut page = taken(Vec::new(), said_back, limit);
            page.changed = Some(changed);
            Ok(page)
        }
    }
}

/// What Postgres says is wrong, without the driver's own words.
fn said(e: postgres::Error) -> anyhow::Error {
    match e.as_db_error() {
        Some(d) if d.code().code() == "57014" => {
            anyhow::anyhow!("stopped after {} seconds", LONGEST.as_secs())
        }
        Some(d) if d.code().code() == "25006" => {
            anyhow::anyhow!(READS)
        }
        Some(d) => match d.hint() {
            Some(h) => anyhow::anyhow!("{} ({h})", d.message()),
            None => anyhow::anyhow!("{}", d.message()),
        },
        None => e.into(),
    }
}

/// The rows of the last result, `limit` of them.
fn taken(mut columns: Vec<String>, messages: Vec<Message>, limit: usize) -> Page {
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    for m in messages {
        match m {
            Message::RowDescription(of) => {
                columns = of.iter().map(|c| c.name().into()).collect();
                rows.clear();
            }
            Message::Row(r) => {
                rows.push((0..r.len()).map(|i| r.get(i).map(String::from)).collect());
            }
            _ => {}
        }
    }
    let more = rows.len() > limit;
    rows.truncate(limit);
    Page {
        columns,
        rows,
        more,
        changed: None,
    }
}

/// Interrupt `work` when it takes too long.
fn in_time(
    c: &rusqlite::Connection,
    work: impl FnOnce(&rusqlite::Connection) -> Result<Page>,
) -> Result<Page> {
    let stop = c.get_interrupt_handle();
    let (done, over) = mpsc::channel::<()>();
    let watch = std::thread::spawn(move || {
        if over.recv_timeout(LONGEST) == Err(mpsc::RecvTimeoutError::Timeout) {
            stop.interrupt();
        }
    });
    let page = work(c);
    drop(done);
    let _ = watch.join();
    page.map_err(|e| match e.downcast_ref::<rusqlite::Error>() {
        Some(rusqlite::Error::SqliteFailure(f, _)) => match f.code {
            rusqlite::ErrorCode::OperationInterrupted => {
                anyhow::anyhow!("stopped after {} seconds", LONGEST.as_secs())
            }
            rusqlite::ErrorCode::ReadOnly => {
                anyhow::anyhow!(READS)
            }
            _ => e,
        },
        Some(rusqlite::Error::MultipleStatement) => anyhow::anyhow!("run one query at a time"),
        _ => e,
    })
}

fn lite(c: &rusqlite::Connection, sql: &str, skip: usize, limit: usize) -> Result<Page> {
    let mut stmt = c.prepare(sql)?;
    let columns: Vec<String> = stmt
        .column_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    if columns.is_empty() {
        bail!(READS);
    }
    let mut out = Page {
        columns,
        ..Page::default()
    };
    let mut rows = stmt.query([])?;
    let mut at = 0;
    while let Some(r) = rows.next()? {
        at += 1;
        if at <= skip {
            continue;
        }
        if out.rows.len() == limit {
            out.more = true;
            break;
        }
        let row = (0..out.columns.len()).map(|i| {
            Ok(match r.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(v) => Some(v.to_string()),
                ValueRef::Real(v) => Some(v.to_string()),
                ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                ValueRef::Blob(b) => Some(blob(b)),
            })
        });
        out.rows.push(row.collect::<rusqlite::Result<_>>()?);
    }
    Ok(out)
}

/// Sixteen bytes are an id on Atom.
fn blob(b: &[u8]) -> String {
    if b.len() != 16 {
        return format!("<{} bytes>", b.len());
    }
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let part = |r: std::ops::Range<usize>| &hex[r];
    [
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32),
    ]
    .join("-")
}

/// The test fixtures as a database of their own, in memory.
pub fn fixtures(root: &Path, p: &Project) -> Result<Conn> {
    let schema = p.schema.as_ref().context("the sources do not compile")?;
    let (ddl, _) = crate::migrations::tables_sql(root, schema, Dialect::Sqlite)?;
    let mut c = crate::db::memory()?;
    c.batch(&ddl)?;
    if let Some(suite) = &p.suite {
        c.batch(&crate::seeds::render(schema, suite, Dialect::Sqlite)?)?;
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
        assert_eq!(human.kind.as_deref(), Some("human"));
        assert_eq!(human.column("id").unwrap().to, None);
        assert_eq!(
            note.column("owner_id").unwrap().to.as_deref(),
            Some("human")
        );
        assert_eq!(note.column("shop_id").unwrap().to, None);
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
        assert!(write(c, "UPDATE note SET n = 9; SELECT nothing_here", 5).is_err());
        let left = |c: &mut Conn| {
            read(c, "SELECT id FROM note WHERE n = 9", 0, 5)
                .unwrap()
                .rows
                .len()
        };
        assert_eq!(left(c), 0);
        assert_eq!(
            write(c, "UPDATE note SET n = 9 WHERE title = 'plain'", 5)
                .unwrap()
                .changed,
            Some(2)
        );
        assert_eq!(left(c), 2);
        assert!(run(c, "DELETE FROM note", false, 5).is_err());
        assert_eq!(
            run(c, "SELECT id FROM note", true, 5).unwrap().changed,
            None
        );
        assert_eq!(
            run(c, "DELETE FROM note", true, 5).unwrap().changed,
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

    #[test]
    fn a_column_of_few_values_is_known_by_its_check() {
        let of = |check: &str| Table {
            name: "order".into(),
            columns: Vec::new(),
            checks: vec![check.into()],
            rows: None,
            kind: None,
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

//! What there is to know to look around in an app's database, whichever
//! driver reads it: the queries that describe its tables, what a statement
//! may do, what the records are called that its answer names, and the tables
//! as one caller reads them. Nothing here talks to a database.
//!
//! Every row a driver hands over is text, and `None` is NULL ([`Cells`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::iter::Peekable;
use std::str::Chars;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::contract::{self, AccessContext, Bind, Caller, ColumnType};
use crate::list::Value;
use crate::schema::{Origin, Scalar, Schema};
use crate::sql::{ident, Dialect};

/// How long a statement may take.
pub const LONGEST: Duration = Duration::from_secs(10);
/// The most rows of one answer.
pub const MOST_ROWS: usize = 1000;
/// The most characters of one value.
const MOST_TEXT: usize = 20_000;
/// A PostgreSQL table larger than this is not counted, but estimated.
const COUNTED_BYTES: i64 = 16 * 1024 * 1024;
/// The table every kind of caller has its id in, on Atom.
pub const PRINCIPALS: &str = "principals";

/// A row as text.
pub type Cells = Vec<Option<String>>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Table {
    pub name: String,
    pub rows: Option<i64>,
    /// `rows` is what PostgreSQL last estimated.
    pub estimated: bool,
    pub columns: Vec<Column>,
    pub checks: Vec<String>,
    pub indexes: Vec<Index>,
    pub triggers: Vec<Trigger>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Index {
    pub name: String,
    pub definition: String,
    pub unique: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trigger {
    pub name: String,
    pub definition: String,
    /// The function it runs; SQLite has what runs in the definition.
    pub function: Option<String>,
    pub enabled: bool,
    /// Atom or Proton makes it, not the app's migrations.
    pub built_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Page {
    pub columns: Vec<String>,
    pub rows: Vec<Cells>,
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

#[derive(Clone, Debug, PartialEq, Serialize)]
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

/// A statement as it is asked for: `POST /database/query`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub sql: String,
    /// It may change the database.
    #[serde(default)]
    pub write: bool,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "page")]
    pub limit: usize,
    /// What to call the records that columns of the answer name.
    #[serde(default)]
    pub names: Vec<Naming>,
    /// See the app's tables as this caller reads them.
    #[serde(default, rename = "as")]
    pub seen_as: Option<SeenAs>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SeenAs {
    pub caller: String,
    /// The tenant it works in; none is outside any.
    pub tenant: Option<String>,
}

fn page() -> usize {
    100
}

/// `GET /database`.
#[derive(Debug, Serialize)]
pub struct Tables {
    pub dialect: Dialect,
    pub items: Vec<TableInfo>,
}

#[derive(Debug, Serialize)]
pub struct TableInfo {
    #[serde(flatten)]
    pub table: Table,
    /// Whether the app keeps a model in it, or a model of the app names it.
    pub app: bool,
    /// The model whose records it holds.
    pub model: Option<String>,
}

/// Why a statement did not run.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// It would change the database, or is several statements, and may not.
    Writes,
    /// What is wrong with it.
    Statement(String),
}

impl Refusal {
    pub fn statement(why: &str) -> Self {
        Self::Statement(why.into())
    }

    /// What a database's error says of the statement: its code (an SQLSTATE,
    /// or SQLite's), its words, and its hint.
    pub fn of(code: Option<&str>, message: &str, hint: Option<&str>) -> Self {
        match code {
            // A read-only transaction, or a cursor over a `WITH` that writes.
            Some("25006") => return Self::Writes,
            Some("0A000") if message.contains("data-modifying") => return Self::Writes,
            // SQLite's authorizer: what Atom and Studio let it read and do.
            Some("23") => {
                return Self::Statement(format!(
                    "{message}: a batch takes no BEGIN, COMMIT or ROLLBACK of its own"
                ))
            }
            // PostgreSQL's statement timeout, and SQLite's interrupt.
            Some("57014" | "9") => {
                return Self::Statement(format!("stopped after {} seconds", LONGEST.as_secs()))
            }
            _ => {}
        }
        Self::Statement(match hint {
            Some(hint) => format!("{message} ({hint})"),
            None => message.to_string(),
        })
    }
}

impl Column {
    /// The table of the *other* record it names: a caller's id names itself.
    pub fn to(&self) -> Option<&str> {
        self.references.as_deref().filter(|_| self.name != "id")
    }
}

impl Table {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// The kind of caller its records are, on Atom.
    pub fn kind(&self) -> Option<&str> {
        let caller = self.column("id")?.references.as_deref() == Some(PRINCIPALS);
        let default = self.column("kind")?.default.as_deref()?;
        let kind = default.strip_prefix('\'')?.split_once('\'')?.0;
        caller.then_some(kind)
    }
}

/// The queries whose rows [`tables`] takes, in that order; an empty one has
/// none.
pub fn catalog(d: Dialect) -> [&'static str; 5] {
    match d {
        Dialect::Postgres => [PG_COLUMNS, PG_INDEXES, PG_CHECKS, PG_TRIGGERS, PG_SIZES],
        Dialect::Sqlite => [LITE_COLUMNS, LITE_INDEXES, LITE_CHECKS, LITE_TRIGGERS, ""],
    }
}

/// The tables by name, from what [`catalog`] gave. [`counts`] still has to
/// say how many rows those have that are not estimated.
pub fn tables(
    [columns, indexes, checks, triggers, sizes]: [Vec<Cells>; 5],
    d: Dialect,
) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    for mut r in columns.into_iter().filter(|r| r.len() == 7) {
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
                triggers: Vec::new(),
            }),
        }
    }
    let at: HashMap<String, usize> = (out.iter().enumerate())
        .map(|(i, t)| (t.name.clone(), i))
        .collect();
    for r in &indexes {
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
    for r in &checks {
        if let ([Some(table), Some(said)], Some(&i)) =
            (&r[..], r[0].as_ref().and_then(|t| at.get(t)))
        {
            debug_assert_eq!(&out[i].name, table);
            match d {
                Dialect::Postgres => out[i].checks.push(said.clone()),
                Dialect::Sqlite => out[i].checks.extend(checks_in(said)),
            }
        }
    }
    for r in triggers {
        let [Some(table), Some(name), Some(definition), function, enabled] = &r[..] else {
            continue;
        };
        if let Some(&i) = at.get(table) {
            out[i].triggers.push(Trigger {
                name: name.clone(),
                definition: definition.clone(),
                function: function.clone(),
                enabled: yes(enabled),
                built_in: built_in(table, name, definition),
            });
        }
    }
    for r in &sizes {
        let [Some(table), Some(estimate), Some(bytes)] = &r[..] else {
            continue;
        };
        let large = bytes.parse::<i64>().is_ok_and(|b| b > COUNTED_BYTES);
        if let (Some(&i), true) = (at.get(table), large) {
            out[i].estimated = true;
            out[i].rows = estimate.parse().ok().filter(|n| *n >= 0);
        }
    }
    out
}

/// Whether Atom or Proton makes a trigger, by its name: the database does not
/// say who did.
fn built_in(table: &str, name: &str, definition: &str) -> bool {
    const NAMES: [&str; 5] = [
        "principal_gone",
        "caller_revision",
        "issuer_bound_tenant",
        "resources_revision",
        "proton_fields",
    ];
    const STARTS: [&str; 6] = [
        "file_objects_queue_",
        "trg_certificate_",
        "trg_credentials_",
        "trg_direct_policies_",
        "trg_pki_authorities_",
        "trg_role_assignments_",
    ];
    // SQLite's triggers share one set of names, so theirs start with the table.
    let own = name.strip_prefix(table).and_then(|n| n.strip_prefix('_'));
    NAMES.contains(&name)
        || STARTS.iter().any(|s| name.starts_with(s))
        || own.is_some_and(|n| n == "revision" || NAMES.contains(&n))
        // Who may read each record of a model, kept by `materialize`.
        || definition.contains(&format!("{name}_refresh"))
        || ["insert", "update", "delete"]
            .iter()
            .any(|event| name.ends_with(&format!("_access_{table}_{event}")))
}

/// The queries that count the rows of the tables that are not estimated, for
/// [`counted`].
pub fn counts(tables: &[Table]) -> Vec<String> {
    let count: Vec<String> = (tables.iter().enumerate())
        .filter(|(_, t)| !t.estimated)
        .map(|(i, t)| format!("SELECT {i}, count(*) FROM {}", ident(&t.name)))
        .collect();
    // SQLite takes at most 500 of these at once.
    let some = count.chunks(200).map(|some| some.join(" UNION ALL "));
    some.collect()
}

pub fn counted(tables: &mut [Table], rows: &[Cells]) {
    for r in rows {
        if let [Some(i), Some(n)] = &r[..] {
            if let Some(t) = i.parse::<usize>().ok().and_then(|i| tables.get_mut(i)) {
                t.rows = n.parse().ok();
            }
        }
    }
}

/// The `CHECK (…)`s of a table's own SQL, which is all SQLite keeps of them.
fn checks_in(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = sql;
    while let Some((at, past)) = find_check(rest) {
        let mut depth = 0;
        let mut quote = None;
        let end = rest[past..].char_indices().find_map(|(i, c)| {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(past + i + 1)
        });
        let Some(end) = end else { break };
        out.push(format!("CHECK {}", &rest[past..end]));
        debug_assert!(at < end);
        rest = &rest[end..];
    }
    out
}

/// Where the word `CHECK` and the parenthesis after it are, outside of text.
fn find_check(sql: &str) -> Option<(usize, usize)> {
    let mut quote = None;
    let mut last = ' ';
    for (i, c) in sql.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, 'C' | 'c') if !last.is_alphanumeric() && last != '_' => {
                let word = sql.get(i..i + 5).unwrap_or("");
                let after = sql.get(i + 5..).unwrap_or("");
                let open = after.len() - after.trim_start().len();
                if word.eq_ignore_ascii_case("check") && after.trim_start().starts_with('(') {
                    return Some((i, i + 5 + open));
                }
            }
            _ => {}
        }
        last = c;
    }
    None
}

/// The tables that are the app's: those of its own models, the members, and
/// the ones these name directly.
pub fn app_tables(schema: &Schema, tables: &[Table]) -> BTreeSet<String> {
    let own: BTreeSet<&str> = (schema.models.values())
        .filter(|m| {
            matches!(m.origin, Origin::Project | Origin::Extended) || m.join || m.membership
        })
        .map(|m| m.table.as_str())
        .collect();
    let named = (tables.iter())
        .filter(|t| own.contains(t.name.as_str()))
        .flat_map(|t| t.columns.iter().filter_map(|c| c.references.as_deref()))
        .filter(|t| *t != PRINCIPALS);
    own.iter().copied().chain(named).map(String::from).collect()
}

/// The answer to `GET /database`.
pub fn listed(tables: Vec<Table>, schema: &Schema, dialect: Dialect) -> Tables {
    let own = app_tables(schema, &tables);
    let items = tables.into_iter().map(|table| TableInfo {
        app: own.contains(&table.name),
        model: (schema.models.values())
            .find(|m| m.table == table.name && !m.join)
            .map(|m| m.name.clone()),
        table,
    });
    Tables {
        dialect,
        items: items.collect(),
    }
}

/// The first word of a statement, past its comments; empty when there is
/// none.
pub fn verb(sql: &str) -> String {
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

/// One statement of a PostgreSQL batch: its text, without the `;` after it,
/// and its words outside strings, quoted names and comments.
#[derive(Debug)]
pub struct Statement<'a> {
    pub sql: &'a str,
    words: Vec<Word>,
}

/// A word in lower case, where it stands in its statement, and in how many
/// parentheses. One that is quoted is empty.
#[derive(Debug)]
struct Word {
    text: String,
    at: usize,
    parens: usize,
}

impl Statement<'_> {
    fn word(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| &w.text)
    }

    /// Why it may not run in a batch: it would begin or end a transaction of
    /// its own, and a batch runs in one, all of it or none. `SAVEPOINT` and
    /// `ROLLBACK TO` stay inside. To be asked once PostgreSQL has prepared
    /// it: it prepares one command at a time, so there is none behind this.
    pub fn own_transaction(&self) -> Option<Refusal> {
        let ends = match self.word(0) {
            "begin" | "start" | "commit" | "end" | "abort" => true,
            "prepare" => self.word(1) == "transaction",
            "rollback" => {
                let work = matches!(self.word(1), "transaction" | "work");
                self.word(1 + usize::from(work)) != "to"
            }
            _ => false,
        };
        let said = || {
            let words: Vec<&str> = self.words.iter().map(|w| w.text.as_str()).collect();
            words.join(" ").to_uppercase()
        };
        ends.then(|| own_transaction(&said()))
    }
}

/// What PostgreSQL's refusal to prepare several commands as one comes to in
/// a batch: [`statements`] did not tell them apart.
pub fn not_apart() -> Refusal {
    Refusal::statement("where one statement ends and the next begins is not clear: run them apart")
}

/// The statements of a PostgreSQL batch, as its lexer reads it: strings,
/// `E''` strings with their backslashes, quoted names, comments, nested ones
/// too, and `$tag$` bodies. A `;` in parentheses, or in the `BEGIN ATOMIC …
/// END` of a function or procedure, ends none.
///
/// Nothing rests on this being right: each is prepared before it runs, and
/// PostgreSQL refuses a piece that is not one whole command.
pub fn statements(sql: &str) -> Vec<Statement<'_>> {
    let b = sql.as_bytes();
    // As PostgreSQL has it, any byte past ASCII is part of a name.
    let starts = |c: u8| c.is_ascii_alphabetic() || c == b'_' || c >= 0x80;
    let run = |from: usize, dollar: bool| {
        let more = |c: &u8| starts(*c) || c.is_ascii_digit() || (dollar && *c == b'$');
        from + b[from..].iter().take_while(|c| more(c)).count()
    };
    // Past a quote that opened before `i`, to its end; `\\` escapes in E''.
    let quoted = |mut i: usize, q: u8, escapes: bool| {
        while i < b.len() {
            match b[i] {
                b'\\' if escapes => i += 2,
                c if c == q && b.get(i + 1) == Some(&q) => i += 2,
                c if c == q => return i + 1,
                _ => i += 1,
            }
        }
        b.len()
    };
    let mut out = Vec::new();
    let (mut i, mut from, mut some) = (0, 0, false);
    let (mut parens, mut depth) = (0usize, 0usize);
    let mut words: Vec<Word> = Vec::new();
    while i < b.len() {
        let (c, next, at) = (b[i], b.get(i + 1).copied(), i);
        let mut text = None;
        match c {
            b'-' if next == Some(b'-') => {
                let end = b[i..].iter().position(|c| matches!(c, b'\n' | b'\r'));
                i = end.map_or(b.len(), |n| i + n);
                continue;
            }
            b'/' if next == Some(b'*') => {
                let mut nested = 1;
                i += 2;
                while i < b.len() && nested > 0 {
                    match (b[i], b.get(i + 1)) {
                        (b'/', Some(b'*')) => (nested, i) = (nested + 1, i + 2),
                        (b'*', Some(b'/')) => (nested, i) = (nested - 1, i + 2),
                        _ => i += 1,
                    }
                }
                continue;
            }
            c if c.is_ascii_whitespace() || c == 0x0b => {
                i += 1;
                continue;
            }
            b';' if parens == 0 && depth == 0 => {
                let sql = &sql[from..i];
                let words = std::mem::take(&mut words);
                if std::mem::take(&mut some) {
                    out.push(Statement { sql, words });
                }
                i += 1;
                from = i;
                continue;
            }
            b'e' | b'E' if next == Some(b'\'') => {
                i = quoted(i + 2, b'\'', true);
                text = Some(String::new());
            }
            b'\'' | b'"' => {
                i = quoted(i + 1, c, false);
                text = Some(String::new());
            }
            // `$tag$`, the tag a name; `$1` is not.
            b'$' if next == Some(b'$') || next.is_some_and(starts) => {
                let end = run(i + 1, false);
                if b.get(end) == Some(&b'$') {
                    let tag = &sql[i..=end];
                    let close = sql[end + 1..].find(tag);
                    i = close.map_or(b.len(), |n| end + 1 + n + tag.len());
                    text = Some(String::new());
                } else {
                    i += 1;
                }
            }
            c if starts(c) => {
                i = run(i, true);
                text = Some(sql[at..i].to_lowercase());
            }
            _ => {
                match c {
                    b'(' => parens += 1,
                    b')' => parens = parens.saturating_sub(1),
                    _ => {}
                }
                i += 1;
            }
        }
        some = true;
        let Some(text) = text else { continue };
        let before = |n: usize| {
            let word = words.len().checked_sub(n).map(|i| &words[i]);
            word.map_or("", |w| w.text.as_str())
        };
        if parens == 0 && routine(&words) {
            // After AS, a name is taken for one.
            match text.as_str() {
                "atomic" if depth == 0 && before(1) == "begin" => depth = 1,
                "case" if depth > 0 && before(1) != "as" => depth += 1,
                "end" if depth > 0 && before(1) != "as" => depth -= 1,
                _ => {}
            }
        }
        let at = at - from;
        words.push(Word { text, at, parens });
    }
    if some {
        let sql = &sql[from..];
        out.push(Statement { sql, words });
    }
    out
}

/// Whether a statement that begins with `words` makes a function or a
/// procedure, whose body may be statements.
fn routine(words: &[Word]) -> bool {
    let w: Vec<&str> = words.iter().map(|w| w.text.as_str()).take(4).collect();
    matches!(
        w.as_slice(),
        ["create", "function" | "procedure", ..]
            | ["create", "or", "replace", "function" | "procedure", ..]
    )
}

/// On SQLite, whether a statement run as someone else, read with the
/// veil's [`Veil::probe`], may read `table` of `database`: none of `main`,
/// so that a table, however its name is written, is read through the veil.
/// SQLite's own tables say what there is, not what is in it.
pub fn probed_read(database: Option<&str>, table: &str) -> bool {
    database != Some("main") || table.starts_with("sqlite_")
}

/// On PostgreSQL, a view of what `sql`, one statement that reads, takes its
/// rows from, made over the veil's [`Veil::probe`]: PostgreSQL then keeps
/// what the statement's names stand for, which [`USED`] reads. `None` where
/// it reads no table.
pub fn using(sql: &str) -> Result<Option<String>, Refusal> {
    let said = statements(sql);
    let [one] = &said[..] else {
        return Err(not_apart());
    };
    let of = match one.word(0) {
        "show" => return Ok(None),
        // What it explains, past its options.
        "explain" => {
            let query = |w: &&Word| {
                w.parens == 0 && matches!(&*w.text, "select" | "with" | "values" | "table")
            };
            let query = one.words.iter().find(query).ok_or_else(|| {
                Refusal::statement("as someone else, only a query can be explained")
            })?;
            &one.sql[query.at..]
        }
        _ => one.sql,
    };
    // In EXISTS, its columns need neither names of their own nor types a
    // view may have.
    Ok(Some(format!(
        "CREATE TEMP VIEW veil_used AS SELECT EXISTS (\n{of}\n) AS used"
    )))
}

/// What PostgreSQL answers when what [`using`] makes a view of writes.
pub const NO_VIEW: [&str; 2] = ["0A000", "42601"];

/// What the view of [`using`] reads and calls, past PostgreSQL's own and the
/// veil: each a kind and a name, and the statement as PostgreSQL read it.
pub const USED: &str = "
SELECT DISTINCT 'table', c.relname::text
  FROM pg_rewrite r
  JOIN pg_depend d ON d.classid = 'pg_rewrite'::regclass AND d.objid = r.oid
  JOIN pg_class c ON d.refclassid = 'pg_class'::regclass AND c.oid = d.refobjid
 WHERE r.ev_class = 'pg_temp.veil_used'::regclass
   AND c.relnamespace NOT IN (pg_my_temp_schema(), 'pg_catalog'::regnamespace,
                              'information_schema'::regnamespace)
UNION ALL
SELECT DISTINCT 'function', p.proname::text
  FROM pg_rewrite r
  JOIN pg_depend d ON d.classid = 'pg_rewrite'::regclass AND d.objid = r.oid
  JOIN pg_proc p ON d.refclassid = 'pg_proc'::regclass AND p.oid = d.refobjid
 WHERE r.ev_class = 'pg_temp.veil_used'::regclass
   AND p.pronamespace NOT IN ('pg_catalog'::regnamespace, 'information_schema'::regnamespace)
   AND NOT EXISTS (SELECT 1 FROM pg_depend e
                    WHERE e.classid = 'pg_proc'::regclass AND e.objid = p.oid AND e.deptype = 'e')
UNION ALL
SELECT 'read', pg_get_viewdef('pg_temp.veil_used'::regclass)";

/// Why a statement that uses what [`USED`] gave may not run as someone else:
/// it reads a table past the veil, or calls what may.
pub fn past(used: &[Cells]) -> Option<Refusal> {
    // Functions that run SQL given as text, whose tables no one resolves
    // before they run, and what PostgreSQL keeps of the values in tables.
    let reads = |w: &str| {
        w.contains("_to_xml")
            || ["dblink", "crosstab"].iter().any(|f| w.starts_with(f))
            || ["ts_stat", "ts_rewrite", "connectby", "xpath_table"].contains(&w)
            || w == "pg_stats"
            || w.starts_with("pg_stats_ext")
            || w.starts_with("pg_statistic")
    };
    let call = |name: &str| {
        Refusal::statement(&format!(
            "{name}: as someone else, SQL may not use what can read tables past their rules"
        ))
    };
    used.iter().find_map(|r| match &r[..] {
        [Some(kind), Some(name)] => match kind.as_str() {
            "table" => Some(past_veil(name)),
            "function" => Some(call(name)),
            _ => {
                let said = statements(name);
                let mut words = said.iter().flat_map(|s| &s.words);
                words.find(|w| reads(&w.text)).map(|w| call(&w.text))
            }
        },
        _ => None,
    })
}

/// What a statement is told that names a table past the veil.
pub fn past_veil(said: &str) -> Refusal {
    Refusal::statement(&format!(
        "{said}: as someone else, a table is read only through their rules; \
         name it as it is, without its schema"
    ))
}

/// What a batch is told that would begin or end a transaction of its own.
pub fn own_transaction(word: &str) -> Refusal {
    Refusal::statement(&format!(
        "{word}: the statements run in one transaction, all of them or none; \
         leave out BEGIN, COMMIT and ROLLBACK"
    ))
}

/// How a statement that is only to read is run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    /// A page at a time.
    Paged,
    /// All of it: PostgreSQL opens no cursor over these.
    Whole,
}

/// How `sql` is read, or `None` where it is no statement that reads.
pub fn reading(sql: &str, d: Dialect) -> Option<Reading> {
    match (verb(sql).as_str(), d) {
        ("select" | "values" | "with", _) | ("table", Dialect::Postgres) => Some(Reading::Paged),
        ("explain" | "pragma", Dialect::Sqlite) => Some(Reading::Paged),
        ("explain" | "show", Dialect::Postgres) => Some(Reading::Whole),
        _ => None,
    }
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

/// What there is to see of `table`: what `sql` gives, with the `columns` it
/// says of it, and NULL in any other.
#[derive(Clone, Debug)]
pub struct Sight {
    pub table: String,
    pub columns: Vec<String>,
    pub sql: String,
}

/// What a statement is told that would change something as someone else.
pub fn only_reads() -> Refusal {
    Refusal::statement("as someone else, SQL only reads: a write would go past their rules")
}

/// The views that stand before the tables a statement names, so that it sees
/// what [`Sight`]s say of them.
#[derive(Debug)]
pub struct Veil {
    /// Puts them there, on the connection the statement runs on.
    pub put: String,
    /// Puts views of the same names and columns there that read nothing:
    /// a statement read with these reads a table of the app only by naming it
    /// itself, which [`probed_read`] refuses on SQLite, and [`past`] on
    /// PostgreSQL.
    pub probe: String,
    /// Takes them away again, where the connection stays.
    pub lift: String,
    pub unruled: Vec<String>,
}

/// The query whose rows [`veil`] takes: what a statement can read by name.
pub fn relations(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => PG_RELATIONS,
        Dialect::Sqlite => LITE_RELATIONS,
    }
}

/// The veil for `sql`, or why it may not run as someone else.
pub fn veil(
    sights: &[Sight],
    (sql, write): (&str, bool),
    relations: Vec<Cells>,
    d: Dialect,
) -> Result<Veil, Refusal> {
    // PostgreSQL would speak of the view it finds before the table.
    if write || ["insert", "update", "delete", "merge"].contains(&verb(sql).as_str()) {
        return Err(only_reads());
    }
    let mut there: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut home = String::new();
    for r in relations {
        if let Ok([Some(schema), Some(table), Some(column), Some(ty)]) = <[_; 4]>::try_from(r) {
            home = schema;
            there.entry(table).or_default().push((column, ty));
        }
    }
    let said = words(sql);
    if said
        .iter()
        .any(|(w, of)| *of && w.eq_ignore_ascii_case(&home))
    {
        return Err(Refusal::Statement(format!(
            "as someone else, name a table without `{home}.`: with it, the statement would go past their rules"
        )));
    }
    let stated = |t: &str| said.iter().any(|(w, _)| w.eq_ignore_ascii_case(t));
    let (mut first, mut then, mut lift, mut unruled) = (vec![], vec![], vec![], vec![]);
    let mut blanks = vec![];
    // Every table, not those the statement seems to name: a name may be
    // written in ways no reading of the words foresees, and what is not
    // veiled would show all its rows.
    for (i, (table, columns)) in there.iter().enumerate() {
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
        let blank: Vec<String> = (columns.iter())
            .map(|(name, ty)| match ty.is_empty() {
                true => format!("NULL AS {}", ident(name)),
                false => format!("CAST(NULL AS {ty}) AS {}", ident(name)),
            })
            .collect();
        blanks.push(format!(
            "CREATE TEMP VIEW veil_{i} AS SELECT {} WHERE 1 = 0",
            blank.join(", ")
        ));
        // What a table gives is worked out as it is read. PostgreSQL binds a
        // view's tables as it is made; SQLite looks names up as it reads, so
        // there they say whose they are, or the views would read themselves.
        let rows = match (sight, d) {
            (Some(s), Dialect::Postgres) => format!("SELECT {select} FROM ({}) r", s.sql),
            (Some(s), Dialect::Sqlite) => {
                // SQLite's names are the same in any case.
                let known = |t: &str| there.keys().any(|k| k.eq_ignore_ascii_case(t));
                let own = qualified(&s.sql, &home, known);
                format!("SELECT {select} FROM ({own}) r")
            }
            (None, _) => format!("SELECT {select} WHERE 1 = 0"),
        };
        if sight.is_none() && stated(table) {
            unruled.push(table.clone());
        }
        // All of them read the tables before any takes a table's name.
        first.push(format!("CREATE TEMP VIEW veil_{i} AS {rows}"));
        let table = ident(table);
        then.push(format!(
            "CREATE TEMP VIEW {table} AS SELECT * FROM veil_{i}"
        ));
        lift.push(format!(
            "DROP VIEW IF EXISTS temp.{table}; DROP VIEW IF EXISTS temp.veil_{i}"
        ));
    }
    blanks.extend(then.iter().cloned());
    first.append(&mut then);
    // Never nothing, which a database may not take for a statement.
    first.push("SELECT 1".into());
    blanks.push("SELECT 1".into());
    lift.push("SELECT 1".into());
    Ok(Veil {
        put: first.join("; "),
        probe: blanks.join("; "),
        lift: lift.join("; "),
        unruled,
    })
}

/// `sql` with each table it reads by name, a name right after `FROM` or
/// `JOIN` that `table` knows, quoted or not, said to be `schema`'s.
/// Nothing in a string or a quoted name is taken for a word.
fn qualified(sql: &str, schema: &str, table: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(sql.len() + 64);
    let mut rest = sql;
    // Whether the last word was FROM or JOIN, with only space after it.
    let mut after = false;
    while let Some(c) = rest.chars().next() {
        match c {
            '\'' | '"' => {
                // To the closing quote; a doubled one stays inside.
                let mut end = 1;
                let bytes = rest.as_bytes();
                while end < bytes.len() {
                    if bytes[end] == c as u8 {
                        if bytes.get(end + 1) == Some(&(c as u8)) {
                            end += 2;
                            continue;
                        }
                        end += 1;
                        break;
                    }
                    end += 1;
                }
                let quoted = &rest[..end];
                if c == '"' && after {
                    let name = quoted[1..quoted.len().saturating_sub(1)].replace("\"\"", "\"");
                    if table(&name) {
                        out.push_str(&ident(schema));
                        out.push('.');
                    }
                }
                out.push_str(quoted);
                rest = &rest[end..];
                after = false;
            }
            c if c.is_alphanumeric() || c == '_' => {
                let end = rest
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                let word = &rest[..end];
                if after && table(word) {
                    out.push_str(&ident(schema));
                    out.push('.');
                }
                after = word.eq_ignore_ascii_case("from") || word.eq_ignore_ascii_case("join");
                out.push_str(word);
                rest = &rest[end..];
            }
            c => {
                if !c.is_whitespace() {
                    after = false;
                }
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// The app's tables as the caller in `ctx` reads them: the records and fields
/// a list of each model gives it.
pub fn sights(schema: &Schema, ctx: &AccessContext, d: Dialect) -> Result<Vec<Sight>, String> {
    // The table behind a set is Proton's own: no rule is about it.
    let models = schema.models.values().filter(|m| !m.join);
    models
        .map(|m| {
            let plan = contract::table_plan(schema, &m.name, ctx, d)?;
            let values = plan.binds.iter().map(|b| bound(b, d));
            let values = values.collect::<Result<Vec<_>, _>>()?;
            Ok(Sight {
                table: m.table.clone(),
                columns: plan.columns.into_iter().map(|c| c.name).collect(),
                sql: contract::placeholders(&plan.sql, d, |n| values[n - 1].clone()),
            })
        })
        .collect()
}

/// A plan's value as SQL, of the type it would be bound as.
pub(crate) fn bound(b: &Bind, d: Dialect) -> Result<String, String> {
    let pg = d == Dialect::Postgres;
    let id = matches!(
        b.ty,
        ColumnType::Id
            | ColumnType::Scalar {
                scalar: Scalar::Uuid
            }
    );
    let (text, ty) = match (&b.value, b.ty) {
        (Some(Value::Text(s)), _) if id => (
            Some(id_literal(s, d).ok_or_else(|| format!("`{s}` is not an id"))?),
            "uuid",
        ),
        (Some(Value::Int(i)), _) => (Some(format!("({i})")), "bigint"),
        (Some(Value::Bool(b)), _) if pg => (Some(b.to_string()), "boolean"),
        (Some(Value::Bool(b)), _) => (Some(u8::from(*b).to_string()), "boolean"),
        (
            value,
            ColumnType::Scalar {
                scalar: Scalar::Json,
            },
        ) => (text_of(value).map(|s| quoted(s, d)), "jsonb"),
        (Some(Value::Text(s)), _) => (Some(quoted(s, d)), "text"),
        (None, _) if id => (None, "uuid"),
        (
            None,
            ColumnType::Scalar {
                scalar: Scalar::Bool,
            },
        ) => (None, "boolean"),
        (None, ColumnType::Scalar { scalar }) if scalar.is_numeric() => (None, "bigint"),
        (None, _) => (None, "text"),
    };
    let text = text.unwrap_or_else(|| "NULL".into());
    Ok(match pg {
        true => format!("{text}::{ty}"),
        false => text,
    })
}

fn text_of(value: &Option<Value>) -> Option<&str> {
    match value {
        Some(Value::Text(s)) => Some(s),
        _ => None,
    }
}

/// The query for who `caller` is in `tenant`, from the app's own tables:
/// [`context`] takes its row. `platform` says whether the database has Atom's
/// table of platform roles, which an app's migrations do not make.
pub fn caller_sql(
    schema: &Schema,
    of: &SeenAs,
    platform: bool,
    d: Dialect,
) -> Result<String, String> {
    let id = |s: &str| id_literal(s, d).ok_or_else(|| format!("`{s}` is not an id"));
    let caller = id(&of.caller)?;
    let tenant = match &of.tenant {
        Some(t) => id(t)?,
        None => "NULL".into(),
    };
    let (uuid, roles, held, no) = match d {
        Dialect::Postgres => (
            "::uuid",
            "COALESCE(to_json(m.roles)::text, '[]')",
            "COALESCE(json_agg(pr.role)::text, '[]')",
            "false",
        ),
        Dialect::Sqlite => (
            "",
            "COALESCE(m.roles, '[]')",
            "json_group_array(pr.role)",
            "0",
        ),
    };
    let kinds = schema.principal_models().filter(|m| !m.external);
    let kinds: Vec<String> = kinds
        .filter_map(|m| {
            let kind = quoted(m.principal.as_ref()?.as_str(), d);
            let home = match schema.tenant_field(m) {
                Some(f) => format!("k.{}", ident(&m.fields[f].column)),
                None => format!("NULL{uuid}"),
            };
            Some(format!(
                "SELECT k.id, {kind} AS kind, {home} AS tenant_id, k.status, k.deleted_at FROM {} k WHERE k.id = {caller}{uuid}",
                ident(&m.table)
            ))
        })
        .collect();
    if kinds.is_empty() {
        return Err("the app has no callers".into());
    }
    let kinds = kinds.join(" UNION ALL ");
    let platform = match platform {
        true => format!("(SELECT {held} FROM platform_roles pr WHERE pr.principal_id = e.id)"),
        false => "'[]'".into(),
    };
    Ok(format!(
        "SELECT e.kind, COALESCE(m.status = 'active', {no}), {roles}, {platform},
       COALESCE(e.status = 'active' AND e.deleted_at IS NULL
         AND (a.tenant IS NULL OR e.tenant_id IS NULL OR e.tenant_id = a.tenant)
         AND (e.tenant_id IS NULL OR EXISTS (SELECT 1 FROM tenants h
              WHERE h.id = e.tenant_id AND h.status = 'active' AND h.deleted_at IS NULL))
         AND (a.tenant IS NULL OR EXISTS (SELECT 1 FROM tenants t
              WHERE t.id = a.tenant AND t.status = 'active' AND t.deleted_at IS NULL)), {no}),
       (SELECT z.time_zone FROM tenants z WHERE z.id = a.tenant)
  FROM ({kinds}) e
  CROSS JOIN (SELECT {tenant}{uuid} AS tenant) a
  LEFT JOIN tenant_memberships m ON m.principal_id = e.id AND m.tenant_id = a.tenant"
    ))
}

/// The access context of `of` at `now` (Unix seconds), from the rows
/// [`caller_sql`] gave, or why it is allowed nothing. Of the roles it holds
/// on the platform only those the app's rules name count.
pub fn context(
    schema: &Schema,
    of: &SeenAs,
    rows: &[Cells],
    now: i64,
) -> Result<AccessContext, String> {
    let Some([Some(kind), member, roles, platform, active, zone]) = rows.first().map(|r| &r[..])
    else {
        return Err("the caller is not registered".into());
    };
    if !yes(active) {
        return Err("the caller or the tenant is not active".into());
    }
    let list = |s: &Option<String>| -> BTreeSet<String> {
        let list = s.as_deref().and_then(|s| serde_json::from_str(s).ok());
        list.unwrap_or_default()
    };
    let named = schema.platform_roles();
    Ok(AccessContext {
        caller: Caller {
            kind: kind.clone(),
            id: Value::Text(of.caller.clone()),
        },
        tenant: of.tenant.clone().map(Value::Text),
        member: yes(member),
        roles: list(roles),
        scopes: None,
        scoped_records: Vec::new(),
        now,
        clock: crate::clock::Clock::at(now, zone.as_deref()),
        platform_roles: list(platform).intersection(&named).cloned().collect(),
        context: BTreeMap::new(),
    })
}

/// The query for what the records are called that `n` is about; its rows are
/// for [`Page::name`].
pub fn naming(page: &Page, n: &Naming, d: Dialect) -> Option<String> {
    let at = page.columns.iter().position(|c| *c == n.column)?;
    let mut ids: Vec<&str> = page.rows.iter().filter_map(|r| r[at].as_deref()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return None;
    }
    let ids: Vec<String> = ids.into_iter().map(|id| any_literal(id, d)).collect();
    let (label, table) = (ident(&n.label), ident(&n.table));
    let ids = ids.join(", ");
    Some(format!(
        "SELECT id, {label} FROM {table} WHERE id IN ({ids})"
    ))
}

impl Page {
    /// Take what the query [`naming`] made for `n` found.
    pub fn name(&mut self, n: &Naming, found: Vec<Cells>) {
        let names = self.names.entry(n.column.clone()).or_default();
        for mut r in found {
            if let (Some(Some(label)), Some(Some(id))) = (r.pop(), r.pop()) {
                let table = n.table.clone();
                names.insert(id, Name { table, label });
            }
        }
    }
}

/// `text` as SQL.
pub fn quoted(text: &str, d: Dialect) -> String {
    let text = text.replace('\'', "''");
    match d {
        // What a backslash means then does not depend on a setting.
        Dialect::Postgres if text.contains('\\') => {
            format!("E'{}'", text.replace('\\', "\\\\"))
        }
        _ => format!("'{text}'"),
    }
}

/// A UUID as SQL, or `None` where it is not one.
pub(crate) fn id_literal(id: &str, d: Dialect) -> Option<String> {
    let hex = hex_of(id)?;
    Some(match d {
        Dialect::Postgres => format!("'{id}'"),
        Dialect::Sqlite => format!("x'{hex}'"),
    })
}

/// The digits of a UUID.
fn hex_of(id: &str) -> Option<String> {
    let dashes = |(i, c): (usize, char)| match i {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    };
    (id.len() == 36 && id.char_indices().all(dashes)).then(|| id.replace('-', "").to_lowercase())
}

/// A value of a column whose type is not known: on SQLite, an id that reads
/// as a UUID may be kept as its bytes, or as text.
fn any_literal(value: &str, d: Dialect) -> String {
    let text = quoted(value, d);
    match (d, hex_of(value)) {
        (Dialect::Postgres, _) => text,
        (_, Some(hex)) => format!("x'{hex}', {text}"),
        _ if value.parse::<i64>().is_ok() => format!("{value}, {text}"),
        _ => text,
    }
}

/// `value`, not longer than an answer holds.
pub fn cut(text: &str) -> String {
    match text.char_indices().nth(MOST_TEXT) {
        Some((end, _)) => format!(
            "{}… ({} characters in all)",
            &text[..end],
            text.chars().count()
        ),
        None => text.to_string(),
    }
}

/// SQLite's bytes as text: sixteen are an id on Atom.
pub fn blob(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if bytes.len() != 16 {
        return cut(&format!("x'{hex}'"));
    }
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

fn yes(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("t" | "1" | "true"))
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

const PG_TRIGGERS: &str = "
SELECT t.relname, g.tgname, pg_get_triggerdef(g.oid, true), pg_get_functiondef(g.tgfoid), g.tgenabled <> 'D'
  FROM pg_trigger g JOIN pg_class t ON t.oid = g.tgrelid
 WHERE NOT g.tgisinternal AND t.relnamespace = current_schema()::regnamespace
 ORDER BY 1, 2";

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

const LITE_CHECKS: &str = "
SELECT name, sql FROM sqlite_master
 WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
 ORDER BY name";

const LITE_TRIGGERS: &str = "
SELECT tbl_name, name, sql, NULL, 1 FROM sqlite_master
 WHERE type = 'trigger'
 ORDER BY 1, 2";

#[cfg(test)]
mod tests {

    #[test]
    fn a_batch_may_not_end_its_transaction() {
        let refused = |sql: &str| {
            let of = statements(sql);
            of.iter().any(|s| s.own_transaction().is_some())
        };
        for sql in [
            "INSERT INTO t (begin) VALUES (1); COMMIT; SELECT x",
            "CREATE TABLE t (begin atomic, \"end\" INT); COMMIT",
            "SELECT begin FROM t WHERE begin > 0; ROLLBACK",
            "CREATE TABLE trigger_log (trigger TEXT, begin INT); COMMIT",
            "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; END; COMMIT",
            "CREATE FUNCTION f() RETURNS TABLE (begin int) LANGUAGE sql AS 'SELECT 1'; COMMIT",
            "CREATE FUNCTION begin() RETURNS int LANGUAGE sql AS 'SELECT 1'; COMMIT",
            "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC SELECT 1 AS case; END; COMMIT",
            "-- a\rCOMMIT",
            "/* /* */ */ COMMIT",
            "SELECT 1 €; COMMIT",
            "SELECT E'it\\'s'; COMMIT",
            "SELECT E'\\\\'; COMMIT",
            "/* a /* nested */ comment */ COMMIT",
            "SELECT $1; COMMIT",
            "INSERT INTO t VALUES (1); COMMIT; SELECT x",
            "begin; insert into t values (1)",
            "insert into t values (1);\nrollback",
            "END",
            "start transaction; select 1",
            "abort",
            "prepare transaction 'x'",
            "/* c */ Commit Transaction;",
            "ROLLBACK TRANSACTION",
            "rollback and chain",
        ] {
            assert!(refused(sql), "{sql}");
        }
        for sql in [
            "INSERT INTO t VALUES (1); SAVEPOINT a; ROLLBACK TO a; RELEASE a",
            "rollback transaction to savepoint a",
            "rollback work to a",
            "SELECT 'commit; begin'; SELECT \"end\"",
            "SELECT E'\\'; commit; '",
            "-- commit\nSELECT 1",
            "/* a /* b */ commit; */ SELECT 1",
            "CREATE FUNCTION f() RETURNS int AS $$ BEGIN COMMIT; RETURN 1; END $$ LANGUAGE plpgsql",
            "CREATE FUNCTION f() RETURNS int AS $body$ COMMIT; $body$ LANGUAGE sql",
            "CREATE OR REPLACE PROCEDURE g() BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 1 END; END; SELECT 3",
            "SELECT CASE WHEN true THEN 1 END; UPDATE t SET begin_at = 1",
        ] {
            assert!(!refused(sql), "{sql}");
        }
    }

    #[test]
    fn what_a_statement_uses_is_asked_of_the_query_it_explains() {
        let of = |sql| using(sql).map(|v| v.map(|v| v.split('\n').nth(1).unwrap().to_string()));
        assert_eq!(of("SELECT 1;").unwrap().unwrap(), "SELECT 1");
        assert_eq!(of("SHOW work_mem").unwrap(), None);
        for explain in [
            "EXPLAIN ",
            "explain (analyze, format json) ",
            "EXPLAIN VERBOSE ",
        ] {
            let sql = format!("SELECT 1; {explain}TABLE t");
            assert!(using(&sql).is_err());
            let sql = format!("/* é */ {explain}TABLE t");
            let read = using(&sql).unwrap().unwrap();
            assert!(read.contains("(\nTABLE t\n)"), "{read}");
        }
        assert!(using("EXPLAIN DELETE FROM t").is_err());
    }

    #[test]
    fn a_batch_is_told_apart() {
        let of = |sql| -> Vec<String> {
            let of = statements(sql).into_iter();
            of.map(|s| s.sql.trim().to_string()).collect()
        };
        assert_eq!(
            of(";; SELECT 1; -- one\n; SELECT ';' ;"),
            ["SELECT 1", "SELECT ';'"]
        );
        assert_eq!(of(" /* none */ "), [""; 0]);
        // Names and marks past ASCII, and what never ends, end the reading.
        for one in [
            "SELECT 1 €",
            "SELECT 😀\u{a0}é FROM t",
            "SELECT $é$ a; b $é$",
            "SELECT 'open; é",
            "SELECT E'\\",
            "SELECT $a$ open;",
            "SELECT $1",
            "CREATE RULE r AS ON INSERT TO t DO ALSO (SELECT 1; SELECT 2)",
            "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 2 END; END",
            "DO $$ BEGIN PERFORM 1; END $$",
        ] {
            assert_eq!(of(one), [one]);
        }
    }

    use super::*;

    #[test]
    fn tables_read_by_name_say_whose_they_are() {
        let known = |t: &str| ["order", "a\"b", "tenant_memberships"].contains(&t);
        let q = |sql| qualified(sql, "main", known);
        assert_eq!(
            q("SELECT t.\"order\" FROM \"order\" t JOIN\n  \"tenant_memberships\" m ON 1"),
            "SELECT t.\"order\" FROM \"main\".\"order\" t JOIN\n  \"main\".\"tenant_memberships\" m ON 1"
        );
        // Not in a string, not another table, not a column, a doubled quote kept.
        assert_eq!(
            q("SELECT 'FROM \"order\"' FROM \"other\" WHERE x IN (select 1 from \"a\"\"b\")"),
            "SELECT 'FROM \"order\"' FROM \"other\" WHERE x IN (select 1 from \"main\".\"a\"\"b\")"
        );
        assert_eq!(
            q("SELECT 1 FROM (SELECT 2) \"order\""),
            "SELECT 1 FROM (SELECT 2) \"order\""
        );
        assert_eq!(
            q("SELECT 'it''s' FROM \"order\""),
            "SELECT 'it''s' FROM \"main\".\"order\""
        );
        assert_eq!(
            q("SELECT 'open"),
            "SELECT 'open",
            "an open string is left as it is"
        );
        assert_eq!(
            q("SELECT * FROM order, other JOIN tenant_memberships ON from_x = order"),
            "SELECT * FROM \"main\".order, other JOIN \"main\".tenant_memberships ON from_x = order"
        );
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

    #[test]
    fn sqlite_says_the_checks_of_a_table_in_its_sql() {
        let sql = "CREATE TABLE t (a TEXT CHECK (a IN ('x)', 'check (y)')), check_b INT, CHECK (length(a) > (1)))";
        assert_eq!(
            checks_in(sql),
            [
                "CHECK (a IN ('x)', 'check (y)'))",
                "CHECK (length(a) > (1))"
            ]
        );
    }

    /// Those that Atom's migrations leave, on both databases.
    #[test]
    fn atoms_own_triggers_are_told_from_the_apps() {
        let atoms = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../migrations");
        for folder in [atoms.to_string(), format!("{atoms}/sqlite")] {
            let mut files: Vec<_> = (std::fs::read_dir(&folder).unwrap())
                .map(|f| f.unwrap().path())
                .filter(|f| f.extension().is_some_and(|e| e == "sql"))
                .collect();
            files.sort();
            let mut live = BTreeSet::new();
            for file in files {
                let text = std::fs::read_to_string(file).unwrap();
                let words: Vec<&str> = (text.split_whitespace())
                    .filter(|w| !["IF", "EXISTS"].contains(w))
                    .collect();
                for w in words.windows(3).filter(|w| w[1] == "TRIGGER") {
                    let name = w[2].trim_matches(['"', ';']).to_string();
                    match w[0] {
                        "DROP" => live.remove(&name),
                        _ => live.insert(name),
                    };
                }
            }
            assert!(live.len() > 10, "{live:?}");
            live.retain(|name| !built_in("credentials", name, ""));
            assert!(live.is_empty(), "not told as Atom's: {live:?}");
        }
        for (table, name) in [
            ("human", "human_principal_gone"),
            ("human", "human_revision"),
            ("tag", "note_access_tag_insert"),
        ] {
            assert!(built_in(table, name, ""), "{name}");
        }
        let refresh = "EXECUTE FUNCTION note_access_refresh()";
        assert!(built_in("tag", "note_access", refresh));
        for own in [
            "profile_follows_membership",
            "trg_order_total",
            "log_access",
        ] {
            assert!(!built_in("human", own, ""), "{own}");
        }
    }

    #[test]
    fn a_value_is_written_as_it_would_be_bound() {
        let bind = |value, scalar| Bind {
            value,
            ty: ColumnType::Scalar { scalar },
            source: contract::Source::Now,
        };
        let (pg, lite) = (Dialect::Postgres, Dialect::Sqlite);
        let text = bind(Some(Value::Text("it's \\ a".into())), Scalar::Text);
        assert_eq!(bound(&text, pg).unwrap(), "E'it''s \\\\ a'::text");
        assert_eq!(bound(&text, lite).unwrap(), "'it''s \\ a'");
        let id = "00000000-0000-4000-8000-00000000000a";
        let id = bind(Some(Value::Text(id.into())), Scalar::Uuid);
        assert_eq!(
            bound(&id, lite).unwrap(),
            "x'0000000000004000800000000000000a'"
        );
        assert_eq!(bound(&bind(None, Scalar::Uuid), pg).unwrap(), "NULL::uuid");
        let n = bind(Some(Value::Int(-1)), Scalar::Int);
        assert_eq!(bound(&n, pg).unwrap(), "(-1)::bigint");
        assert!(bound(&bind(Some(Value::Text("1".into())), Scalar::Uuid), pg).is_err());
    }
}

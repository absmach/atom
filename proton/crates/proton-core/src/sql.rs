//! SQL generation: tables from the Schema IR, and row filters from the
//! Policy IR. Filters use the same two-valued semantics as the evaluator and
//! the solver: a comparison that reads a NULL is false, so `NOT` cannot turn
//! an unknown into a grant.
//!
//! Filters take named parameters: `:caller`, `:caller_kind`, `:tenant`,
//! `:now`, and `:role_<name>` when roles are not folded in. Tenant membership
//! is checked when the request starts, before any query runs.

use crate::diag::Diagnostic;
use crate::policy::Op;
use crate::policy::{Action, Pred, Target, Term};
use crate::schema::{Field, FieldType, Lit, Model, Runtime, Scalar, Schema, Scope, Stamp};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    pub fn parse(s: &str) -> Option<Dialect> {
        match s {
            "sqlite" => Some(Dialect::Sqlite),
            "postgres" | "pg" => Some(Dialect::Postgres),
            _ => None,
        }
    }

    fn int(self) -> &'static str {
        match self {
            Dialect::Sqlite => "INTEGER",
            Dialect::Postgres => "BIGINT",
        }
    }

    pub fn bool_lit(self, b: bool) -> &'static str {
        match (self, b) {
            (Dialect::Sqlite, true) => "1",
            (Dialect::Sqlite, false) => "0",
            (Dialect::Postgres, true) => "TRUE",
            (Dialect::Postgres, false) => "FALSE",
        }
    }
}

/// A random version-4 UUID as 16 bytes: the default Atom's SQLite tables give
/// their ids.
const SQLITE_UUID_V4: &str = "unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))";

/// Atom's own patterns as SQLite writes them without regular expressions,
/// so its file stays one any tool may write; none for another pattern.
fn portable(p: &str, col: &str) -> Option<String> {
    use crate::schema::{TENANT_ALIAS, TRIMMED, UUID_SHAPED};
    let space = "char(32, 9, 10, 11, 12, 13)";
    let hex = |c: &str| format!("length({c}) = 32 AND {c} NOT GLOB '*[^0-9a-f]*'");
    Some(match p {
        TENANT_ALIAS => format!(
            "length({col}) BETWEEN 1 AND 63 AND {col} NOT GLOB '*[^a-z0-9-]*' AND {col} GLOB '[a-z0-9]*' AND {col} GLOB '*[a-z0-9]'"
        ),
        UUID_SHAPED => format!(
            "({}) OR ({col} GLOB '????????-????-????-????-????????????' AND {})",
            hex(col),
            hex(&format!("replace({col}, '-', '')"))
        ),
        TRIMMED => format!(
            "{col} <> '' AND {col} NOT GLOB '[' || {space} || ']*' AND {col} NOT GLOB '*[' || {space} || ']'"
        ),
        _ => return None,
    })
}

/// A timestamp column set when the row is made, as Atom keeps them.
fn atom_now(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => "TIMESTAMPTZ NOT NULL DEFAULT now()",
        Dialect::Sqlite => "TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')",
    }
}

/// SQLite's expression for a new random UUID, as Atom's ids are made.
pub fn sqlite_uuid() -> &'static str {
    SQLITE_UUID_V4
}

/// The column type of ids and of references to them.
fn id_type(schema: &Schema, d: Dialect) -> &'static str {
    match (schema.runtime, d) {
        (Runtime::Proton, _) => d.int(),
        (Runtime::Atom, Dialect::Postgres) => "UUID",
        (Runtime::Atom, Dialect::Sqlite) => "BLOB",
    }
}

/// A model's primary key column.
fn id_column(schema: &Schema, d: Dialect) -> String {
    match (schema.runtime, d) {
        (Runtime::Proton, _) => format!("id {} PRIMARY KEY", d.int()),
        (Runtime::Atom, Dialect::Postgres) => {
            "id UUID PRIMARY KEY DEFAULT gen_random_uuid()".into()
        }
        (Runtime::Atom, Dialect::Sqlite) => {
            format!("id BLOB PRIMARY KEY NOT NULL DEFAULT ({SQLITE_UUID_V4})")
        }
    }
}

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub(crate) fn text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A name of the rules as a parameter's: letters, digits and `_`.
pub(crate) fn param_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// A model's columns in PostgreSQL, each with its type.
pub(crate) fn typed_columns(schema: &Schema, m: &Model) -> Vec<(String, String)> {
    let columns = build(schema, m, Dialect::Postgres).0.columns;
    (columns.into_iter())
        .map(|(name, definition)| {
            let rest = definition
                .strip_prefix(&ident(&name))
                .or(definition.strip_prefix(&name));
            let ty = rest.and_then(|r| r.split_whitespace().next());
            (name, ty.unwrap_or("text").to_string())
        })
        .collect()
}

/// Column holding the kind of a principal reference.
pub fn kind_column(column: &str) -> String {
    format!("{}_kind", column.trim_end_matches("_id"))
}

/// Models in an order where references point backwards when possible.
pub fn table_order(schema: &Schema) -> Vec<&Model> {
    let mut done: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    let mut pending: Vec<&Model> = schema.models.values().collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|m| {
            let ready = m.fields.values().all(|f| match &f.ty {
                FieldType::Ref { target } => target == &m.name || done.contains(target.as_str()),
                _ => true,
            });
            if ready {
                done.insert(&m.name);
                out.push(*m);
            }
            !ready
        });
        if pending.len() == before {
            out.append(&mut pending);
        }
    }
    out
}

/// A table as generated: what `CREATE TABLE` says, kept in parts so that
/// two versions can be compared column by column (see `migrate`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    /// Column name and its definition (`"name" TEXT NOT NULL`).
    pub columns: Vec<(String, String)>,
    /// Table constraints: foreign keys, unique keys.
    pub constraints: Vec<String>,
    /// Index name and its `CREATE INDEX` statement; on SQLite triggers too,
    /// which go with the table as its indexes do.
    pub indexes: Vec<(String, String)>,
}

impl Table {
    pub fn create(&self) -> String {
        let body: Vec<String> = self
            .columns
            .iter()
            .map(|(_, def)| format!("  {def}"))
            .chain(self.constraints.iter().map(|c| format!("  {c}")))
            .collect();
        let mut s = format!(
            "CREATE TABLE {} (\n{}\n);\n",
            ident(&self.name),
            body.join(",\n")
        );
        for (_, ix) in &self.indexes {
            s.push_str(ix);
            s.push('\n');
        }
        s
    }
}

/// The runtime's own (`@external`) tables, as the model reads them: for a
/// sandbox to test the rules on, never for a migration.
pub fn external_tables(schema: &Schema, d: Dialect) -> Vec<Table> {
    table_order(schema)
        .into_iter()
        .filter(|m| m.external)
        .map(|m| table(schema, m, d))
        .collect()
}

/// [`external_tables`] as `CREATE TABLE` statements.
pub fn external_ddl(schema: &Schema, d: Dialect) -> String {
    external_tables(schema, d)
        .iter()
        .map(|t| t.create() + "\n")
        .collect()
}

/// `CREATE TABLE` statements for every model, and on Atom the view of its
/// callers.
pub fn ddl(schema: &Schema, d: Dialect) -> String {
    let mut s: String = tables(schema, d)
        .iter()
        .map(|t| t.create() + "\n")
        .collect();
    if s.contains(TRIGRAMS) {
        s.insert_str(0, &format!("{TRIGRAMS_EXTENSION}\n\n"));
    }
    if s.contains(crate::overlap::GIST) {
        s.insert_str(0, &format!("{}\n\n", crate::overlap::GIST_EXTENSION));
    }
    if let Some(v) = principal_view(schema, d) {
        s.push_str(&v);
    }
    s
}

/// On Atom: `principal_info`, what Atom's sign-in reads of any caller, one
/// row per caller across the principal models' tables. Recreate it whenever
/// a principal model changes.
pub fn principal_view(schema: &Schema, d: Dialect) -> Option<String> {
    if schema.runtime != Runtime::Atom {
        return None;
    }
    let null_id = match d {
        Dialect::Postgres => "CAST(NULL AS UUID)",
        Dialect::Sqlite => "NULL",
    };
    let parts: Vec<String> = schema
        .principal_models()
        .filter(|m| !m.external)
        .map(|m| {
            let tenant = schema
                .tenant_field(m)
                .map_or(null_id.to_string(), |f| format!("t.{}", ident(&m.fields[f].column)));
            format!(
                "SELECT t.id, t.\"kind\", t.\"name\", t.\"status\", t.\"managed_by\", t.\"alias\", t.\"external_id\", {tenant} AS tenant_id, t.\"created_at\", t.\"deleted_at\" FROM {} t",
                ident(&m.table)
            )
        })
        .collect();
    (!parts.is_empty()).then(|| {
        format!(
            "CREATE VIEW \"principal_info\" AS\n{};\n",
            parts.join("\nUNION ALL\n")
        )
    })
}

/// Every model's table, in an order where references point backwards; not
/// the runtime's own (`@external`) tables.
pub fn tables(schema: &Schema, d: Dialect) -> Vec<Table> {
    let atom = (schema.runtime == Runtime::Atom).then(|| principals_table(schema, d));
    atom.into_iter()
        .chain(
            table_order(schema)
                .into_iter()
                .filter(|m| !m.external)
                .map(|m| table(schema, m, d)),
        )
        .collect()
}

/// Why a table has an index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Origin {
    /// `@indexes`, with these fields.
    Declared(Vec<String>),
    /// `@unique`, with these fields.
    Unique(Vec<String>),
    /// `@search`, of this field.
    Search(String),
    /// Proton's own: what it is for.
    Automatic(&'static str),
}

/// An index of a model's table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Index {
    pub model: String,
    pub table: String,
    /// `None` for a `UNIQUE` constraint, which the database names.
    pub name: Option<String>,
    /// Its `CREATE INDEX` statement, or the constraint.
    pub sql: String,
    pub origin: Origin,
}

/// Every index the schema gives its tables, but for the primary keys.
pub fn indexes(schema: &Schema, d: Dialect) -> Vec<Index> {
    let mut out = Vec::new();
    for m in table_order(schema).into_iter().filter(|m| !m.external) {
        let (t, mut origins) = build(schema, m, d);
        let named = t.indexes.into_iter().map(|(n, sql)| (Some(n), sql));
        let constraints = t.constraints.into_iter().map(|c| (None, c));
        for (name, sql) in constraints.chain(named) {
            // A constraint that is no index (a foreign key, a check) has none.
            if let Some(origin) = origins.remove(name.as_ref().unwrap_or(&sql)) {
                out.push(Index {
                    model: m.name.clone(),
                    table: m.table.clone(),
                    name,
                    sql,
                    origin,
                });
            }
        }
    }
    out
}

/// On Atom: every caller's id with its kind. Each principal model's table
/// references its row, and so do Atom's own tables (credentials, sessions,
/// ...): deleting a row here deletes the caller everywhere.
fn principals_table(schema: &Schema, d: Dialect) -> Table {
    let kinds: Vec<String> = schema
        .principal_kinds()
        .iter()
        .map(|k| text(k.as_str()))
        .collect();
    Table {
        name: "principals".into(),
        columns: vec![
            ("id".into(), id_column(schema, d)),
            (
                "kind".into(),
                format!(
                    "\"kind\" TEXT NOT NULL CHECK (\"kind\" IN ({}))",
                    kinds.join(", ")
                ),
            ),
        ],
        constraints: vec!["UNIQUE (id, \"kind\")".into()],
        indexes: Vec::new(),
    }
}

/// Fields of a model that want one column, which no database takes. SQLite
/// reads no difference between large and small letters, and PostgreSQL only the
/// first [`LONGEST`] bytes.
pub(crate) fn same_columns(schema: &Schema) -> Vec<Diagnostic> {
    let read = |column: &str| cut(&column.to_lowercase(), LONGEST).to_string();
    let mut out = Vec::new();
    for m in schema.models.values().filter(|m| !m.external) {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (column, _) in table(schema, m, Dialect::Postgres).columns {
            *seen.entry(read(&column)).or_default() += 1;
        }
        for (column, _) in seen.into_iter().filter(|(_, n)| *n > 1) {
            let fields: Vec<&Field> = (m.fields.values())
                .filter(|f| read(&f.column) == column)
                .collect();
            let mut names: Vec<String> = fields.iter().map(|f| format!("`{}`", f.name)).collect();
            if names.len() < 2 {
                names.insert(0, format!("the record's own `{column}`"));
            }
            let mut d = Diagnostic::new(
                "P0180",
                format!(
                    "{} in {} both want the column `{column}`",
                    names.join(" and "),
                    m.name
                ),
            )
            .help("rename one of them, or give it a column of its own: @column(\"…\")");
            if let Some(f) = fields.last() {
                d = d.at(format!("{}.{}", m.name, f.name));
            }
            out.push(d);
        }
    }
    out
}

fn table(schema: &Schema, m: &Model, d: Dialect) -> Table {
    build(schema, m, d).0
}

/// What the tables are looked up by. Each is read once, when it is asked for.
pub(crate) struct Lookups<'a> {
    pub schema: &'a Schema,
    d: Dialect,
    of: RefCell<HashMap<String, Vec<String>>>,
}

impl<'a> Lookups<'a> {
    pub fn new(schema: &'a Schema, d: Dialect) -> Self {
        let of = RefCell::default();
        Self { schema, d, of }
    }

    /// Whether an index of `m`'s table starts with these fields, in this
    /// order: declared, or one that Proton makes.
    pub fn led_by(&self, m: &Model, fields: &[&str]) -> bool {
        let columns: Vec<String> = (fields.iter())
            .map(|f| m.fields.get(*f).map_or(ident(f), |f| ident(&f.column)))
            .collect();
        let start = format!(" ({}", columns.join(", "));
        let mut of = self.of.borrow_mut();
        if !of.contains_key(&m.name) {
            of.insert(m.name.clone(), lookups(&table(self.schema, m, self.d)));
        }
        of[&m.name].iter().any(|sql| sql.contains(&start))
    }
}

/// The indexes and keys of a table that find any of its records.
fn lookups(t: &Table) -> Vec<String> {
    let keys = (t.constraints.iter())
        .filter(|c| c.starts_with("UNIQUE") || c.contains(crate::overlap::GIST));
    // One with a condition holds only some of the records, and one of
    // trigrams none by their value. A trigger beside them is no index.
    (t.indexes.iter().map(|(_, sql)| sql).chain(keys))
        .filter(|sql| !sql.starts_with("CREATE TRIGGER"))
        .filter(|sql| !sql.contains(" WHERE ") && !sql.contains(TRIGRAMS))
        .map(|sql| sql.replace(" WITH =", ""))
        .collect()
}

/// A model's table, and why it has each of its indexes, by the index's name
/// or the text of its `UNIQUE` constraint.
fn build(schema: &Schema, m: &Model, d: Dialect) -> (Table, HashMap<String, Origin>) {
    let mut origins = HashMap::new();
    let mut cols: Vec<(String, String)> = vec![("id".into(), id_column(schema, d))];
    let mut cons = Vec::new();
    let atom = schema.runtime == Runtime::Atom;
    // On Atom a caller's id is first registered, with its kind, in Atom's
    // `principals`, which every sign-in table references: deleting it there
    // deletes the caller everywhere.
    if let (true, Some(kind)) = (atom, &m.principal) {
        cols[0].1 = format!("id {} PRIMARY KEY", id_type(schema, d));
        let k = text(kind.as_str());
        cols.push((
            "kind".into(),
            format!("\"kind\" TEXT NOT NULL DEFAULT {k} CHECK (\"kind\" = {k})"),
        ));
        cons.push(
            "FOREIGN KEY (id, \"kind\") REFERENCES \"principals\" (id, \"kind\") ON DELETE CASCADE"
                .into(),
        );
    }
    // Atom's callers, tenants and memberships record when they were made,
    // and a tenant when it last changed.
    if atom && (m.principal.is_some() || m.membership || m.scope == Scope::TenantRoot) {
        cols.push((
            "created_at".into(),
            format!("\"created_at\" {}", atom_now(d)),
        ));
    }
    if atom && m.scope == Scope::TenantRoot {
        let ty = match d {
            Dialect::Postgres => "TIMESTAMPTZ",
            Dialect::Sqlite => "TEXT",
        };
        cols.push(("updated_at".into(), format!("\"updated_at\" {ty}")));
    }
    let tenant_col = match &m.scope {
        Scope::Tenant { field } => Some(m.fields[field].column.clone()),
        _ => None,
    };
    let mut live_unique: Vec<(String, String)> = Vec::new();
    for f in m.fields.values() {
        let null = if f.optional { "" } else { " NOT NULL" };
        let col = ident(&f.column);
        let default = f.default.as_ref().map(|v| match v {
            Lit::Bool(b) => format!(" DEFAULT {}", d.bool_lit(*b)),
            Lit::Int(i) => format!(" DEFAULT {i}"),
            Lit::Str(s) => format!(" DEFAULT {}", text(s)),
        });
        // A stamped time defaults to now, so rows not written through a
        // plan (seeds, fixtures) have one too.
        let default = match (f.stamp, d) {
            (Some(Stamp::Created | Stamp::Updated), Dialect::Postgres) => {
                " DEFAULT extract(epoch FROM now())::bigint".into()
            }
            (Some(Stamp::Created | Stamp::Updated), Dialect::Sqlite) => {
                " DEFAULT (unixepoch())".into()
            }
            _ => default.unwrap_or_default(),
        };
        let name = f.column.clone();
        match &f.ty {
            FieldType::Scalar { scalar } => {
                let ty = match (scalar, d) {
                    (Scalar::Text, _) => "TEXT",
                    (Scalar::Bool, Dialect::Sqlite) => "INTEGER",
                    (Scalar::Bool, Dialect::Postgres) => "BOOLEAN",
                    (Scalar::Uuid, Dialect::Postgres) => "UUID",
                    (Scalar::Uuid, Dialect::Sqlite) => match schema.runtime {
                        Runtime::Proton => "TEXT",
                        Runtime::Atom => "BLOB",
                    },
                    (Scalar::Json, Dialect::Postgres) => "JSONB",
                    (Scalar::Json, Dialect::Sqlite) => "TEXT",
                    _ => d.int(),
                };
                let mut c = format!("{col} {ty}{null}{default}");
                if let Some((lo, hi)) = f.length {
                    c.push_str(&format!(" CHECK (length({col}) BETWEEN {lo} AND {hi})"));
                }
                // SQLite has no regular expressions of its own: a CHECK
                // there would need the runtime's function, and the file no
                // other tool could write. Atom's own patterns are written
                // without one; an app's is checked by the write plan (see
                // `write::refuse_unmatched`).
                for (p, has) in [(&f.pattern, true), (&f.reject, false)] {
                    let Some(p) = p else { continue };
                    let cond = match d {
                        Dialect::Postgres => Some(format!("{col} ~ {}", text(p))),
                        Dialect::Sqlite => portable(p, &col),
                    };
                    if let Some(cond) = cond {
                        let cond = if has { cond } else { format!("NOT ({cond})") };
                        c.push_str(&format!(" CHECK ({cond})"));
                    }
                }
                cols.push((name, c));
            }
            FieldType::Enum { values, .. } => {
                let vals: Vec<String> = values.iter().map(|v| text(v)).collect();
                cols.push((
                    name,
                    format!(
                        "{col} TEXT{null}{default} CHECK ({col} IN ({}))",
                        vals.join(", ")
                    ),
                ));
            }
            FieldType::Ref { target } => {
                cols.push((name, format!("{col} {}{null}", id_type(schema, d))));
                let tm = &schema.models[target];
                // On Atom a tenant takes what it holds with it when it is
                // purged; a custom role always takes its bundle and grants;
                // a join row goes with either of the records it joins.
                let cascade = if (atom && tm.scope == Scope::TenantRoot)
                    || target == crate::schema::GRANT_ROLE
                    || m.join
                    || f.cascade
                {
                    " ON DELETE CASCADE"
                } else {
                    ""
                };
                match (&tenant_col, schema.tied_by_key(m, f)) {
                    (Some(tc), Some(theirs)) => cons.push(format!(
                        "FOREIGN KEY ({}, {col}) REFERENCES {} ({}, id){cascade}",
                        ident(tc),
                        ident(&tm.table),
                        ident(&tm.fields[theirs].column)
                    )),
                    _ => cons.push(format!(
                        "FOREIGN KEY ({col}) REFERENCES {} (id){cascade}",
                        ident(&tm.table)
                    )),
                }
            }
            FieldType::PrincipalRef => {
                let k = kind_column(&f.column);
                let kc = ident(&k);
                cols.push((
                    k,
                    format!(
                        "{kc} TEXT{null} CHECK ({kc} IN ({}))",
                        schema
                            .principal_kinds()
                            .iter()
                            .map(|k| text(k.as_str()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
                cols.push((name, format!("{col} {}{null}", id_type(schema, d))));
                // On Atom a caller is registered, so the reference is real.
                if atom {
                    cons.push(format!(
                        "FOREIGN KEY ({col}, {kc}) REFERENCES \"principals\" (id, \"kind\") ON DELETE CASCADE"
                    ));
                }
            }
            FieldType::Roles => cols.push((
                name,
                match (atom, d) {
                    // Only the tenant's roles: a misspelt role would grant
                    // nothing, silently. (SQLite has no check for it: its
                    // CHECK takes no subquery over the JSON.)
                    (true, Dialect::Postgres) => format!(
                        "{col} TEXT[] NOT NULL DEFAULT '{{}}' CHECK ({col} <@ ARRAY[{}]::text[])",
                        schema
                            .roles
                            .iter()
                            .map(|r| format!("'{}'", r.replace('\'', "''")))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    (true, Dialect::Sqlite) => {
                        format!("{col} TEXT NOT NULL DEFAULT '[]' CHECK (json_valid({col}))")
                    }
                    (false, _) => format!("{col} TEXT NOT NULL DEFAULT '[]'"),
                },
            )),
            FieldType::Many { .. } => {}
        }
        if f.unique {
            let origin = Origin::Unique(vec![f.name.clone()]);
            match (&m.soft_delete, &tenant_col) {
                // Unique among the live rows only: a deleted row frees the
                // value. A row with no tenant counts in a scope of its own.
                (Some(deleted), tc) => {
                    let scope = match tc {
                        Some(tc)
                            if tc != &f.column
                                && m.fields.values().any(|x| &x.column == tc && x.optional) =>
                        {
                            format!(", COALESCE({}, {})", ident(tc), no_tenant(d))
                        }
                        Some(tc) if tc != &f.column => format!(", {}", ident(tc)),
                        _ => String::new(),
                    };
                    let name = format!("{}_{}_live", m.table, f.column);
                    origins.insert(name.clone(), origin);
                    live_unique.push((
                        name.clone(),
                        format!(
                            // The value leads, so a lookup by it alone seeks.
                            "CREATE UNIQUE INDEX {} ON {} ({col}{scope}) WHERE {} IS NULL;",
                            ident(&name),
                            ident(&m.table),
                            ident(deleted)
                        ),
                    ));
                }
                (_, tc) => {
                    cons.push(match tc.as_ref().filter(|tc| *tc != &f.column) {
                        Some(tc) => format!("UNIQUE ({}, {col})", ident(tc)),
                        None => format!("UNIQUE ({col})"),
                    });
                    origins.insert(cons[cons.len() - 1].clone(), origin);
                }
            }
        }
    }
    if let Some(tc) = &tenant_col {
        cons.push(format!("UNIQUE ({}, id)", ident(tc)));
        origins.insert(
            cons[cons.len() - 1].clone(),
            Origin::Automatic("lists the records of a tenant, and keeps references within it"),
        );
    }
    if let (true, Some(c), None) = (atom, &m.soft_delete, m.deleted()) {
        let ty = match d {
            Dialect::Postgres => "TIMESTAMPTZ",
            Dialect::Sqlite => "TEXT",
        };
        cols.push((c.clone(), format!("{} {ty}", ident(c))));
    }
    let mut indexes: Vec<(String, String)> = Vec::new();
    for ix in &m.indexes {
        let cols: Vec<&str> = ix
            .iter()
            .filter_map(|c| m.fields.get(c))
            .map(|f| f.column.as_str())
            .collect();
        let name = index_name(&m.table, &cols);
        // The same index declared twice is one index.
        if indexes.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let list: Vec<String> = cols.iter().map(|c| ident(c)).collect();
        let sql = format!(
            "CREATE INDEX {} ON {} ({});",
            ident(&name),
            ident(&m.table),
            list.join(", ")
        );
        origins.insert(name.clone(), Origin::Declared(ix.clone()));
        indexes.push((name, sql));
    }
    indexes.extend(live_unique);
    // `@unique("note, name")`: within the tenant, as a unique field is, and
    // among the live records only.
    for set in &m.uniques {
        let mut cols: Vec<String> = set
            .iter()
            .filter_map(|c| m.fields.get(c))
            .map(|f| ident(&f.column))
            .collect();
        let name = short(format!("{}_{}_unique", m.table, set.join("_")));
        origins.insert(name.clone(), Origin::Unique(set.clone()));
        if let Some(tc) = tenant_col.as_ref().filter(|tc| !cols.contains(&ident(tc))) {
            let optional = m.fields.values().any(|x| &x.column == tc && x.optional);
            cols.push(match optional {
                true => format!("COALESCE({}, {})", ident(tc), no_tenant(d)),
                false => ident(tc),
            });
        }
        let live = m
            .soft_delete
            .as_ref()
            .map_or(String::new(), |c| format!(" WHERE {} IS NULL", ident(c)));
        indexes.push((
            name.clone(),
            format!(
                "CREATE UNIQUE INDEX {} ON {} ({}){live};",
                ident(&name),
                ident(&m.table),
                cols.join(", ")
            ),
        ));
    }
    let beside = crate::overlap::beside(m, tenant_col.as_deref(), d);
    if let Some((ix, _)) = beside.first() {
        let what = "finds the records at the same time";
        origins.insert(ix.clone(), Origin::Automatic(what));
    }
    indexes.extend(beside);
    // What finding records by their parents or the owners of a set member
    // needs, unless a declared index already leads with it. Those of a tenant
    // are found by its key with the id, above.
    let leads = |col: &str, ixs: &[(String, String)]| {
        // `ON table (col`: the first column, not one inside an expression.
        let lead = format!(" ({}", ident(col));
        ixs.iter().any(|(_, sql)| sql.contains(&lead))
    };
    let mut auto: Vec<(String, Vec<String>, &str)> = m
        .parents
        .iter()
        .filter(|f| matches!(m.fields[*f].ty, FieldType::Ref { .. }))
        .map(|f| {
            (
                format!("{}_{}_parent", m.table, m.fields[f].column),
                vec![m.fields[f].column.clone()],
                "finds the records of a parent",
            )
        })
        .collect();
    // A reference another model's `@reverse` names: a list filter or a
    // search looks the records up by it.
    for r in schema.models.values().flat_map(|o| o.reverses.values()) {
        if r.target == m.name {
            if let Some(f) = m.fields.get(&r.field) {
                auto.push((
                    format!("{}_{}_reverse", m.table, f.column),
                    vec![f.column.clone()],
                    "finds the records a @reverse names",
                ));
            }
        }
    }
    // A reference that goes with what it references: deleting that finds
    // these records by it.
    for f in m.fields.values().filter(|f| f.cascade) {
        auto.push((
            format!("{}_{}_cascade", m.table, f.column),
            vec![f.column.clone()],
            "finds what a deletion takes with it",
        ));
    }
    if m.join {
        // The member: the join's last reference (the tenant and the owner
        // come first).
        if let Some(f) = m.fields.values().last() {
            auto.push((
                format!("{}_{}_owners", m.table, f.column),
                vec![f.column.clone()],
                "finds the lists a member is in",
            ));
        }
    }
    for (name, cols, what) in auto {
        if !leads(&cols[0], &indexes) {
            origins.insert(name.clone(), Origin::Automatic(what));
            let list = cols
                .iter()
                .map(|c| if c == "id" { c.clone() } else { ident(c) })
                .collect::<Vec<_>>()
                .join(", ");
            indexes.push((
                name.clone(),
                format!(
                    "CREATE INDEX {} ON {} ({list});",
                    ident(&name),
                    ident(&m.table)
                ),
            ));
        }
    }
    // Text to search, found by any part of a word.
    if d == Dialect::Postgres {
        // Its own, and what another model's `@search("tags.name")` reaches.
        let afar = schema.searched_from_afar();
        let reached = |f: &Field| {
            afar.iter()
                .any(|(n, g)| n.name == m.name && g.name == f.name)
        };
        for f in m
            .fields
            .values()
            .filter(|f| f.search.is_some() || reached(f))
        {
            let name = short(format!("{}_{}_search", m.table, f.column));
            origins.insert(name.clone(), Origin::Search(f.name.clone()));
            let only = searched_while(m, f, "").map_or(String::new(), |w| format!(" WHERE {w}"));
            let sql = format!(
                "CREATE INDEX {} ON {} USING gin ({} {TRIGRAMS}){only};",
                ident(&name),
                ident(&m.table),
                ident(&f.column)
            );
            indexes.push((name, sql));
        }
    }
    // A grant gives one template or one role, to one caller or one group,
    // once: giving it again renews it.
    if m.name == crate::schema::GRANT {
        let name = format!("{}_once", m.table);
        let what = "gives a holder the same grant once";
        origins.insert(name.clone(), Origin::Automatic(what));
        let nulls = match d {
            Dialect::Postgres => " NULLS NOT DISTINCT",
            Dialect::Sqlite => "",
        };
        indexes.push((
            name.clone(),
            format!(
                "CREATE UNIQUE INDEX {} ON {} ({}){nulls};",
                ident(&name),
                ident(&m.table),
                grant_identity(m, d)
            ),
        ));
        cons.push(r#"CHECK (("grant" IS NULL) <> ("role_id" IS NULL))"#.into());
        if m.fields.contains_key("group_type") {
            cons.push(r#"CHECK (("principal_id" IS NULL) <> ("group_id" IS NULL))"#.into());
            cons.push(r#"CHECK (("group_type" IS NULL) = ("group_id" IS NULL))"#.into());
        }
    }
    cons.extend(crate::row_check::constraint(m));
    if d == Dialect::Postgres {
        cons.extend(crate::overlap::constraint(m, tenant_col.as_deref()));
    }
    let table = Table {
        name: m.table.clone(),
        columns: cols,
        constraints: cons,
        indexes,
    };
    (table, origins)
}

/// What tells one grant from another: its tenant, record, template or
/// role, and who holds it, as its unique index and an upsert's conflict
/// target name them. Two grants without a template (or a group) are alike:
/// PostgreSQL's index says so (`NULLS NOT DISTINCT`), SQLite's compares ''
/// for NULL, which no id or name is.
pub fn grant_identity(m: &Model, d: Dialect) -> String {
    let mut columns = vec![
        ("tenant_id", false),
        ("resource_type", false),
        ("resource_id", false),
        ("grant", true),
        ("role_id", true),
        ("principal_kind", true),
        ("principal_id", true),
    ];
    if m.fields.contains_key("group_type") {
        columns.extend([("group_type", true), ("group_id", true)]);
    }
    columns
        .iter()
        .map(|(c, null)| match (d, null) {
            (Dialect::Sqlite, true) => format!("coalesce({}, '')", ident(c)),
            _ => ident(c),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The operators a search index is built with, which PostgreSQL has in an
/// extension of its own. Named with its schema, so that a sandbox in another
/// one finds it.
pub(crate) const TRIGRAMS: &str = "public.gin_trgm_ops";
pub(crate) const TRIGRAMS_EXTENSION: &str =
    "CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;";

/// The condition under which a search looks through `f`, its columns after
/// `row` (`t.`): its index holds the same rows.
pub(crate) fn searched_while(m: &Model, f: &Field, row: &str) -> Option<String> {
    let unless = f.search.as_ref()?.unless.as_ref()?;
    let column = &m.fields.get(unless)?.column;
    Some(format!("{row}{} IS NOT TRUE", ident(column)))
}

/// The name of a declared index: its table and columns, so it stays the same
/// wherever it stands among the others. PostgreSQL cuts a name at 63 bytes,
/// which could make two alike: a longer one ends in a checksum instead.
fn index_name(table: &str, cols: &[&str]) -> String {
    short(format!("{table}_{}_ix", cols.join("_")))
}

/// The most bytes of a name that PostgreSQL reads.
const LONGEST: usize = 63;

/// The start of `name` in at most `most` bytes, as PostgreSQL cuts a longer one.
fn cut(name: &str, most: usize) -> &str {
    let mut end = most.min(name.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

pub(crate) fn short(name: String) -> String {
    if name.len() <= LONGEST {
        return name;
    }
    let sum = crate::migrate::checksum(&name);
    format!("{}_{sum}", cut(&name, LONGEST - sum.len() - 1))
}

/// The tenant of a row that has none, so such rows share a scope in a unique
/// index instead of each being distinct.
fn no_tenant(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => "'00000000-0000-0000-0000-000000000000'::uuid",
        Dialect::Sqlite => "x'00000000000000000000000000000000'",
    }
}

/// A row filter for `target` on `model`, over the table aliased `t`.
/// With `roles`, `has_role` is folded; without, it reads `:role_<name>`.
pub fn filter(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
) -> String {
    filter_on(schema, model, target, roles, d, "t")
}

/// A record's tenant column `col` against the request's: the same tenant, or,
/// where a record may be outside any tenant, none on either side.
fn tenant_match(schema: &Schema, m: &crate::schema::Model, col: &str) -> String {
    match schema.may_be_outside(m) {
        true => format!("({col} = :tenant OR (:tenant IS NULL AND {col} IS NULL))"),
        false => format!("{col} = :tenant"),
    }
}

/// [`filter`] over the table aliased `alias`.
/// The tenant guard (and soft delete) of `model` over `alias`, alone.
pub fn guard_on(schema: &Schema, model: &str, alias: &str) -> String {
    let m = &schema.models[model];
    let mut parts = Vec::new();
    if let Some(c) = &m.soft_delete {
        parts.push(format!("{alias}.{} IS NULL", ident(c)));
    }
    match &m.scope {
        Scope::Global => {}
        Scope::TenantRoot => parts.push(format!("{alias}.id = :tenant")),
        Scope::Tenant { field } => parts.push(tenant_match(
            schema,
            m,
            &format!("{alias}.{}", ident(&m.fields[field].column)),
        )),
    }
    if parts.is_empty() {
        return "1 = 1".into();
    }
    parts.join(" AND ")
}

/// One predicate of `model`'s rules over `alias`, with roles folded in.
pub fn pred_on(
    schema: &Schema,
    model: &str,
    p: &Pred,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
) -> String {
    let m = &schema.models[model];
    let p = match roles {
        Some(rs) => crate::policy::fold(p, rs),
        None => p.clone(),
    };
    match p {
        Pred::True => "1 = 1".into(),
        Pred::False => "1 = 0".into(),
        p => Lower::new(schema, roles, d).pred(&p, m, alias),
    }
}

pub(crate) struct RowFilter {
    pub sql: String,
    pub reads_grants: bool,
}

pub fn filter_on(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
) -> String {
    row_filter(schema, model, target, roles, d, alias, false).sql
}

/// [`filter_on`]; `every` where it is checked on every record of the tenant
/// (see [`Lower::every`]).
pub(crate) fn row_filter(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
    every: bool,
) -> RowFilter {
    let mut l = Lower::new(schema, roles, d);
    l.every = every;
    RowFilter {
        sql: l.row(&schema.models[model], target, alias),
        reads_grants: l.reads_grants,
    }
}

/// The condition for `target` on a record of `model`, aliased `t`, as
/// [`filter`] writes it but for its grant lookups: the `n`th is the parameter
/// `:granted_n`, and stands for the templates returned at `n`. For who checks
/// the SQL against the rule. `None` for a field without a rule of its own, read
/// where the record is.
pub fn filter_apart(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: &BTreeSet<String>,
    d: Dialect,
) -> Option<(String, Vec<Vec<String>>)> {
    let mut l = Lower::new(schema, Some(roles), d);
    l.apart = Some(Vec::new());
    let m = &schema.models[model];
    let sql = match target {
        Target::Field(f, crate::policy::FieldAction::Read) => l.field(m, f, "t")?,
        _ => l.row(m, target, "t"),
    };
    Some((sql, l.apart.unwrap_or_default()))
}

/// The field's own read rule over `alias` (the record rule is not
/// included), or none when the field has no rule of its own.
pub fn field_guard(
    schema: &Schema,
    model: &str,
    field: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
) -> Option<String> {
    Lower::new(schema, roles, d).field(&schema.models[model], field, alias)
}

/// Where the records a read rule lets through can be found without reading
/// every record of the request (see [`read_paths`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct ReadPaths {
    /// Conditions on the request alone (no record column): where one holds,
    /// the rule may let any record of the tenant through.
    pub whole: Vec<String>,
    /// `SELECT`s of record ids that, together, hold every record the rule
    /// lets through when no `whole` condition holds. They may hold more: the
    /// rule is checked again on what they find.
    pub sources: Vec<String>,
}

/// [`ReadPaths`] for `model`'s read rule over alias `t`, with `roles` folded.
/// None when a part of the rule has no such way to its records, or when there
/// is nothing to gain: the rule lets every record through, or none.
pub(crate) fn read_paths(
    schema: &Schema,
    model: &str,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
) -> Option<ReadPaths> {
    let m = &schema.models[model];
    let rule = m.access.action(Action::Read)?;
    let allow = match roles {
        Some(rs) => crate::policy::fold(rule.allow.as_ref()?, rs),
        None => rule.allow.clone()?,
    };
    if matches!(allow, Pred::True | Pred::False) {
        return None;
    }
    let mut l = Lower::new(schema, roles, d);
    // Each source is a term of one compound `SELECT`, which SQLite caps at
    // 500: past a budget, the rule's records are read in order instead.
    l.paths(&allow, m).filter(|p| p.sources.len() <= SOURCES)
}

/// The column that holds the caller in every record of `m` the read rule lets
/// through, with `roles` folded: `owner`, where only owners read.
pub(crate) fn held_in(m: &Model, roles: Option<&BTreeSet<String>>) -> Option<String> {
    let allow = m.access.action(Action::Read)?.allow.as_ref()?;
    let allow = match roles {
        Some(rs) => crate::policy::fold(allow, rs),
        None => allow.clone(),
    };
    let all = match &allow {
        Pred::And { args } => args.as_slice(),
        one => std::slice::from_ref(one),
    };
    all.iter().find_map(|p| match p {
        Pred::Cmp {
            lhs,
            cmp: crate::policy::Op::Eq,
            rhs,
        } => match (lhs, rhs) {
            (Term::Field { path }, Term::Caller) | (Term::Caller, Term::Field { path }) => {
                let own = own_column(m, &Term::Field { path: path.clone() });
                own.then(|| path.0[0].clone())
            }
            _ => None,
        },
        _ => None,
    })
}

/// The most sources a rule's records are gathered from.
const SOURCES: usize = 200;

/// A term that does not depend on the record.
fn row_free_term(t: &Term) -> bool {
    match t {
        Term::Field { .. } | Term::Record => false,
        Term::Caller | Term::CallerKind | Term::Lit { .. } | Term::Now | Term::Clock { .. } => true,
        Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => row_free_term(lhs) && row_free_term(rhs),
    }
}

/// A term naming the caller: what makes a path start from what the caller
/// holds. A path whose value is a constant (`listed == true`) holds for many
/// records whoever asks; gathering them costs more than reading in order.
pub(crate) fn callers(t: &Term) -> bool {
    match t {
        Term::Caller => true,
        Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
            (callers(lhs) || callers(rhs)) && row_free_term(lhs) && row_free_term(rhs)
        }
        _ => false,
    }
}

/// A predicate that does not depend on the record: the same for every row.
fn row_free(p: &Pred) -> bool {
    match p {
        Pred::True
        | Pred::False
        | Pred::HasRole { .. }
        | Pred::PlatformRole { .. }
        | Pred::Context { .. } => true,
        Pred::Cmp { lhs, rhs, .. } => row_free_term(lhs) && row_free_term(rhs),
        Pred::InList { term, .. } => row_free_term(term),
        Pred::And { args } | Pred::Or { args } => args.iter().all(row_free),
        Pred::Not { arg } => row_free(arg),
        Pred::IsSet { .. } | Pred::In { .. } | Pred::Granted { .. } | Pred::Fits { .. } => false,
    }
}

/// The field `name` of the record, as a term.
fn field_term(name: &str) -> Term {
    Term::Field {
        path: crate::policy::Path(vec![name.to_string()]),
    }
}

/// The record itself, or a column of its own (not a set, not a parent's).
fn own_column(m: &Model, t: &Term) -> bool {
    match t {
        Term::Record => true,
        Term::Field { path } => {
            path.0.len() == 1
                && m.fields
                    .get(&path.0[0])
                    .is_some_and(|f| !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles))
        }
        _ => false,
    }
}

/// `SELECT` of the ids a caller may act on.
pub fn select(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
) -> String {
    let m = &schema.models[model];
    format!(
        "SELECT t.id FROM {} t\nWHERE {}",
        ident(&m.table),
        filter(schema, model, target, roles, d)
    )
}

/// One field by which records are in others: see [`Lower::edges`].
struct Edge {
    target: String,
    table: String,
    child: String,
    parent: String,
}

/// What a grant may point at: the record (an empty path), a parent held by
/// a reference (an id), or a parent held by a set (a join table).
enum Way {
    Id {
        /// The record's id, or the parent's id at the end of `path`.
        expr: String,
        path: Vec<String>,
    },
    Set {
        join: String,
        own: String,
        other: String,
        /// The id of the record holding the set (at the end of `path`).
        owner: String,
        path: Vec<String>,
    },
}

/// One way a grant reaches the record.
struct GrantWay {
    way: Way,
    /// What a parent's id is tested with: `= ANY(ARRAY(...))` or `IN (...)`.
    test: String,
    /// Granted IDs, or the IDs holding a granted set member.
    ids: String,
    /// The condition on the record, as [`Lower::granted`] has it.
    sql: String,
}

struct Lower<'a> {
    reads_grants: bool,
    /// Whether the filter is checked on every record of the tenant, one after
    /// another. Then Postgres is given the granted ids as `IN (...)`, which it
    /// hashes: `= ANY(ARRAY(...))` lets an index find the records, but goes
    /// through all the ids for each record that is read without one.
    every: bool,
    /// The templates of each grant lookup, when a parameter stands for it
    /// (see [`filter_apart`]).
    apart: Option<Vec<Vec<String>>>,
    schema: &'a Schema,
    roles: Option<&'a BTreeSet<String>>,
    d: Dialect,
    n: usize,
}

/// A lowered term: SQL value, SQL kind (for principals), nullable.
struct Sv {
    v: String,
    kind: Option<String>,
    nullable: bool,
}

impl<'s> Lower<'s> {
    fn new(schema: &'s Schema, roles: Option<&'s BTreeSet<String>>, d: Dialect) -> Self {
        Lower {
            schema,
            roles,
            d,
            n: 0,
            reads_grants: false,
            every: false,
            apart: None,
        }
    }

    /// The whole condition for `target` on a record of `m`.
    fn row(&mut self, m: &Model, target: &Target, t: &str) -> String {
        let (schema, roles) = (self.schema, self.roles);
        let mut parts = Vec::new();
        if let Some(c) = &m.soft_delete {
            parts.push(format!("{t}.{} IS NULL", ident(c)));
        }
        match &m.scope {
            Scope::Global => {}
            Scope::TenantRoot => parts.push(format!("{t}.id = :tenant")),
            Scope::Tenant { field } => parts.push(tenant_match(
                schema,
                m,
                &format!("{t}.{}", ident(&m.fields[field].column)),
            )),
        }
        let rules = match target {
            Target::Action(a) => vec![m.access.action(*a)],
            Target::Custom(n) => vec![m.access.custom(n)],
            Target::Field(f, fa) => vec![m.access.action(fa.as_action()), m.access.field(f, *fa)],
        };
        for (i, r) in rules.into_iter().enumerate() {
            match r {
                None if i == 0 => parts.push("1 = 0".into()),
                None => {}
                Some(r) => {
                    let folded = |p: &Pred| match roles {
                        Some(rs) => crate::policy::fold(p, rs),
                        None => p.clone(),
                    };
                    match r.allow.as_ref().map(folded) {
                        Some(Pred::True) => {}
                        Some(p) => parts.push(self.pred(&p, m, t)),
                        None => parts.push("1 = 0".into()),
                    }
                    match r.deny.as_ref().map(folded) {
                        None | Some(Pred::False) => {}
                        Some(p) => parts.push(format!("NOT ({})", self.pred(&p, m, t))),
                    }
                }
            }
        }
        if parts.is_empty() {
            return "1 = 1".into();
        }
        let parts: Vec<String> = parts.into_iter().map(|p| format!("({p})")).collect();
        parts.join("\n  AND ")
    }

    /// Field `field`'s own read rule, where it has one.
    fn field(&mut self, m: &Model, field: &str, alias: &str) -> Option<String> {
        let roles = self.roles;
        let r = m.access.field(field, crate::policy::FieldAction::Read)?;
        let folded = |p: &Pred| match roles {
            Some(rs) => crate::policy::fold(p, rs),
            None => p.clone(),
        };
        let mut parts = Vec::new();
        match r.allow.as_ref().map(folded) {
            Some(Pred::True) => {}
            Some(p) => parts.push(self.pred(&p, m, alias)),
            None => parts.push("1 = 0".into()),
        }
        match r.deny.as_ref().map(folded) {
            None | Some(Pred::False) => {}
            Some(p) => parts.push(format!("NOT ({})", self.pred(&p, m, alias))),
        }
        Some(if parts.is_empty() {
            "1 = 1".into()
        } else {
            parts
                .iter()
                .map(|p| format!("({p})"))
                .collect::<Vec<_>>()
                .join(" AND ")
        })
    }

    fn alias(&mut self) -> String {
        self.n += 1;
        format!("a{}", self.n)
    }

    fn pred(&mut self, p: &Pred, m: &Model, t: &str) -> String {
        match p {
            Pred::True => "1 = 1".into(),
            Pred::False => "1 = 0".into(),
            Pred::And { args } => {
                let parts: Vec<String> = args
                    .iter()
                    .map(|a| format!("({})", self.pred(a, m, t)))
                    .collect();
                parts.join(" AND ")
            }
            Pred::Or { args } => {
                let mut grants: Vec<&str> = Vec::new();
                let mut parts: Vec<String> = Vec::new();
                for a in args {
                    match a {
                        Pred::Granted { grant } => grants.push(grant),
                        a => parts.push(format!("({})", self.pred(a, m, t))),
                    }
                }
                // Templates that allow the same thing share one grant lookup.
                // It comes last: a record that another part lets through is
                // not looked for among all that the caller was granted.
                if !grants.is_empty() {
                    parts.push(format!("({})", self.granted(&grants, m, t)));
                }
                parts.join(" OR ")
            }
            Pred::Not { arg } => format!("NOT ({})", self.pred(arg, m, t)),
            Pred::Granted { grant } => self.granted(&[grant.as_str()], m, t),
            Pred::HasRole { role } => match self.roles {
                Some(rs) if rs.contains(role) => "1 = 1".into(),
                Some(_) => "1 = 0".into(),
                None => format!(":role_{role} = {}", self.d.bool_lit(true)),
            },
            // A caller's platform roles are folded in with its tenant roles,
            // as `platform:<role>`; unfolded, a parameter per role.
            Pred::PlatformRole { role } => match self.roles {
                Some(rs) if rs.contains(&crate::policy::platform_key(role)) => "1 = 1".into(),
                Some(_) => "1 = 0".into(),
                None => {
                    format!(":platform_{} = {}", param_name(role), self.d.bool_lit(true))
                }
            },
            // Request attributes are folded in with the roles too, as
            // `context:<name>=<value>`; unfolded, a parameter per attribute.
            Pred::Context { name, like, value } => match self.roles {
                Some(rs) => match crate::policy::fold(p, rs) {
                    Pred::True => "1 = 1".into(),
                    _ => "1 = 0".into(),
                },
                None => {
                    let param = param_name(name);
                    match like {
                        false => format!(":context_{param} = '{}'", value.replace('\'', "''")),
                        true => format!(
                            ":context_{param} LIKE '{}' ESCAPE '\\'",
                            like_pattern(value).replace('\'', "''")
                        ),
                    }
                }
            },
            Pred::IsSet { path } => {
                let s = self.path(m, t, &path.0);
                format!("{} IS NOT NULL", s.v)
            }
            // Without a value nothing is added up, so nothing is too large.
            Pred::Fits { sums } => sums
                .iter()
                .map(|s| {
                    let v = self.term(s, m, t).v;
                    match self.d {
                        Dialect::Postgres => {
                            format!("COALESCE({v} BETWEEN {} AND {}, TRUE)", i64::MIN, i64::MAX)
                        }
                        Dialect::Sqlite => format!("typeof({v}) <> 'real'"),
                    }
                })
                .collect::<Vec<_>>()
                .join(" AND "),
            Pred::Cmp { lhs, cmp, rhs } => {
                let a = self.term(lhs, m, t);
                let b = self.term(rhs, m, t);
                let mut guards: Vec<String> = [&a, &b]
                    .iter()
                    .filter(|s| s.nullable)
                    .map(|s| format!("{} IS NOT NULL", s.v))
                    .collect();
                let body = match cmp {
                    Op::Eq => self.eq(&a, &b),
                    Op::Ne => format!("NOT ({})", self.eq(&a, &b)),
                    op => format!("{} {} {}", a.v, op.symbol(), b.v),
                };
                guards.push(body);
                guards.join(" AND ")
            }
            Pred::InList { term, values } => {
                let a = self.term(term, m, t);
                let vals: Vec<String> = values.iter().map(|v| self.lit(v)).collect();
                let body = format!("{} IN ({})", a.v, vals.join(", "));
                if a.nullable {
                    format!("{} IS NOT NULL AND {body}", a.v)
                } else {
                    body
                }
            }
            Pred::In { elem, coll } => {
                let e = self.term(elem, m, t);
                let (last, prefix) = coll.0.split_last().expect("non-empty path");
                let (owner_v, owner_model) = if prefix.is_empty() {
                    (format!("{t}.id"), m.name.clone())
                } else {
                    let s = self.path(m, t, prefix);
                    let om = self.model_at(m, prefix);
                    (s.v, om)
                };
                let FieldType::Many {
                    target,
                    through,
                    self_column,
                    target_column,
                } = &self.schema.models[&owner_model].fields[last].ty
                else {
                    return "1 = 0".into();
                };
                let j = self.alias();
                let jt = &self.schema.models[through].table;
                let mut s = format!(
                    "EXISTS (SELECT 1 FROM {} {j} WHERE {j}.{} = {owner_v} AND {j}.{} = {})",
                    ident(jt),
                    ident(self_column),
                    ident(target_column),
                    e.v
                );
                if let (Some(k), Some(ek)) = (&self.schema.models[target].principal, &e.kind) {
                    s = format!("{ek} = '{}' AND {s}", k.as_str());
                }
                s
            }
        }
    }

    /// [`read_paths`] of an allow predicate (roles folded) over `m`.
    fn paths(&mut self, p: &Pred, m: &Model) -> Option<ReadPaths> {
        let t = "t";
        if row_free(p) {
            return Some(ReadPaths {
                whole: vec![self.pred(p, m, t)],
                sources: Vec::new(),
            });
        }
        let table = ident(&m.table);
        match p {
            Pred::Or { args } => {
                let mut out = ReadPaths::default();
                // Templates that allow the same thing share one grant lookup,
                // as in the rule itself.
                let grants: Vec<&str> = args
                    .iter()
                    .filter_map(|a| match a {
                        Pred::Granted { grant } => Some(grant.as_str()),
                        _ => None,
                    })
                    .collect();
                if !grants.is_empty() {
                    let g = self.grant_paths(&grants, m)?;
                    out.whole.extend(g.whole);
                    out.sources.extend(g.sources);
                }
                for a in args.iter().filter(|a| !matches!(a, Pred::Granted { .. })) {
                    let one = self.paths(a, m)?;
                    out.whole.extend(one.whole);
                    out.sources.extend(one.sources);
                }
                Some(out)
            }
            Pred::Granted { grant } => self.grant_paths(&[grant.as_str()], m),
            // Every record of a conjunction passes each part: the paths of
            // any one part hold them all. Sources alone are best.
            Pred::And { args } => {
                let found: Vec<ReadPaths> = args.iter().filter_map(|a| self.paths(a, m)).collect();
                let best = found.iter().position(|f| f.whole.is_empty()).unwrap_or(0);
                found.into_iter().nth(best)
            }
            // The record is the caller, or a column of its own holds a value
            // of the request: an indexed lookup.
            Pred::Cmp {
                lhs,
                cmp: Op::Eq,
                rhs,
            } if (own_column(m, lhs) && callers(rhs)) || (own_column(m, rhs) && callers(lhs)) => {
                let cond = self.pred(p, m, t);
                Some(ReadPaths {
                    whole: Vec::new(),
                    sources: vec![self.scoped(m, &format!("{table} {t}"), &cond)],
                })
            }
            // A parent's column holds a value of the request: the same test
            // on the parent, joined back to the record.
            Pred::Cmp {
                lhs,
                cmp: Op::Eq,
                rhs,
            } => {
                let (path, other, flip) = match (lhs, rhs) {
                    (Term::Field { path }, o) if callers(o) => (path, o, false),
                    (o, Term::Field { path }) if callers(o) => (path, o, true),
                    _ => return None,
                };
                let (last, refs) = path.0.split_last()?;
                let (from, at, parent) = self.along(m, refs)?;
                if !own_column(parent, &field_term(last)) {
                    return None;
                }
                let (l, r) = (field_term(last), other.clone());
                let (lhs, rhs) = if flip { (r, l) } else { (l, r) };
                let test = self.pred(
                    &Pred::Cmp {
                        lhs,
                        cmp: Op::Eq,
                        rhs,
                    },
                    parent,
                    &at,
                );
                Some(ReadPaths {
                    whole: Vec::new(),
                    sources: vec![self.scoped(m, &from, &test)],
                })
            }
            // The request's value is in a set the record holds: its join
            // table, from the member's side.
            Pred::In { elem, coll } if callers(elem) => {
                let (last, refs) = coll.0.split_last()?;
                let (from, at, owner) = self.along(m, refs)?;
                let FieldType::Many {
                    target,
                    through,
                    self_column,
                    target_column,
                } = &owner.fields.get(last)?.ty
                else {
                    return None;
                };
                let e = self.term(elem, m, t);
                let j = self.alias();
                let mut cond = format!("{j}.{} = {}", ident(target_column), e.v);
                if let (Some(k), Some(ek)) = (&self.schema.models[target].principal, &e.kind) {
                    cond = format!("{ek} = '{}' AND {cond}", k.as_str());
                }
                let holders = format!(
                    "SELECT {j}.{} FROM {} {j} WHERE {cond}",
                    ident(self_column),
                    ident(&self.schema.models[through].table)
                );
                let cond = format!("{at}.id {}", self.any(&holders));
                Some(ReadPaths {
                    whole: Vec::new(),
                    sources: vec![self.scoped(m, &from, &cond)],
                })
            }
            _ => None,
        }
    }

    /// [`read_paths`] of a grant of `grants`: each way to the record from the
    /// grants' side. A grant on the record's tenant holds for the whole
    /// tenant.
    fn grant_paths(&mut self, grants: &[&str], m: &Model) -> Option<ReadPaths> {
        let t = "t";
        let tenant_field = match &m.scope {
            Scope::Tenant { field } => Some(field.as_str()),
            _ => None,
        };
        let mut out = ReadPaths::default();
        for w in self.grant_ways(grants, m, t) {
            let (from, cond) = match &w.way {
                Way::Id { path, .. } if path.is_empty() => {
                    let cond = format!("{t}.id {}", w.test);
                    out.sources
                        .push(self.scoped(m, &format!("{} {t}", ident(&m.table)), &cond));
                    continue;
                }
                Way::Id { path, .. }
                    if path.len() == 1 && Some(path[0].as_str()) == tenant_field =>
                {
                    out.whole.push(format!(":tenant {}", w.test));
                    continue;
                }
                Way::Set { path, .. } if path.is_empty() => {
                    let cond = format!("{t}.id {}", self.any(&w.ids));
                    out.sources
                        .push(self.scoped(m, &format!("{} {t}", ident(&m.table)), &cond));
                    continue;
                }
                Way::Id { path, .. } => {
                    let (last, refs) = path.split_last()?;
                    let (from, at, parent) = self.along(m, refs)?;
                    let column = ident(&parent.fields.get(last)?.column);
                    if matches!(self.d, Dialect::Sqlite) && refs.is_empty() {
                        // With many NULL parent IDs SQLite may scan the entire
                        // table for an empty IN set. Drive this join from the
                        // distinct granted parents, even after ANALYZE.
                        let granted = format!(
                            "(WITH parents(id) AS ({}) SELECT DISTINCT id FROM parents) granted",
                            w.ids
                        );
                        (
                            format!("{granted} CROSS JOIN {from}"),
                            format!("{at}.{column} = granted.id"),
                        )
                    } else {
                        (from, format!("{at}.{column} {}", w.test))
                    }
                }
                Way::Set { path, .. } => {
                    let (from, at, _) = self.along(m, path)?;
                    (from, format!("{at}.id {}", self.any(&w.ids)))
                }
            };
            out.sources.push(self.scoped(m, &from, &cond));
        }
        Some(out)
    }

    /// A source: the ids of `m`'s records (alias `t`, joined in `from`) where
    /// `cond` holds, in the request's tenant and not deleted. The read rule
    /// is checked again on what it finds; the guard keeps it from gathering,
    /// and the probe from counting, other tenants' records.
    fn scoped(&self, m: &Model, from: &str, cond: &str) -> String {
        format!(
            "SELECT t.id FROM {from} WHERE ({cond}) AND ({})",
            guard_on(self.schema, &m.name, "t")
        )
    }

    /// The record joined to the parents `refs` lead to: the `FROM` clause,
    /// the last parent's alias (`t` for none) and its model. None where a
    /// step is not a reference.
    fn along<'m>(&self, m: &'m Model, refs: &[String]) -> Option<(String, String, &'m Model)>
    where
        's: 'm,
    {
        let mut from = format!("{} t", ident(&m.table));
        let (mut cur, mut at) = (m, "t".to_string());
        for (i, seg) in refs.iter().enumerate() {
            let f = cur.fields.get(seg)?;
            let FieldType::Ref { target } = &f.ty else {
                return None;
            };
            let next = &self.schema.models[target];
            let a = format!("p{}", i + 1);
            from.push_str(&format!(
                " JOIN {} {a} ON {a}.id = {at}.{}",
                ident(&next.table),
                ident(&f.column)
            ));
            cur = next;
            at = a;
        }
        Some((from, at, cur))
    }

    /// `= ANY(ARRAY(ids))` on Postgres, `IN (ids)` on SQLite.
    fn any(&self, ids: &str) -> String {
        match self.d {
            Dialect::Postgres => format!("= ANY(ARRAY({ids}))"),
            Dialect::Sqlite => format!("IN ({ids})"),
        }
    }

    /// What a record's own column is tested with, for `ids` looked up apart
    /// from it (see [`Lower::every`]).
    fn among(&self, ids: &str) -> String {
        match self.every {
            true => format!("IN ({ids})"),
            false => self.any(ids),
        }
    }

    fn eq(&self, a: &Sv, b: &Sv) -> String {
        let mut s = format!("{} = {}", a.v, b.v);
        if let (Some(ka), Some(kb)) = (&a.kind, &b.kind) {
            if ka != kb {
                s = format!("{ka} = {kb} AND {s}");
            }
        }
        s
    }

    fn lit(&self, l: &Lit) -> String {
        match l {
            Lit::Bool(b) => self.d.bool_lit(*b).into(),
            Lit::Int(i) => i.to_string(),
            Lit::Str(s) => text(s),
        }
    }

    fn term(&mut self, term: &Term, m: &Model, t: &str) -> Sv {
        match term {
            Term::Field { path } => self.path(m, t, &path.0),
            Term::Caller => Sv {
                v: ":caller".into(),
                kind: Some(":caller_kind".into()),
                nullable: false,
            },
            Term::Record => Sv {
                v: format!("{t}.id"),
                kind: m.principal.as_ref().map(|k| format!("'{}'", k.as_str())),
                nullable: false,
            },
            Term::CallerKind => Sv {
                v: ":caller_kind".into(),
                kind: None,
                nullable: false,
            },
            Term::Lit { value } => Sv {
                v: self.lit(value),
                kind: None,
                nullable: false,
            },
            Term::Now => Sv {
                v: ":now".into(),
                kind: None,
                nullable: false,
            },
            Term::Clock { part } => Sv {
                v: format!(":{}", part.param()),
                kind: None,
                nullable: false,
            },
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                let a = self.term(lhs, m, t);
                let b = self.term(rhs, m, t);
                let op = if matches!(term, Term::Add { .. }) {
                    "+"
                } else {
                    "-"
                };
                // A sum past 64 bits fails the statement on Postgres, which
                // does not say in which order it tests conditions: numeric has
                // room, and `Pred::Fits` refuses it. SQLite makes it a float.
                let wide = |s: &Term| match self.d {
                    Dialect::Postgres if s.reads_row() => "::numeric",
                    _ => "",
                };
                Sv {
                    v: format!("({}{} {op} {}{})", a.v, wide(lhs), b.v, wide(rhs)),
                    kind: None,
                    nullable: a.nullable || b.nullable,
                }
            }
        }
    }

    fn model_at(&self, m: &Model, path: &[String]) -> String {
        let mut cur = m;
        for seg in path {
            if let FieldType::Ref { target } = &cur.fields[seg].ty {
                cur = &self.schema.models[target];
            }
        }
        cur.name.clone()
    }

    /// Value of a field path from alias `t`: scalar subqueries for each
    /// reference followed.
    /// A live grant of `grants` to the caller (or a group the caller is in),
    /// in the record's tenant, on the record or on anything it is in, however
    /// far up, as Cedar's `in` has it.
    ///
    /// The grants of each kind of target are looked up once, apart from the
    /// record (`ANY(ARRAY(...))` on Postgres, `IN (...)` on SQLite), so each
    /// way to the record is an index lookup rather than a lookup per row.
    fn granted(&mut self, grants: &[&str], m: &Model, t: &str) -> String {
        self.reads_grants = true;
        if let Some(asked) = &mut self.apart {
            asked.push(grants.iter().map(|g| g.to_string()).collect());
            return format!(":granted_{}", asked.len() - 1);
        }
        let ways: Vec<String> = self
            .grant_ways(grants, m, t)
            .into_iter()
            .map(|w| w.sql)
            .collect();
        format!("({})", ways.join(" OR "))
    }

    /// [`Self::granted`], one way to the record at a time.
    fn grant_ways(&mut self, grants: &[&str], m: &Model, t: &str) -> Vec<GrantWay> {
        let schema = self.schema;
        let mut on: Vec<(String, Way)> = vec![(
            m.name.clone(),
            Way::Id {
                expr: format!("{t}.id"),
                path: Vec::new(),
            },
        )];
        // Along references from model to model. Where records nest in others
        // of their model the lookup of the grants goes on, down the tree.
        let mut stack: Vec<(&Model, Vec<String>)> = vec![(m, Vec::new())];
        let mut nested: Vec<(String, Way)> = Vec::new();
        while let Some((cur, path)) = stack.pop() {
            if self.nests(cur) {
                let expr = match path.is_empty() {
                    true => format!("{t}.id"),
                    false => self.path(m, t, &path).v,
                };
                let path = path.clone();
                nested.push((cur.name.clone(), Way::Id { expr, path }));
            }
            for f in crate::cedar::parent_fields(schema, cur) {
                match &cur.fields[f].ty {
                    FieldType::Ref { target } if *target == cur.name && !path.is_empty() => {}
                    // The tenant is reached directly; the record's tenant
                    // guard already holds its parents in the same one.
                    FieldType::Ref { target }
                        if path.is_empty() || schema.tenant.as_deref() != Some(target.as_str()) =>
                    {
                        let mut p = path.clone();
                        p.push(f.to_string());
                        let expr = self.path(m, t, &p).v;
                        on.push((
                            target.clone(),
                            Way::Id {
                                expr,
                                path: p.clone(),
                            },
                        ));
                        // No ring to follow: `check` refuses models in a ring.
                        if *target != cur.name {
                            stack.push((&schema.models[target], p));
                        }
                    }
                    FieldType::Many {
                        target,
                        through,
                        self_column,
                        target_column,
                    } => {
                        let owner = if path.is_empty() {
                            format!("{t}.id")
                        } else {
                            self.path(m, t, &path).v
                        };
                        on.push((
                            target.clone(),
                            Way::Set {
                                join: ident(&schema.models[through].table),
                                own: ident(self_column),
                                other: ident(target_column),
                                owner,
                                path: path.clone(),
                            },
                        ));
                    }
                    _ => {}
                }
            }
        }
        // To the caller, or to a group the caller is in.
        let gm = &schema.models[crate::schema::GRANT];
        let mut who =
            vec!["(principal_id = :caller AND principal_kind = :caller_kind)".to_string()];
        if let Some(FieldType::Enum { values: named, .. }) =
            gm.fields.get("group_type").map(|f| &f.ty)
        {
            for c in schema.models.values().filter(|c| c.principal.is_some()) {
                let kind = text(c.principal.as_ref().map_or("", |k| k.as_str()));
                let mut in_groups = self.above(c, "= :caller");
                in_groups.retain(|(g, _)| named.contains(g));
                for (group, ids) in in_groups {
                    who.push(format!(
                        "(:caller_kind = {kind} AND group_type = {} AND group_id IN ({ids}))",
                        text(&group)
                    ));
                }
            }
        }
        // The template by name, or a custom role that bundles it.
        let names = grants
            .iter()
            .map(|g| text(g))
            .collect::<Vec<_>>()
            .join(", ");
        let r = self.alias();
        let gives = format!(
            "(\"grant\" IN ({names}) OR role_id IN (SELECT {r}.role_id FROM {} {r} WHERE {r}.\"grant\" IN ({names})))",
            ident(&schema.models[crate::schema::GRANT_ROLE_TEMPLATE].table),
        );
        // Inside a tenant the record's tenant is the request's (its guard says
        // so), which keeps the lookup apart from the record.
        let tenant = match (&schema.tenant, &m.scope) {
            (Some(_), Scope::TenantRoot | Scope::Tenant { .. }) => " AND tenant_id = :tenant",
            _ => "",
        };
        let direct = |me: &mut Self, model: &str| {
            let g = me.alias();
            format!(
                "SELECT {g}.resource_id FROM {} {g} WHERE {g}.resource_type = {} AND {gives} AND ({who}) AND ({g}.expires_at IS NULL OR {g}.expires_at > :now){tenant}",
                ident(&gm.table),
                text(model),
                who = who.join(" OR "),
            )
        };
        // Records nested in one that lies in a granted record of another
        // model. Last, since it finds the most: the database looks it up only
        // for a record that no other way gives.
        let mut found: Vec<(Way, String)> = Vec::new();
        for (model, way) in on {
            let model = &schema.models[&model];
            let ids = match way {
                // Behind a set, all that is above counts.
                Way::Set { .. } => self.covered(model, &direct),
                Way::Id { .. } => {
                    let ids = direct(self, &model.name);
                    self.nested(model, ids, false)
                }
            };
            found.push((way, ids));
        }
        for (model, way) in nested {
            let model = &schema.models[&model];
            let above = self.inside(model, &direct);
            if !above.is_empty() {
                let ids = self.nested(model, above.join(" UNION "), false);
                found.push((way, ids));
            }
        }
        let mut ways = Vec::new();
        for (way, granted) in found {
            let test = self.any(&granted);
            let (sql, ids) = match &way {
                Way::Id { expr, .. } => (format!("{expr} {}", self.among(&granted)), granted),
                Way::Set {
                    join,
                    own,
                    other,
                    owner,
                    ..
                } => {
                    let a = self.alias();
                    let inner =
                        format!("SELECT {a}.{own} FROM {join} {a} WHERE {a}.{other} {test}");
                    (format!("{owner} {}", self.among(&inner)), inner)
                }
            };
            ways.push(GrantWay {
                way,
                test,
                ids,
                sql,
            });
        }
        ways
    }

    /// Where `m`'s records say what they are in: the model above, and the
    /// table with its columns for the record and for what it is in. Not the
    /// tenant, which every record names itself.
    fn edges(&self, m: &Model) -> Vec<Edge> {
        let schema = self.schema;
        crate::cedar::parent_fields(schema, m)
            .filter_map(|f| match &m.fields[f].ty {
                FieldType::Ref { target } => Some(Edge {
                    target: target.clone(),
                    table: ident(&m.table),
                    child: "id".into(),
                    parent: ident(&m.fields[f].column),
                }),
                FieldType::Many {
                    target,
                    through,
                    self_column,
                    target_column,
                } => Some(Edge {
                    target: target.clone(),
                    table: ident(&schema.models[through].table),
                    child: ident(self_column),
                    parent: ident(target_column),
                }),
                _ => None,
            })
            .filter(|e| schema.tenant.as_deref() != Some(e.target.as_str()))
            .collect()
    }

    /// Whether records of `m` can be in other records of `m`.
    fn nests(&self, m: &Model) -> bool {
        self.edges(m).iter().any(|e| e.target == m.name)
    }

    /// The records of `m` that `ids` finds, and those below them in `m`, or
    /// above them with `up`, however deep. `UNION` ends a loop.
    fn nested(&mut self, m: &Model, ids: String, up: bool) -> String {
        let Some(e) = self.edges(m).into_iter().find(|e| e.target == m.name) else {
            return ids;
        };
        let (d, c) = (self.alias(), self.alias());
        let (take, by, some) = match up {
            true => (
                &e.parent,
                &e.child,
                format!(" WHERE {c}.{} IS NOT NULL", e.parent),
            ),
            false => (&e.child, &e.parent, String::new()),
        };
        format!(
            "WITH RECURSIVE {d}(id) AS ({ids} UNION SELECT {c}.{take} FROM {} {c} JOIN {d} ON {c}.{by} = {d}.id{some}) SELECT id FROM {d}",
            e.table
        )
    }

    /// The records of `m` that a grant covers: those it is on (`direct`), and
    /// those in a record it covers.
    fn covered(&mut self, m: &Model, direct: &dyn Fn(&mut Self, &str) -> String) -> String {
        let mut ids = vec![direct(self, &m.name)];
        ids.extend(self.inside(m, direct));
        self.nested(m, ids.join(" UNION "), false)
    }

    /// The records of `m` in a covered record of another model, by the field
    /// that says so.
    fn inside(&mut self, m: &Model, direct: &dyn Fn(&mut Self, &str) -> String) -> Vec<String> {
        let schema = self.schema;
        self.edges(m)
            .into_iter()
            .filter(|e| e.target != m.name)
            .map(|e| {
                let ids = self.covered(&schema.models[&e.target], direct);
                let a = self.alias();
                format!(
                    "SELECT {a}.{} FROM {} {a} WHERE {a}.{} IN ({ids})",
                    e.child, e.table, e.parent
                )
            })
            .collect()
    }

    /// Everything the records of `m` are in whose id passes `test`, by model:
    /// their groups, the groups of those, and so on.
    fn above(&mut self, m: &Model, test: &str) -> Vec<(String, String)> {
        let schema = self.schema;
        let mut out = Vec::new();
        for e in self.edges(m).into_iter().filter(|e| e.target != m.name) {
            let a = self.alias();
            let some = format!(
                "SELECT {a}.{} FROM {} {a} WHERE {a}.{} {test} AND {a}.{} IS NOT NULL",
                e.parent, e.table, e.child, e.parent
            );
            let group = &schema.models[&e.target];
            let all = self.nested(group, some, true);
            out.push((group.name.clone(), all.clone()));
            out.extend(self.above(group, &format!("IN ({all})")));
        }
        out
    }

    fn path(&mut self, m: &Model, t: &str, path: &[String]) -> Sv {
        let mut cur = m;
        let mut v = String::new();
        let mut kind = None;
        let mut nullable = false;
        for (i, seg) in path.iter().enumerate() {
            let f = &cur.fields[seg];
            nullable |= f.optional;
            if i == 0 {
                v = format!("{t}.{}", ident(&f.column));
                if matches!(f.ty, FieldType::PrincipalRef) {
                    kind = Some(format!("{t}.{}", ident(&kind_column(&f.column))));
                }
            } else {
                let a = self.alias();
                let prev = std::mem::take(&mut v);
                v = format!(
                    "(SELECT {a}.{} FROM {} {a} WHERE {a}.id = {prev})",
                    ident(&f.column),
                    ident(&cur.table)
                );
                if matches!(f.ty, FieldType::PrincipalRef) {
                    kind = Some(format!(
                        "(SELECT {a}.{} FROM {} {a} WHERE {a}.id = {prev})",
                        ident(&kind_column(&f.column)),
                        ident(&cur.table)
                    ));
                }
            }
            if let FieldType::Ref { target } = &f.ty {
                cur = &self.schema.models[target];
                if i + 1 == path.len() {
                    if let Some(k) = &cur.principal {
                        kind = Some(format!("'{}'", k.as_str()));
                    }
                }
            }
        }
        Sv { v, kind, nullable }
    }
}

/// A Cedar `like` pattern as SQL's: `*` becomes `%`, `\\*` a star, and SQL's
/// own wildcards are escaped.
fn like_pattern(cedar: &str) -> String {
    let mut out = String::new();
    let mut chars = cedar.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n @ ('%' | '_' | '\\')) => out.extend(['\\', n]),
                Some(n) => out.push(n),
                None => out.push_str("\\\\"),
            },
            '*' => out.push('%'),
            '%' | '_' => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

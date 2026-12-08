//! SQL generation: tables from the Schema IR, and row filters from the
//! Policy IR. Filters use the same two-valued semantics as the evaluator and
//! the solver: a comparison that reads a NULL is false, so `NOT` cannot turn
//! an unknown into a grant.
//!
//! Filters take named parameters: `:caller`, `:caller_kind`, `:tenant`,
//! `:now`, and `:role_<name>` when roles are not folded in. Tenant membership
//! is checked when the request starts, before any query runs.

use crate::policy::Op;
use crate::policy::{Pred, Target, Term};
use crate::schema::{FieldType, Lit, Model, Runtime, Scalar, Schema, Scope};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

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

/// A timestamp column set when the row is made, as Atom keeps them.
fn atom_now(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => "TIMESTAMPTZ NOT NULL DEFAULT now()",
        Dialect::Sqlite => "TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')",
    }
}

/// The column type of ids and of references to them.
fn id_type(schema: &Schema, d: Dialect) -> &'static str {
    match (schema.runtime, d) {
        (Runtime::Neutron, _) => d.int(),
        (Runtime::Atom, Dialect::Postgres) => "UUID",
        (Runtime::Atom, Dialect::Sqlite) => "BLOB",
    }
}

/// A model's primary key column.
fn id_column(schema: &Schema, d: Dialect) -> String {
    match (schema.runtime, d) {
        (Runtime::Neutron, _) => format!("id {} PRIMARY KEY", d.int()),
        (Runtime::Atom, Dialect::Postgres) => "id UUID PRIMARY KEY DEFAULT gen_random_uuid()".into(),
        (Runtime::Atom, Dialect::Sqlite) => format!("id BLOB PRIMARY KEY NOT NULL DEFAULT ({SQLITE_UUID_V4})"),
    }
}

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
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
    /// Index name and its `CREATE INDEX` statement.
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

/// `CREATE TABLE` statements for every model, and on Atom the view of its
/// callers.
pub fn ddl(schema: &Schema, d: Dialect) -> String {
    let mut s: String = tables(schema, d)
        .iter()
        .map(|t| t.create() + "\n")
        .collect();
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
                "SELECT t.id, t.\"kind\", t.\"name\", t.\"status\", t.\"managed_by\", {tenant} AS tenant_id, t.\"created_at\", t.\"deleted_at\" FROM {} t",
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

/// On Atom: every caller's id with its kind. Each principal model's table
/// references its row, and so do Atom's own tables (credentials, sessions,
/// ...): deleting a row here deletes the caller everywhere.
fn principals_table(schema: &Schema, d: Dialect) -> Table {
    let kinds: Vec<String> = schema.principal_kinds().iter().map(|k| text(k.as_str())).collect();
    Table {
        name: "principals".into(),
        columns: vec![
            ("id".into(), id_column(schema, d)),
            (
                "kind".into(),
                format!("\"kind\" TEXT NOT NULL CHECK (\"kind\" IN ({}))", kinds.join(", ")),
            ),
        ],
        constraints: vec!["UNIQUE (id, \"kind\")".into()],
        indexes: Vec::new(),
    }
}

fn table(schema: &Schema, m: &Model, d: Dialect) -> Table {
    let mut cols: Vec<(String, String)> =
        vec![("id".into(), id_column(schema, d))];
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
        cols.push(("created_at".into(), format!("\"created_at\" {}", atom_now(d))));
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
    for f in m.fields.values() {
        let null = if f.optional { "" } else { " NOT NULL" };
        let col = ident(&f.column);
        let default = f.default.as_ref().map(|v| match v {
            Lit::Bool(b) => format!(" DEFAULT {}", d.bool_lit(*b)),
            Lit::Int(i) => format!(" DEFAULT {i}"),
            Lit::Str(s) => format!(" DEFAULT {}", text(s)),
        });
        let default = default.unwrap_or_default();
        let name = f.column.clone();
        match &f.ty {
            FieldType::Scalar { scalar } => {
                let ty = match (scalar, d) {
                    (Scalar::Text, _) => "TEXT",
                    (Scalar::Bool, Dialect::Sqlite) => "INTEGER",
                    (Scalar::Bool, Dialect::Postgres) => "BOOLEAN",
                    (Scalar::Uuid, Dialect::Postgres) => "UUID",
                    (Scalar::Uuid, Dialect::Sqlite) => match schema.runtime {
                        Runtime::Neutron => "TEXT",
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
                // SQLite has no regular expressions of its own: the runtime
                // registers `regexp()`, which `REGEXP` calls.
                if let Some(p) = &f.pattern {
                    let op = match d {
                        Dialect::Postgres => "~",
                        Dialect::Sqlite => "REGEXP",
                    };
                    c.push_str(&format!(" CHECK ({col} {op} {})", text(p)));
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
                // A target whose tenant is optional may be in no tenant (a
                // global caller on Atom), so nothing ties it to ours.
                let target_tenant = match &tm.scope {
                    Scope::Tenant { field } if !tm.fields[field].optional => {
                        Some(tm.fields[field].column.clone())
                    }
                    _ => None,
                };
                // The runtime's own tables promise no `(tenant, id)` key
                // (Atom's global entities have no tenant), so a reference to
                // one is a plain foreign key.
                match (&tenant_col, target_tenant) {
                    (Some(tc), Some(ttc)) if tc != &f.column && !tm.external => cons.push(format!(
                        "FOREIGN KEY ({}, {col}) REFERENCES {} ({}, id)",
                        ident(tc),
                        ident(&tm.table),
                        ident(&ttc)
                    )),
                    // On Atom a tenant takes what it holds with it when it
                    // is purged.
                    _ => cons.push(format!(
                        "FOREIGN KEY ({col}) REFERENCES {} (id){}",
                        ident(&tm.table),
                        if atom && tm.scope == Scope::TenantRoot { " ON DELETE CASCADE" } else { "" }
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
                    (true, Dialect::Postgres) => format!("{col} TEXT[] NOT NULL DEFAULT '{{}}'"),
                    (true, Dialect::Sqlite) => {
                        format!("{col} TEXT NOT NULL DEFAULT '[]' CHECK (json_valid({col}))")
                    }
                    (false, _) => format!("{col} TEXT NOT NULL DEFAULT '[]'"),
                },
            )),
            FieldType::Many { .. } => {}
        }
        if f.unique {
            match &tenant_col {
                Some(tc) if tc != &f.column => cons.push(format!("UNIQUE ({}, {col})", ident(tc))),
                _ => cons.push(format!("UNIQUE ({col})")),
            }
        }
    }
    if let Some(tc) = &tenant_col {
        cons.push(format!("UNIQUE ({}, id)", ident(tc)));
    }
    if let (true, Some(c)) = (atom, &m.soft_delete) {
        let ty = match d {
            Dialect::Postgres => "TIMESTAMPTZ",
            Dialect::Sqlite => "TEXT",
        };
        cols.push((c.clone(), format!("{} {ty}", ident(c))));
    }
    let indexes = m
        .indexes
        .iter()
        .enumerate()
        .map(|(i, ix)| {
            let cols: Vec<String> = ix
                .iter()
                .filter_map(|c| m.fields.get(c))
                .map(|f| ident(&f.column))
                .collect();
            let name = format!("{}_ix{i}", m.table);
            let sql = format!(
                "CREATE INDEX {} ON {} ({});",
                ident(&name),
                ident(&m.table),
                cols.join(", ")
            );
            (name, sql)
        })
        .collect();
    Table {
        name: m.table.clone(),
        columns: cols,
        constraints: cons,
        indexes,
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

/// [`filter`] over the table aliased `alias`.
pub fn filter_on(
    schema: &Schema,
    model: &str,
    target: &Target,
    roles: Option<&BTreeSet<String>>,
    d: Dialect,
    alias: &str,
) -> String {
    let t = alias;
    let m = &schema.models[model];
    let mut l = Lower {
        schema,
        roles,
        d,
        n: 0,
    };
    let mut parts = Vec::new();
    if let Some(c) = &m.soft_delete {
        parts.push(format!("{t}.{} IS NULL", ident(c)));
    }
    match &m.scope {
        Scope::Global => {}
        Scope::TenantRoot => parts.push(format!("{t}.id = :tenant")),
        Scope::Tenant { field } => {
            parts.push(format!("{t}.{} = :tenant", ident(&m.fields[field].column)))
        }
    }
    let rules = match target {
        Target::Action(a) => vec![m.access.action(*a)],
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
                    Some(p) => parts.push(l.pred(&p, m, t)),
                    None => parts.push("1 = 0".into()),
                }
                match r.deny.as_ref().map(folded) {
                    None | Some(Pred::False) => {}
                    Some(p) => parts.push(format!("NOT ({})", l.pred(&p, m, t))),
                }
            }
        }
    }
    if parts.is_empty() {
        return "1 = 1".into();
    }
    parts
        .into_iter()
        .map(|p| format!("({p})"))
        .collect::<Vec<_>>()
        .join("\n  AND ")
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
    let m = &schema.models[model];
    let r = m.access.field(field, crate::policy::FieldAction::Read)?;
    let mut l = Lower {
        schema,
        roles,
        d,
        n: 0,
    };
    let folded = |p: &Pred| match roles {
        Some(rs) => crate::policy::fold(p, rs),
        None => p.clone(),
    };
    let mut parts = Vec::new();
    match r.allow.as_ref().map(folded) {
        Some(Pred::True) => {}
        Some(p) => parts.push(l.pred(&p, m, alias)),
        None => parts.push("1 = 0".into()),
    }
    match r.deny.as_ref().map(folded) {
        None | Some(Pred::False) => {}
        Some(p) => parts.push(format!("NOT ({})", l.pred(&p, m, alias))),
    }
    Some(if parts.is_empty() {
        "1 = 1".into()
    } else {
        parts.iter().map(|p| format!("({p})")).collect::<Vec<_>>().join(" AND ")
    })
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

struct Lower<'a> {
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

impl Lower<'_> {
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
                let parts: Vec<String> = args
                    .iter()
                    .map(|a| format!("({})", self.pred(a, m, t)))
                    .collect();
                parts.join(" OR ")
            }
            Pred::Not { arg } => format!("NOT ({})", self.pred(arg, m, t)),
            Pred::HasRole { role } => match self.roles {
                Some(rs) if rs.contains(role) => "1 = 1".into(),
                Some(_) => "1 = 0".into(),
                None => format!(":role_{role} = {}", self.d.bool_lit(true)),
            },
            Pred::IsSet { path } => {
                let s = self.path(m, t, &path.0);
                format!("{} IS NOT NULL", s.v)
            }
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
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                let a = self.term(lhs, m, t);
                let b = self.term(rhs, m, t);
                let op = if matches!(term, Term::Add { .. }) {
                    "+"
                } else {
                    "-"
                };
                Sv {
                    v: format!("({} {op} {})", a.v, b.v),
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

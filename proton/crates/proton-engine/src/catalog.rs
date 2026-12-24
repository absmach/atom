//! What a database's own catalog says its tables are: columns (type,
//! nullability, default), foreign keys, unique and other indexes, and check
//! constraints. Read the same way from the generated tables and from the
//! migrated ones, so the two can be compared (see `drift`).

use crate::indexes::Found;
use anyhow::Result;
use proton_core::sql::Dialect;

/// Column names, then rows, every value as text.
pub type Rows = (Vec<String>, Vec<Vec<String>>);

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub nullable: bool,
    /// `NOT NULL … NOT VALID`, from PostgreSQL 18 on: older records may still
    /// have no value.
    pub unchecked: bool,
    pub default: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableShape {
    pub name: String,
    pub columns: Vec<Column>,
    /// Foreign keys, `(cols) → table (cols)`.
    pub keys: Vec<String>,
    /// Indexes, `(cols)` or `unique (cols)`.
    pub indexes: Vec<String>,
    /// Check constraints, as the database prints them.
    pub checks: Vec<String>,
}

/// Every table but Proton's own bookkeeping, by name.
pub type Shape = Vec<TableShape>;

fn quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn first(rows: Rows) -> Vec<String> {
    rows.1
        .into_iter()
        .filter_map(|r| r.into_iter().next())
        .collect()
}

/// The `CHECK (…)` clauses of a `CREATE TABLE` statement, whitespace folded.
fn checks_in(create: &str) -> Vec<String> {
    let mut out = Vec::new();
    let upper = create.to_uppercase();
    let mut from = 0;
    while let Some(i) = upper[from..].find("CHECK") {
        let start = from + i;
        let Some(open) = create[start..].find('(').map(|o| start + o) else {
            break;
        };
        let mut depth = 0;
        let mut end = open;
        for (j, c) in create[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + j;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push(format!(
            "CHECK {}",
            create[open..=end]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        ));
        from = end + 1;
    }
    out.sort();
    out
}

/// The indexes as they stand, but for the primary keys.
pub fn indexes(d: Dialect, query: &mut dyn FnMut(&str) -> Result<Rows>) -> Result<Vec<Found>> {
    let rows = query(match d {
        Dialect::Sqlite => {
            "SELECT t.name, i.name, i.\"unique\", i.origin = 'u',
                    coalesce((SELECT sql FROM sqlite_master WHERE type = 'index' AND name = i.name),
                      (SELECT 'UNIQUE (' || group_concat(name, ', ') || ')' FROM (SELECT name FROM pragma_index_info(i.name) ORDER BY seqno)))
             FROM sqlite_master t JOIN pragma_index_list(t.name) i
             WHERE t.type = 'table' AND i.origin <> 'pk' ORDER BY 1, 2"
        }
        Dialect::Postgres => {
            "SELECT t.relname, i.relname, x.indisunique::int::text, (c.oid IS NOT NULL)::int::text,
                    coalesce(pg_get_constraintdef(c.oid), pg_get_indexdef(i.oid))
             FROM pg_index x JOIN pg_class t ON t.oid = x.indrelid JOIN pg_class i ON i.oid = x.indexrelid
             JOIN pg_namespace n ON n.oid = t.relnamespace
             LEFT JOIN pg_constraint c ON c.conindid = i.oid AND c.contype = 'u'
             WHERE n.nspname = current_schema() AND NOT x.indisprimary ORDER BY 1, 2"
        }
    })?;
    Ok(rows
        .1
        .into_iter()
        .map(|r| Found {
            on: crate::indexes::on(&r[4]),
            table: r[0].clone(),
            name: r[1].clone(),
            unique: r[2] == "1",
            constraint: r[3] == "1",
        })
        .collect())
}

/// The names of what a database holds, but Proton's own records: tables and
/// views, and in Postgres sequences, in any schema. What an extension brings
/// is nobody's.
pub fn anything(d: Dialect, query: &mut dyn FnMut(&str) -> Result<Rows>) -> Result<Vec<String>> {
    Ok(first(query(match d {
        Dialect::Sqlite => {
            "SELECT name FROM sqlite_master WHERE type IN ('table', 'view')
               AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
               AND name NOT IN ('app_migrations', 'proton_seeds') ORDER BY name"
        }
        Dialect::Postgres => {
            "SELECT CASE WHEN n.nspname = current_schema() THEN '' ELSE n.nspname || '.' END || c.relname
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S')
               AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
               AND NOT (n.nspname = current_schema() AND c.relname IN ('app_migrations', 'proton_seeds'))
               AND NOT EXISTS (SELECT 1 FROM pg_depend d
                               WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid
                                 AND (d.deptype = 'e' OR c.relkind = 'S' AND d.deptype IN ('a', 'i')))
             ORDER BY 1"
        }
    })?))
}

/// The tables as they stand, through `query`, which runs one statement.
pub fn shape(d: Dialect, query: &mut dyn FnMut(&str) -> Result<Rows>) -> Result<Shape> {
    let mut out = Vec::new();
    match d {
        Dialect::Sqlite => {
            let tables = query("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('app_migrations', 'proton_seeds') ORDER BY name")?.1;
            for t in tables {
                let (name, create) = (t[0].clone(), t[1].clone());
                let q = quote(&name);
                let columns = query(&format!(
                    "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{q}')"
                ))?
                .1
                .into_iter()
                .map(|r| Column {
                    name: r[0].clone(),
                    ty: r[1].to_lowercase(),
                    nullable: r[2] == "0" && r[4] == "0",
                    unchecked: false,
                    default: Some(r[3].clone()).filter(|d| d != "NULL"),
                })
                .collect();
                // Composite keys come one row per column, numbered by id.
                let mut keys: Vec<(String, Vec<String>, String, Vec<String>)> = Vec::new();
                for r in query(&format!("SELECT id, \"from\", \"table\", \"to\" FROM pragma_foreign_key_list('{q}') ORDER BY id, seq"))?.1 {
                    match keys.iter_mut().find(|k| k.0 == r[0]) {
                        Some(k) => {
                            k.1.push(r[1].clone());
                            k.3.push(r[3].clone());
                        }
                        None => keys.push((r[0].clone(), vec![r[1].clone()], r[2].clone(), vec![r[3].clone()])),
                    }
                }
                let mut keys: Vec<String> = keys
                    .into_iter()
                    .map(|(_, f, t, to)| format!("({}) → {t} ({})", f.join(", "), to.join(", ")))
                    .collect();
                keys.sort();
                let mut indexes = Vec::new();
                for r in query(&format!(
                    "SELECT name, \"unique\", origin FROM pragma_index_list('{q}') ORDER BY name"
                ))?
                .1
                {
                    if r[2] == "pk" {
                        continue;
                    }
                    let mut cols = first(query(&format!(
                        "SELECT name FROM pragma_index_info('{}') ORDER BY seqno",
                        quote(&r[0])
                    ))?)
                    .join(", ");
                    // An index on expressions (`coalesce(x, '')`) names no
                    // columns for them: its own text does.
                    if cols.split(", ").any(|c| c == "NULL") {
                        let sql = first(query(&format!(
                            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = '{}'",
                            quote(&r[0])
                        ))?)
                        .concat();
                        if let (Some(i), Some(j)) = (sql.find(" ON "), sql.rfind(')')) {
                            if let Some(k) = sql[i..j].find('(') {
                                cols = sql[i + k + 1..j]
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                            }
                        }
                    }
                    let unique = if r[1] == "1" { "unique " } else { "" };
                    indexes.push(format!("{unique}({cols})"));
                }
                indexes.sort();
                let mut checks = checks_in(&create);
                checks.extend(first(query(&format!(
                    "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND tbl_name = '{q}'
                     AND name LIKE '%no\\_overlap%' ESCAPE '\\' ORDER BY name"
                ))?));
                out.push(TableShape {
                    name,
                    columns,
                    keys,
                    indexes,
                    checks,
                });
            }
        }
        Dialect::Postgres => {
            let names = first(query("SELECT table_name FROM information_schema.tables WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' AND table_name NOT IN ('app_migrations', 'proton_seeds') ORDER BY 1")?);
            for t in names {
                let q = quote(&t);
                let columns = query(&format!("SELECT column_name, data_type, is_nullable, column_default, EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conrelid = to_regclass(quote_ident(table_schema) || '.' || quote_ident(table_name)) AND c.contype = 'n' AND NOT c.convalidated AND ordinal_position = ANY (c.conkey))::int FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = '{q}' ORDER BY ordinal_position"))?
                    .1
                    .into_iter()
                    .map(|r| Column { name: r[0].clone(), ty: r[1].clone(), nullable: r[2] == "YES", unchecked: r[4] == "1", default: Some(r[3].clone()).filter(|d| d != "NULL") })
                    .collect();
                let constraint = |kind: char,
                                  query: &mut dyn FnMut(&str) -> Result<Rows>|
                 -> Result<Vec<String>> {
                    Ok(first(query(&format!(
                        "SELECT pg_get_constraintdef(c.oid) FROM pg_constraint c JOIN pg_class t ON t.oid = c.conrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
                         WHERE n.nspname = current_schema() AND t.relname = '{q}' AND c.contype = '{kind}' ORDER BY 1"
                    ))?))
                };
                let keys = constraint('f', query)?
                    .into_iter()
                    .map(|k| k.replace("FOREIGN KEY ", "").replace(" REFERENCES ", " → "))
                    .collect();
                let mut checks = constraint('c', query)?;
                checks.extend(constraint('x', query)?);
                let mut indexes: Vec<String> = first(query(&format!(
                    "SELECT indexdef FROM pg_indexes WHERE schemaname = current_schema() AND tablename = '{q}' AND indexname NOT LIKE '%_pkey' ORDER BY indexname"
                ))?)
                .into_iter()
                .map(|d| {
                    let unique = if d.starts_with("CREATE UNIQUE") { "unique " } else { "" };
                    // Without the table's schema, which differs between a
                    // scratch database and the project's.
                    format!("{unique}{}", crate::indexes::on(&d))
                })
                .collect();
                indexes.sort();
                out.push(TableShape {
                    name: t,
                    columns,
                    keys,
                    indexes,
                    checks,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::checks_in;

    #[test]
    fn finds_check_clauses() {
        let sql = "CREATE TABLE t (\n  a TEXT CHECK (a IN ('x', 'y')),\n  b TEXT CHECK (length(b)   BETWEEN 1 AND 9)\n)";
        assert_eq!(
            checks_in(sql),
            [
                "CHECK (a IN ('x', 'y'))",
                "CHECK (length(b) BETWEEN 1 AND 9)"
            ]
        );
    }
}

//! Migrations: SQL files that a person or an agent may edit, generated as
//! the difference between the tables of the last migration and the tables
//! the schema gives now.
//!
//! Neutron writes only what is safe to run unattended: new tables, columns
//! and indexes. A change that can lose data or needs a table rebuilt (a
//! dropped table or column, a changed column, a new constraint on SQLite) is
//! written as a `-- review:` comment with the statement commented out.
//!
//! The snapshot keeps the tables as Neutron generated them at the last
//! migration, and a checksum of each file it wrote, so files changed by hand
//! can be told apart. Row filters are never part of a migration: they are
//! what the proofs are about, and stay generated.

use crate::sql::{ident, Dialect, Table};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub dialect: Dialect,
    /// The tables as of the last migration.
    pub tables: Vec<Table>,
    /// Each migration file and the checksum of the text Neutron wrote.
    pub files: BTreeMap<String, String>,
    /// On Atom, the `principal_info` view as of the last migration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_view: Option<String>,
}

impl Snapshot {
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            tables: Vec::new(),
            files: BTreeMap::new(),
            principal_view: None,
        }
    }

    /// What the model has that these migrations do not give yet: the
    /// changes the next migration would hold, a remade view of callers
    /// included. Empty when the migrations are up to date, which is what a
    /// runtime checks before it serves the model.
    pub fn behind(&self, schema: &crate::Schema) -> Vec<Change> {
        let mut changes = diff(
            &self.tables,
            &crate::sql::tables(schema, self.dialect),
            self.dialect,
        );
        let view = crate::sql::principal_view(schema, self.dialect);
        if view != self.principal_view {
            changes.push(run(
                view.unwrap_or_else(|| "DROP VIEW principal_info".into())
            ));
        }
        changes
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub sql: String,
    /// Why a person should look at it.
    pub note: Option<String>,
    /// Left commented out: Neutron will not run it on its own.
    pub commented: bool,
}

fn run(sql: String) -> Change {
    Change {
        sql,
        note: None,
        commented: false,
    }
}

fn review(note: String, sql: String, commented: bool) -> Change {
    Change {
        sql,
        note: Some(note),
        commented,
    }
}

/// What turns the `old` tables into the `new` ones.
/// SQLite's way to change a column: a new table with the new definition,
/// the rows copied over, the old one dropped and the new one renamed, with
/// foreign keys off meanwhile (Studio turns them off around a migration;
/// the pragmas do it when the file runs elsewhere, outside a transaction).
fn rebuild(t: &Table) -> String {
    let tmp = format!("{}__neutron_new", t.name);
    let create = Table {
        name: tmp.clone(),
        indexes: Vec::new(),
        ..t.clone()
    }
    .create();
    let cols: Vec<String> = t.columns.iter().map(|(c, _)| ident(c)).collect();
    let mut s = format!(
        "PRAGMA foreign_keys = OFF;\n{}INSERT INTO {} ({cols}) SELECT {cols} FROM {};\nDROP TABLE {};\nALTER TABLE {} RENAME TO {};\n",
        create,
        ident(&tmp),
        ident(&t.name),
        ident(&t.name),
        ident(&tmp),
        ident(&t.name),
        cols = cols.join(", ")
    );
    for (_, ix) in &t.indexes {
        s.push_str(ix);
        s.push('\n');
    }
    s.push_str("PRAGMA foreign_keys = ON;");
    s
}

pub fn diff(old: &[Table], new: &[Table], d: Dialect) -> Vec<Change> {
    let mut out = Vec::new();
    for t in new {
        let Some(o) = old.iter().find(|o| o.name == t.name) else {
            out.push(run(t.create().trim_end().to_string()));
            continue;
        };
        let name = ident(&t.name);
        // Columns that only lost NOT NULL: no data is lost making them so.
        let relaxed: Vec<&String> = t
            .columns
            .iter()
            .filter_map(|(c, def)| {
                let (_, odef) = o.columns.iter().find(|(oc, _)| oc == c)?;
                (odef != def && odef.replacen(" NOT NULL", "", 1) == *def).then_some(c)
            })
            .collect();
        // SQLite cannot alter a column: rebuild the table, when relaxing is
        // all that changed in its columns and constraints.
        let only_relaxed = !relaxed.is_empty()
            && t.columns.len() == o.columns.len()
            && t.columns.iter().all(|(c, def)| {
                relaxed.contains(&c) || o.columns.iter().any(|(oc, od)| oc == c && od == def)
            })
            && t.constraints == o.constraints;
        if d == Dialect::Sqlite && only_relaxed {
            out.push(review(
                format!("{name}: {} no longer NOT NULL; SQLite rebuilds the table to change that, keeping every row", relaxed.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")),
                rebuild(t),
                false,
            ));
            continue;
        }
        for (c, def) in &t.columns {
            match o.columns.iter().find(|(oc, _)| oc == c) {
                None if def.contains("NOT NULL") && !def.contains(" DEFAULT ") => out.push(review(
                    format!("{name}.{c} is NOT NULL without a default: this fails if the table has rows"),
                    format!("ALTER TABLE {name} ADD COLUMN {def};"),
                    false,
                )),
                None => out.push(run(format!("ALTER TABLE {name} ADD COLUMN {def};"))),
                Some(_) if d == Dialect::Postgres && relaxed.contains(&c) => {
                    out.push(run(format!("ALTER TABLE {name} ALTER COLUMN {} DROP NOT NULL;", ident(c))))
                }
                Some((_, odef)) if odef != def => out.push(review(
                    format!("{name}.{c} changed from `{odef}`"),
                    format!("-- to `{def}`; how depends on the data"),
                    true,
                )),
                Some(_) => {}
            }
        }
        for (c, _) in &o.columns {
            if !t.columns.iter().any(|(nc, _)| nc == c) {
                out.push(review(
                    format!("{name}.{c} is gone from the schema; dropping it loses its data"),
                    format!("ALTER TABLE {name} DROP COLUMN {};", ident(c)),
                    true,
                ));
            }
        }
        for con in &t.constraints {
            if !o.constraints.contains(con) {
                match d {
                    Dialect::Postgres => out.push(review(
                        format!("new constraint on {name}: existing rows must satisfy it"),
                        format!("ALTER TABLE {name} ADD {con};"),
                        false,
                    )),
                    Dialect::Sqlite => out.push(review(
                        format!("new constraint on {name}; SQLite needs the table rebuilt"),
                        con.clone(),
                        true,
                    )),
                }
            }
        }
        for con in &o.constraints {
            if !t.constraints.contains(con) {
                out.push(review(
                    format!("constraint dropped from {name}"),
                    con.clone(),
                    true,
                ));
            }
        }
        for (ix, sql) in &o.indexes {
            if !t.indexes.iter().any(|(n, s)| n == ix && s == sql) {
                out.push(run(format!("DROP INDEX {};", ident(ix))));
            }
        }
        for (ix, sql) in &t.indexes {
            if !o.indexes.iter().any(|(n, s)| n == ix && s == sql) {
                out.push(run(sql.clone()));
            }
        }
    }
    for o in old {
        if !new.iter().any(|t| t.name == o.name) {
            out.push(review(
                format!(
                    "table {} is gone from the schema; dropping it loses its data",
                    ident(&o.name)
                ),
                format!("DROP TABLE {};", ident(&o.name)),
                true,
            ));
        }
    }
    out
}

/// The text of a migration file.
pub fn render(title: &str, changes: &[Change]) -> String {
    let mut s = format!(
        "-- {title}\n-- Generated by `neutron migrate`; edit it as you need. A `-- review:`\n\
         -- line is a change Neutron leaves to a person.\n"
    );
    for c in changes {
        s.push('\n');
        if let Some(n) = &c.note {
            s.push_str(&format!("-- review: {n}\n"));
        }
        if c.commented {
            for line in c.sql.lines() {
                if line.starts_with("--") {
                    s.push_str(line);
                } else {
                    s.push_str(&format!("-- {line}"));
                }
                s.push('\n');
            }
        } else {
            s.push_str(&c.sql);
            s.push('\n');
        }
    }
    s
}

/// `0003_add_tasks.sql` for the third migration named "add tasks".
pub fn file_name(number: usize, name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .split('_')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    let slug = if slug.is_empty() {
        "migration".into()
    } else {
        slug
    };
    format!("{number:04}_{slug}.sql")
}

/// FNV-1a: stable across builds, enough to notice an edited file.
pub fn checksum(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str, cols: &[(&str, &str)], ix: &[&str]) -> Table {
        Table {
            name: name.into(),
            columns: cols
                .iter()
                .map(|(c, d)| (c.to_string(), d.to_string()))
                .collect(),
            constraints: vec![],
            indexes: ix
                .iter()
                .map(|c| {
                    (
                        format!("{name}_{c}"),
                        format!("CREATE INDEX \"{name}_{c}\" ON \"{name}\" (\"{c}\");"),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn adds_safely_and_leaves_losses_to_a_person() {
        let old = vec![table(
            "project",
            &[
                ("id", "id BIGINT PRIMARY KEY"),
                ("name", "\"name\" TEXT NOT NULL"),
                ("old", "\"old\" TEXT"),
            ],
            &[],
        )];
        let new = vec![
            table(
                "project",
                &[
                    ("id", "id BIGINT PRIMARY KEY"),
                    ("name", "\"name\" TEXT NOT NULL"),
                    ("note", "\"note\" TEXT"),
                    ("size", "\"size\" BIGINT NOT NULL"),
                ],
                &["name"],
            ),
            table("task", &[("id", "id BIGINT PRIMARY KEY")], &[]),
        ];
        let ch = diff(&old, &new, Dialect::Postgres);
        let runs: Vec<&str> = ch
            .iter()
            .filter(|c| !c.commented)
            .map(|c| c.sql.as_str())
            .collect();
        assert!(runs.contains(&"ALTER TABLE \"project\" ADD COLUMN \"note\" TEXT;"));
        assert!(runs
            .iter()
            .any(|s| s.starts_with("CREATE INDEX \"project_name\"")));
        assert!(runs.iter().any(|s| s.starts_with("CREATE TABLE \"task\"")));
        let size = ch.iter().find(|c| c.sql.contains("\"size\"")).unwrap();
        assert!(size.note.is_some() && !size.commented);
        let drop = ch.iter().find(|c| c.sql.contains("DROP COLUMN")).unwrap();
        assert!(drop.commented);
        assert!(diff(&new, &new, Dialect::Postgres).is_empty());

        let text = render("0002 add notes", &ch);
        assert!(text.contains("-- ALTER TABLE \"project\" DROP COLUMN \"old\";"));
        assert_eq!(file_name(2, "Add notes!"), "0002_add_notes.sql");
        assert_ne!(checksum(&text), checksum(&(text.clone() + " ")));
    }

    #[test]
    fn migrations_are_behind_until_they_give_the_model() {
        let compile = |extra: &str| {
            let schema = format!("@tenant entity Shop {{ name: String, member: Role }};\n{extra}");
            let sources = [crate::Source {
                name: "schema/app.cedarschema".into(),
                text: schema,
            }];
            let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
            c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
        };
        let s = compile("");
        let mut snap = Snapshot::new(Dialect::Postgres);
        assert!(!snap.behind(&s).is_empty(), "no migrations yet");
        snap.tables = crate::sql::tables(&s, Dialect::Postgres);
        snap.principal_view = crate::sql::principal_view(&s, Dialect::Postgres);
        assert_eq!(snap.behind(&s), vec![], "the migrations give the model");
        let more = compile("entity Human { phone?: String };");
        let behind = snap.behind(&more);
        assert!(
            behind.iter().any(|c| c.sql.contains("\"phone\"")),
            "{behind:?}"
        );
    }
}

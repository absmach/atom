//! Migrations: SQL files that a person or an agent may edit, generated as
//! the difference between the tables of the last migration and the tables
//! the schema gives now.
//!
//! Proton writes only what is safe to run unattended: new tables, columns
//! and indexes. A change that can lose data or needs a table rebuilt (a
//! dropped table or column, a changed column, a new constraint on SQLite) is
//! written as a `-- review:` comment with the statement commented out.
//!
//! The snapshot keeps the tables as Proton generated them at the last
//! migration, and a checksum of each file it wrote, so files changed by hand
//! can be told apart. Row filters are never part of a migration: they are
//! what the proofs are about, and stay generated.

use crate::overlap::{GIST, GIST_EXTENSION};
use crate::row_check::named;
use crate::sql::{ident, Dialect, Table, TRIGRAMS, TRIGRAMS_EXTENSION};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub dialect: Dialect,
    /// The tables as of the last migration.
    pub tables: Vec<Table>,
    /// Each migration file and the checksum of the text Proton wrote.
    pub files: BTreeMap<String, String>,
    /// On Atom, the `principal_info` view as of the last migration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_view: Option<String>,
    /// The last migration is a draft, which still follows the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Before>,
}

/// What there was before a draft.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Before {
    /// The draft.
    pub file: String,
    pub tables: Vec<Table>,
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
            draft: None,
        }
    }

    /// What the model has that these migrations do not give yet: the
    /// changes the next migration would hold, a remade view of callers
    /// included. Empty when the model can be served, which is what a runtime
    /// checks before it does: an index that the model no longer has is in
    /// nobody's way, and the next migration drops it.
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
        let drops = |c: &Change| !c.commented && c.sql.starts_with("DROP INDEX ");
        if changes.iter().all(drops) {
            changes.clear();
        }
        changes
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub sql: String,
    /// Why a person should look at it.
    pub note: Option<String>,
    /// Left commented out: Proton will not run it on its own.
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

/// Whether column definition `new` is `old` with its `IN (...)` list of
/// allowed values grown, and nothing else changed.
fn widens(old: &str, new: &str) -> bool {
    fn split(def: &str) -> Option<(String, std::collections::BTreeSet<String>)> {
        let start = def.find(" IN (")? + 5;
        let end = start + def[start..].find(')')?;
        let values = def[start..end].split(", ").map(str::to_string).collect();
        Some((format!("{}{}", &def[..start], &def[end..]), values))
    }
    match (split(old), split(new)) {
        (Some((rest_o, vo)), Some((rest_n, vn))) => rest_o == rest_n && vo.is_subset(&vn),
        _ => false,
    }
}

/// Whether every row of `o` can move into `t` as it is, as far as the tables
/// tell: no column goes or asks for more, each new one can be left out, and a
/// new key is on a new column, which is empty. Keys are not checked while a
/// table is rebuilt. A row that breaks a new condition stops the migration.
fn takes_every_row(o: &Table, t: &Table, looser: &[&String]) -> bool {
    let is = |table: &Table, c: &str| table.columns.iter().any(|(n, _)| n == c);
    let kept = (t.columns.iter()).all(|(c, def)| match o.columns.iter().find(|(n, _)| n == c) {
        Some((_, was)) => was == def || looser.contains(&c),
        None => !def.contains(" NOT NULL") || def.contains(" DEFAULT "),
    });
    let empty = |key: &str| {
        let on = key.split(')').next().unwrap_or_default();
        (t.columns.iter())
            .any(|(c, def)| on.contains(&ident(c)) && !is(o, c) && !def.contains(" DEFAULT "))
    };
    let keys = (t.constraints.iter())
        .filter(|c| !o.constraints.contains(c))
        .all(|c| c.strip_prefix("FOREIGN KEY (").is_none_or(empty));
    kept && keys
        && o.columns.iter().all(|(c, _)| is(t, c))
        && (o.constraints.iter()).all(|c| t.constraints.contains(c) || named(c).is_some())
}

/// SQLite's way to change a table: a new one with the new definition, the
/// rows copied over, the old one dropped and the new one renamed, with
/// foreign keys off meanwhile (Studio turns them off around a migration;
/// the pragmas do it when the file runs elsewhere, outside a transaction).
/// A view on the table stops the renaming unless it is done the legacy way.
fn rebuild(o: &Table, t: &Table) -> String {
    let tmp = format!("{}__proton_new", t.name);
    let create = Table {
        name: tmp.clone(),
        indexes: Vec::new(),
        ..t.clone()
    }
    .create();
    let cols: Vec<String> = (t.columns.iter())
        .filter(|(c, _)| o.columns.iter().any(|(n, _)| n == c))
        .map(|(c, _)| ident(c))
        .collect();
    let mut s = format!(
        "PRAGMA foreign_keys = OFF;\n{}INSERT INTO {} ({cols}) SELECT {cols} FROM {};\nDROP TABLE {};\n\
         PRAGMA legacy_alter_table = ON;\nALTER TABLE {} RENAME TO {};\nPRAGMA legacy_alter_table = OFF;\n",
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

const TRIGGER: &str = "CREATE TRIGGER";
const LOOKS_FROM_NOW: &str = "looks at rows written from now on: see that none before it break it";

/// What turns the `old` tables into the `new` ones.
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
        // Columns whose list of allowed values only grew (a new enum value,
        // a new grant template): every row still satisfies the new check.
        let widened: Vec<&String> = t
            .columns
            .iter()
            .filter_map(|(c, def)| {
                let (_, odef) = o.columns.iter().find(|(oc, _)| oc == c)?;
                (odef != def && widens(odef, def)).then_some(c)
            })
            .collect();
        // SQLite cannot alter a column or add a constraint, nor add a column
        // whose default is worked out: rebuild the table for those.
        let looser: Vec<&String> = relaxed.iter().chain(&widened).copied().collect();
        let mut why: Vec<String> = Vec::new();
        if !looser.is_empty() {
            let cols: Vec<String> = looser.iter().map(|c| ident(c)).collect();
            why.push(format!("{} accept more than before", cols.join(", ")));
        }
        let new_con = (t.constraints.iter()).filter(|c| !o.constraints.contains(c));
        why.extend(new_con.map(|c| format!("rows must satisfy {c}")));
        let worked_out = t.columns.iter().filter(|(c, def)| {
            def.contains(" DEFAULT (") && !o.columns.iter().any(|(oc, _)| oc == c)
        });
        let freed = (o.constraints.iter()).filter(|c| !t.constraints.contains(c));
        why.extend(freed.filter_map(|c| Some(format!("{} no longer holds", named(c)?))));
        let added = |(ix, sql): &&(String, String)| {
            sql.starts_with(TRIGGER) && !o.indexes.iter().any(|(n, _)| n == ix)
        };
        let triggers = t.indexes.iter().filter(added);
        let triggers: Vec<String> = triggers
            .map(|(ix, _)| format!("{} {LOOKS_FROM_NOW}", ident(ix)))
            .collect();
        why.extend(worked_out.map(|(c, _)| format!("{} gets a value in every row", ident(c))));
        if !why.is_empty() {
            why.extend(triggers);
        }
        if d == Dialect::Sqlite && !why.is_empty() && takes_every_row(o, t, &looser) {
            out.push(review(
                format!(
                    "{name}: {}; SQLite rebuilds the table for that, keeping every row",
                    why.join("; ")
                ),
                rebuild(o, t),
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
                // Postgres names a column's check `<table>_<column>_check`.
                Some(_) if d == Dialect::Postgres && widened.contains(&c) => {
                    let check = def.find(" CHECK (").map(|i| &def[i + 1..]).unwrap_or_default();
                    let con = ident(&format!("{}_{c}_check", t.name));
                    out.push(run(format!("ALTER TABLE {name} DROP CONSTRAINT IF EXISTS {con}, ADD CONSTRAINT {con} {check};")))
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
        // A condition of the app's own has a name, and goes by it: before one
        // that takes its place.
        for con in &o.constraints {
            if let (Dialect::Postgres, false, Some(con)) =
                (d, t.constraints.contains(con), named(con))
            {
                out.push(run(format!("ALTER TABLE {name} DROP CONSTRAINT {con};")));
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
            let done = d == Dialect::Postgres && named(con).is_some();
            if !t.constraints.contains(con) && !done {
                out.push(review(
                    format!("constraint dropped from {name}"),
                    con.clone(),
                    true,
                ));
            }
        }
        let gone = |ix: &&(String, String)| !t.indexes.contains(ix);
        let added = |ix: &&(String, String)| !o.indexes.contains(ix);
        // An index that only changed its name is renamed, not built again.
        // SQLite cannot rename one.
        let mut renamed: Vec<(&str, &str)> = Vec::new();
        if d == Dialect::Postgres {
            for (from, was) in o.indexes.iter().filter(gone) {
                let to = t.indexes.iter().filter(added).find(|(to, is)| {
                    is.replacen(&ident(to), &ident(from), 1) == *was
                        && !o.indexes.iter().any(|(n, _)| n == to)
                        && !renamed.iter().any(|(_, r)| r == to)
                });
                if let Some((to, _)) = to {
                    renamed.push((from, to));
                }
            }
        }
        let unique = |def: &str| def.starts_with("CREATE UNIQUE INDEX");
        for (ix, def) in o.indexes.iter().filter(gone) {
            if renamed.iter().any(|(from, _)| from == ix) {
                continue;
            }
            if def.starts_with(TRIGGER) {
                out.push(run(format!("DROP TRIGGER {};", ident(ix))));
                continue;
            }
            // A unique index that goes, not for another of its name that is
            // unique too, lets in duplicates the rules may count on.
            let kept = t.indexes.iter().any(|(n, d)| n == ix && unique(d));
            if unique(def) && !kept {
                out.push(review(
                    format!("unique index {} is gone from {name}: duplicates are let in once it is dropped", ident(ix)),
                    format!("DROP INDEX {};", ident(ix)),
                    true,
                ));
            } else {
                out.push(run(format!("DROP INDEX {};", ident(ix))));
            }
        }
        for (from, to) in &renamed {
            out.push(run(format!(
                "ALTER INDEX {} RENAME TO {};",
                ident(from),
                ident(to)
            )));
        }
        for (ix, sql) in t.indexes.iter().filter(added) {
            if sql.starts_with(TRIGGER) {
                out.push(review(
                    format!("{} on {name} {LOOKS_FROM_NOW}", ident(ix)),
                    sql.clone(),
                    false,
                ));
            } else if !renamed.iter().any(|(_, to)| to == ix) {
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
    if out.iter().any(|c| c.sql.contains(GIST)) {
        out.insert(0, run(GIST_EXTENSION.into()));
    }
    if out.iter().any(|c| c.sql.contains(TRIGRAMS)) {
        out.insert(0, run(TRIGRAMS_EXTENSION.into()));
    }
    out
}

/// The line that makes a migration run outside a transaction, one statement
/// at a time, as `CREATE INDEX CONCURRENTLY` must on PostgreSQL. In such a
/// file every statement ends with a `;` at the end of a line. One that fails
/// half way runs again from its start, so its statements must bear repeating.
pub const NO_TRANSACTION: &str = "-- proton: no transaction";

/// The statements of a migration that runs outside a transaction; `None` for
/// any other, which runs whole.
pub fn statements(text: &str) -> Option<Vec<String>> {
    if !text.lines().any(|l| l.trim() == NO_TRANSACTION) {
        return None;
    }
    let mut out = Vec::new();
    let mut statement = String::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with("--") {
            continue;
        }
        statement.push_str(line);
        statement.push('\n');
        if line.trim_end().ends_with(';') {
            out.push(std::mem::take(&mut statement).trim().to_string());
        }
    }
    if !statement.trim().is_empty() {
        out.push(statement.trim().to_string());
    }
    Some(out)
}

/// A migration as one script to run in a transaction, with its indexes built
/// the plain way: for a database nobody else writes to, such as a sandbox.
pub fn script(text: &str) -> String {
    match statements(text) {
        Some(s) => s
            .iter()
            .map(|s| s.replacen("INDEX CONCURRENTLY", "INDEX", 1) + "\n")
            .collect(),
        None => text.to_string(),
    }
}

/// `changes` without the indexes they build on tables that exist already,
/// and those indexes built while the table is written to (PostgreSQL only).
/// A build that failed leaves an invalid index behind, so each is dropped
/// first.
pub fn concurrently(changes: &[Change]) -> (Vec<Change>, Vec<Change>) {
    let (mut rest, mut builds) = (Vec::new(), Vec::new());
    for c in changes {
        let build = ["CREATE INDEX ", "CREATE UNIQUE INDEX "]
            .iter()
            .find_map(|p| c.sql.strip_prefix(p).map(|after| (p, after)));
        let name = build.and_then(|(_, after)| after.split(" ON ").next());
        match (build, name) {
            (Some((create, after)), Some(name)) if !c.commented => {
                builds.push(run(format!("DROP INDEX CONCURRENTLY IF EXISTS {name};")));
                builds.push(run(format!("{create}CONCURRENTLY {after}")));
            }
            _ => rest.push(c.clone()),
        }
    }
    (rest, builds)
}

/// The text of a migration file that runs outside a transaction.
pub fn render_outside(title: &str, changes: &[Change]) -> String {
    format!("{NO_TRANSACTION}\n{}", render(title, changes))
}

/// The text of a migration file.
pub fn render(title: &str, changes: &[Change]) -> String {
    let mut s = format!(
        "-- {title}\n-- Generated from the model. Resolve each `-- review:` and remove its marker before applying.\n"
    );
    for c in changes {
        s.push('\n');
        if let Some(n) = &c.note {
            let label = if c.commented { "review" } else { "note" };
            s.push_str(&format!("-- {label}: {n}\n"));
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

/// An unresolved marker is a blocker even if SQL follows it. Earlier
/// generators also labelled executable changes as reviews. Preserve replay
/// of those immutable files, but never consume the next review as a comment.
pub fn unhandled(text: &str) -> Vec<&str> {
    let legacy = text.lines().take(4).any(|line| {
        line == "-- Generated by `proton migrate`; edit it as you need. A `-- review:`"
    });
    let mut lines = text.lines().map(str::trim);
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        let Some(note) = line.strip_prefix("-- review:") else {
            continue;
        };
        if legacy {
            let mut statements = lines
                .clone()
                .take_while(|l| !l.is_empty() && !l.starts_with("-- review:"))
                .filter(|l| !l.starts_with("--"));
            let first = statements.next();
            let rebuild = first == Some("PRAGMA foreign_keys = OFF;")
                && statements
                    .next()
                    .is_some_and(|l| l.starts_with("CREATE TABLE ") && l.contains("__proton_new"));
            if rebuild || first.is_some_and(|l| l.starts_with("ALTER TABLE ")) {
                continue;
            }
        }
        out.push(note.trim());
    }
    out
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
    fn a_list_of_allowed_values_that_grows_is_altered_and_one_that_shrinks_is_left_to_a_person() {
        let col = |vals: &str| {
            table(
                "grants",
                &[
                    ("id", "id BIGINT PRIMARY KEY"),
                    (
                        "grant",
                        &format!("\"grant\" TEXT CHECK (\"grant\" IN ({vals}))"),
                    ),
                ],
                &[],
            )
        };
        let old = vec![col("'viewer'")];
        let grown = vec![col("'editor', 'viewer'")];
        let pg = diff(&old, &grown, Dialect::Postgres);
        assert_eq!(pg.len(), 1);
        assert!(!pg[0].commented && pg[0].sql.contains(r#"DROP CONSTRAINT IF EXISTS "grants_grant_check", ADD CONSTRAINT "grants_grant_check" CHECK ("grant" IN ('editor', 'viewer'))"#), "{pg:?}");
        let lite = diff(&old, &grown, Dialect::Sqlite);
        assert!(
            lite.len() == 1 && !lite[0].commented && lite[0].sql.contains("RENAME TO"),
            "{lite:?}"
        );
        let shrunk = diff(&grown, &old, Dialect::Postgres);
        assert!(shrunk.iter().all(|c| c.commented), "{shrunk:?}");
    }

    #[test]
    fn review_markers_need_explicit_resolution() {
        let change = |commented| review("`a` is gone".into(), "DROP TABLE a;".into(), commented);
        assert_eq!(
            unhandled(&render("0002_x", &[change(true), run("SELECT 1;".into())])),
            ["`a` is gone"]
        );
        assert!(unhandled(&render("0002_x", &[change(false)])).is_empty());
        assert_eq!(
            unhandled("-- review: a\n-- review: b\nUPDATE b;\n"),
            ["a", "b"]
        );
        assert_eq!(unhandled("-- review: a\n/* TODO */\n;"), ["a"]);
        assert!(unhandled("-- reviewed: b\nUPDATE b;").is_empty());
        assert!(unhandled("-- DROP TABLE a;\n").is_empty());
    }

    #[test]
    fn an_index_that_changes_its_name_is_renamed_where_the_database_can() {
        let old = [table("task", &[], &["a", "b"])];
        let mut new = old.clone();
        new[0].indexes[0] = (
            "task_new".into(),
            "CREATE INDEX \"task_new\" ON \"task\" (\"a\");".into(),
        );
        let sql = |d| -> Vec<String> { diff(&old, &new, d).into_iter().map(|c| c.sql).collect() };
        assert_eq!(
            sql(Dialect::Postgres),
            [r#"ALTER INDEX "task_a" RENAME TO "task_new";"#]
        );
        assert_eq!(
            sql(Dialect::Sqlite),
            [
                r#"DROP INDEX "task_a";"#,
                r#"CREATE INDEX "task_new" ON "task" ("a");"#
            ]
        );
    }

    #[test]
    fn indexes_on_tables_in_use_build_in_a_file_of_their_own() {
        let old = [table("task", &[("id", "id BIGINT PRIMARY KEY")], &[])];
        let new = [
            table("task", &[("id", "id BIGINT PRIMARY KEY")], &["a"]),
            table("note", &[("id", "id BIGINT PRIMARY KEY")], &["b"]),
        ];
        let (rest, builds) = concurrently(&diff(&old, &new, Dialect::Postgres));
        // A new table has no rows to build over: its index comes with it.
        assert_eq!(rest.len(), 1);
        assert!(rest[0].sql.contains("CREATE INDEX \"note_b\""), "{rest:?}");
        let text = render_outside("0002_indexes", &builds);
        assert_eq!(
            statements(&text).unwrap(),
            [
                r#"DROP INDEX CONCURRENTLY IF EXISTS "task_a";"#,
                r#"CREATE INDEX CONCURRENTLY "task_a" ON "task" ("a");"#
            ]
        );
        assert_eq!(
            script(&text),
            "DROP INDEX IF EXISTS \"task_a\";\nCREATE INDEX \"task_a\" ON \"task\" (\"a\");\n"
        );
        let whole = render("0001_init", &rest);
        assert_eq!(statements(&whole), None);
        assert_eq!(script(&whole), whole);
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
            let schema = format!(
                "@tenant entity Shop {{ name: String, @creator admin: Role, member: Role }};\n{extra}"
            );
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
        // An index that the model had, as an older Proton made it: it can be
        // served, and the next migration drops it.
        let mut older = snap.clone();
        let human = older.tables.iter_mut().find(|t| t.name == "human");
        human.unwrap().indexes.push((
            "human_old".into(),
            r#"CREATE INDEX "human_old" ON "human" ("tenant_id", id);"#.into(),
        ));
        assert_eq!(older.behind(&s), vec![]);
        let next = diff(&older.tables, &snap.tables, Dialect::Postgres);
        assert_eq!(next[0].sql, r#"DROP INDEX "human_old";"#);
        // Beside a change that Atom waits for, all of them are told.
        let first = &older.behind(&compile("entity Human { phone?: String };"));
        assert!(first.contains(&next[0]) && first.len() > 1, "{first:?}");
        let more = compile("entity Human { phone?: String };");
        let behind = snap.behind(&more);
        assert!(
            behind.iter().any(|c| c.sql.contains("\"phone\"")),
            "{behind:?}"
        );
    }

    #[test]
    fn a_unique_index_that_goes_is_left_to_a_person() {
        let with = |def: &str| {
            let mut t = table("human", &[("name", "\"name\" TEXT")], &[]);
            t.indexes = vec![("human_name_live".into(), def.into())];
            vec![t]
        };
        let unique = with(r#"CREATE UNIQUE INDEX "human_name_live" ON "human" ("name");"#);
        let plain = with(r#"CREATE INDEX "human_name_live" ON "human" ("name");"#);
        let none = vec![table("human", &[("name", "\"name\" TEXT")], &[])];
        for new in [&none, &plain] {
            let ch = diff(&unique, new, Dialect::Sqlite);
            let drop = ch.iter().find(|c| c.sql.starts_with("DROP INDEX")).unwrap();
            assert!(drop.commented && drop.note.is_some(), "{ch:?}");
        }
        // One that stays unique is built again as before.
        let other = with(r#"CREATE UNIQUE INDEX "human_name_live" ON "human" ("name") WHERE 1;"#);
        let ch = diff(&unique, &other, Dialect::Sqlite);
        assert!(ch.iter().all(|c| !c.commented), "{ch:?}");
        // A plain index goes as before.
        assert!(diff(&plain, &none, Dialect::Sqlite)
            .iter()
            .all(|c| !c.commented));
    }
}

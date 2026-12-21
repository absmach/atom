//! What a project says of its data: its migrations and what waits for one,
//! its seeds and indexes, and the filters its policies become.

use crate::project::Open;
use crate::samples::sample_without_roles;
use proton_cli::draft;
use proton_cli::indexes::{self, Row};
use proton_cli::migrations::{self, Migrations};
use proton_cli::seeds::{self, Seed};
use proton_core::migrate::Change;
use proton_core::policy::{Action, Target};
use proton_core::schema::{Runtime, Schema};
use proton_core::sql::{self, Dialect};
use std::collections::HashMap;
use std::path::Path;

/// The SQL that the rules of a model become, for one action.
#[derive(serde::Serialize)]
pub struct Filter {
    pub model: String,
    pub target: String,
    pub sql: String,
    /// The same as a statement that runs, with a caller of the seeds.
    pub sample: String,
}

/// What the project says of its data.
#[derive(serde::Serialize)]
pub struct Data {
    /// The rules may be Postgres row-level security too.
    pub rls: bool,
    /// There are `@materialize` models, with access tables.
    pub materialize: bool,
    pub advice: Vec<proton_core::advise::Advice>,
    pub indexes: Vec<Row>,
    /// The table of each model.
    pub tables: HashMap<String, String>,
    pub runtime: Runtime,
    pub filters: Vec<Filter>,
    pub migrations: Migrations,
    /// The seed files, with what they say.
    pub seeds: Vec<(Seed, String)>,
    /// What is wrong with the seeds in the fixture format.
    pub seed_errors: Vec<String>,
}

/// Read the migrations, seeds and indexes of a project, and its filters for
/// someone who holds `role`. An open draft follows the model on the way.
pub fn load(ws: &Open, role: Option<&str>) -> Result<Data, String> {
    let d = ws.database();
    let p = ws.project.as_ref().ok_or("the project could not be read")?;
    let s = p
        .schema
        .as_ref()
        .ok_or("the sources do not compile; see Design")?;
    let roles = role.map(|r| s.role_closure(&[r.to_string()]));
    let filter = |model: &str, target: String, sql: String| Filter {
        sample: sample_without_roles(model, &target, &sql, s.runtime, d),
        model: model.into(),
        target,
        sql,
    };
    let mut filters = Vec::new();
    for m in s.models.values().filter(|m| !m.access.is_empty()) {
        let mut targets: Vec<Target> = Action::ALL.into_iter().map(Target::Action).collect();
        for (f, rules) in &m.access.fields {
            targets.extend(rules.keys().map(|fa| Target::Field(f.clone(), *fa)));
        }
        for t in targets {
            let target = proton_core::smt::target_label(&t);
            let sql = sql::select(s, &m.name, &t, roles.as_ref(), d);
            filters.push(filter(&m.name, target, sql));
        }
        // The list query: readable records, hidden fields NULL.
        let q = proton_core::list::ListQuery {
            model: m.name.clone(),
            ..Default::default()
        };
        if let Ok(l) = proton_core::list::list(s, &q, roles.as_ref(), d) {
            filters.push(filter(&m.name, "list".into(), l.sql));
        }
    }
    // An open draft follows the model.
    let migrations = draft::follow(&ws.dir, s, d)
        .and_then(|_| migrations::load(&ws.dir, s, d))
        .map_err(|e| format!("{e:#}"))?;
    Ok(Data {
        // Atom applies the rules in the SQL it runs; Postgres's row-level
        // security is for Proton's own runtime.
        rls: d == Dialect::Postgres && s.runtime == Runtime::Proton,
        materialize: s.models.values().any(|m| m.materialize),
        advice: proton_core::advise::advise(s),
        indexes: indexes::list(s, &migrations),
        tables: (s.models.values())
            .map(|m| (m.name.clone(), m.table.clone()))
            .collect(),
        runtime: s.runtime,
        filters,
        migrations,
        seeds: seeds::list(&ws.dir)
            .into_iter()
            .map(|s| {
                let text = std::fs::read_to_string(ws.dir.join(&s.file)).unwrap_or_default();
                (s, text)
            })
            .collect(),
        seed_errors: seeds::problems(&ws.dir, s),
    })
}

/// What a change does, for its card: a short verb and what it acts on.
pub fn describe(c: &Change) -> (&'static str, String) {
    let first = c
        .sql
        .lines()
        .find(|l| !l.trim_start().starts_with("--"))
        .unwrap_or("")
        .trim();
    let quoted: Vec<&str> = first.split('"').skip(1).step_by(2).collect();
    let on = match quoted.as_slice() {
        [t, col, ..] if first.contains("COLUMN") => format!("{t}.{col}"),
        [t, ..] => t.to_string(),
        [] => first.chars().take(60).collect(),
    };
    let verb = match first
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
    {
        v if v.starts_with("CREATE TABLE") => "new table",
        v if v.starts_with("CREATE UNIQUE INDEX") || v.starts_with("CREATE INDEX") => "new index",
        v if v.starts_with("DROP TABLE") => "drop table",
        v if v.starts_with("DROP INDEX") => "drop index",
        _ if first.to_ascii_uppercase().contains("ADD COLUMN") => "new column",
        _ if first.to_ascii_uppercase().contains("DROP COLUMN") => "drop column",
        v if v.starts_with("ALTER TABLE") => "change table",
        _ => "change",
    };
    (verb, on)
}

/// A pending change as it would read in the migration file.
pub fn change_text(c: &Change) -> String {
    let body = if c.commented {
        c.sql
            .lines()
            .map(|l| {
                if l.starts_with("--") {
                    l.to_string()
                } else {
                    format!("-- {l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        c.sql.clone()
    };
    match &c.note {
        Some(n) => format!("-- review: {n}\n{body}"),
        None => body,
    }
}

/// A reason as a sentence, without the marks of code.
pub fn plain(why: &str) -> String {
    let why = why.replace('`', "");
    let mut c = why.chars();
    let first = c.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(c).collect()
}

/// `new column`, `order.note` as a person would say it.
pub fn sentence((verb, on): &(&'static str, String)) -> String {
    plain(&format!("{verb} {on}"))
}

/// The statements of a file, as changes to describe.
pub fn statements(sql: &str) -> Vec<Change> {
    let says = |s: &&str| {
        s.lines()
            .any(|l| !l.trim().is_empty() && !l.starts_with("--"))
    };
    let one = |s: &str| Change {
        sql: s.trim().into(),
        note: None,
        commented: false,
    };
    sql.split(";\n").filter(says).map(one).collect()
}

/// A short name for a migration of `changes`.
fn named(changes: &[Change]) -> String {
    let Some(first) = changes.first() else {
        return "update".into();
    };
    let (verb, on) = describe(first);
    let verb = verb.replace("new ", "add ");
    let name: String = format!("{verb} {on}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    name.to_lowercase()
}

/// Write the changes that no migration has, as a draft that follows the
/// model: the file, when there are any.
pub fn generate(dir: &Path, s: &Schema, d: Dialect) -> anyhow::Result<Option<String>> {
    let m = migrations::load(dir, s, d)?;
    let name = match m.files.is_empty() {
        true => "init".into(),
        false => named(&m.pending),
    };
    m.draft(dir, s, &name)
}

#[cfg(test)]
mod tests {
    use super::{named, statements};

    #[test]
    fn a_migration_is_named_after_its_first_change() {
        let of = |sql: &str| named(&statements(sql));
        assert_eq!(
            of("-- why\nALTER TABLE \"order\" ADD COLUMN \"note\" TEXT;\n"),
            "add_column_order_note"
        );
        assert_eq!(
            of("CREATE TABLE \"tag\" (\n  id INT\n);\nCREATE INDEX \"x\" ON \"tag\" (id);\n"),
            "add_table_tag"
        );
        assert_eq!(of("-- nothing\n"), "update");
    }
}

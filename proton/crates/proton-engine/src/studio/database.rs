//! Work on the project's database: what it lacks, bringing it up to date,
//! more rows, starting over, and reading the rows and plans on it.

use crate::db::{self, Conn};
use crate::draft;
use crate::explore::{self, Named, Page, Table};
use crate::indexes::Found;
use crate::more;
use crate::reset;
use crate::run::database::give_passwords;
use crate::seeds;
use anyhow::{Context as _, Result};
use proton_core::list::{self, ListQuery, Value};
use proton_core::schema::{Runtime, Schema};
use proton_core::sql::Dialect;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A list query's plan on the database, and the lines that scan a whole
/// table.
#[derive(Clone, serde::Serialize)]
pub struct Plan {
    pub model: String,
    pub lines: Vec<String>,
    pub scans: Vec<String>,
}

/// What there is to know of a database that is open.
#[derive(Default, Clone, Debug, serde::Serialize)]
pub struct State {
    /// The migrations it has not applied, and a draft that changed since.
    pub pending: Vec<String>,
    /// Why it cannot go on with the migrations there are.
    pub stuck: Option<String>,
    /// The seed files for this database that it does not have yet.
    pub seeds: Vec<String>,
    /// Seed files changed, or went, since they were loaded.
    pub old_seeds: bool,
    /// `None` when they could not be read.
    pub indexes: Option<Vec<Found>>,
}

fn migrations(dir: &Path, d: Dialect) -> PathBuf {
    dir.join("migrations").join(db::dialect_dir(d))
}

/// The names and checksums of the seeds of the project in `dir`, as the
/// database keeps those it loaded. Seeds are made into SQL to have them,
/// which for a large seed takes long: whoever asks often keeps these.
pub fn seed_sums(dir: &Path, d: Dialect) -> Vec<(String, String)> {
    db::checksums(&seeds::sql(dir, d).unwrap_or_default())
}

/// Compare the database with the files of the project in `dir`, whose seeds
/// are `seeds` (see [`seed_sums`]).
pub fn state(c: &mut Conn, dir: &Path, seeds: &[(String, String)]) -> State {
    let dialect = c.dialect();
    let applied = c.applied().unwrap_or_default();
    let files = db::sql_files(&migrations(dir, dialect))
        .into_iter()
        .map(|f| f.0);
    let mut pending: Vec<String> = files
        .filter(|n| !applied.iter().any(|a| a.0 == *n))
        .collect();
    let stuck = match draft::step(dir, dialect, &applied) {
        Ok(step) => {
            pending.splice(0..0, step.map(|s| s.name));
            None
        }
        Err(e) => Some(format!("{e:#}")),
    };
    // Seeds that are wrong are shown as such with the files.
    let loaded = c.seeded().unwrap_or_default();
    let old_seeds = loaded.iter().any(|l| !seeds.contains(l));
    let seeds = seeds
        .iter()
        .map(|f| f.0.clone())
        .filter(|n| !loaded.iter().any(|l| l.0 == *n))
        .collect();
    let indexes = c.indexes().ok();
    State {
        pending,
        stuck,
        seeds,
        old_seeds,
        indexes,
    }
}

/// Run the migrations the database does not have, each in a transaction.
pub fn apply(c: &mut Conn, dir: &Path) -> Result<()> {
    if let Some(step) = draft::step(dir, c.dialect(), &c.applied()?)? {
        c.follow(&step)?;
    }
    let applied = c.applied()?;
    for (name, text) in db::sql_files(&migrations(dir, c.dialect())) {
        if !applied.iter().any(|a| a.0 == name) {
            c.apply(&name, &text)?;
        }
    }
    Ok(())
}

/// Load the seed files that the database does not have.
pub fn load_new(c: &mut Conn, dir: &Path) -> Result<()> {
    let loaded = c.seeded()?;
    for (name, text) in seeds::sql(dir, c.dialect())? {
        if !loaded.iter().any(|l| l.0 == name) {
            c.seed(&name, &text)?;
        }
    }
    // They sign in like the people who were there.
    give_passwords(c)?;
    Ok(())
}

/// Make up `count` more rows for `table`, keep them as a seed file and load
/// it: the file's name.
pub fn add_rows(
    c: &mut Conn,
    dir: &Path,
    schema: &Schema,
    table: &str,
    count: usize,
) -> Result<String> {
    let name = more::add(dir, schema, table, count)?;
    load_new(c, dir).inspect_err(|_| {
        // Rows the database refuses are not worth keeping.
        let _ = std::fs::remove_file(dir.join("seeds").join(&name));
    })?;
    Ok(name)
}

/// Wipe, migrate and seed: the database then, and what came of it. When a
/// file fails, the old one stays in use.
pub fn reset(dir: &Path, kind: Dialect) -> (Result<Option<Conn>>, String) {
    match reset::reset(dir, kind) {
        Ok((c, filled)) => (Ok(Some(c)), format!("Started over: {}", filled.summary())),
        Err(e) => (reset::find(dir, kind), format!("Not reset: {e:#}")),
    }
}

/// Run every model's list query through the database's planner, with sample
/// caller values and no roles, so the relationship paths are the ones
/// planned; flag whole-table scans.
pub fn explain(c: &mut Conn, schema: &Schema) -> Result<Vec<Plan>> {
    let d = c.dialect();
    let none = std::collections::BTreeSet::new();
    let queries: Vec<(String, String)> = schema
        .models
        .values()
        .filter(|m| !m.join && m.access.action(proton_core::policy::Action::Read).is_some())
        .filter_map(|m| {
            let l = list::list(
                schema,
                &ListQuery {
                    model: m.name.clone(),
                    ..Default::default()
                },
                Some(&none),
                d,
            )
            .ok()?;
            let mut params = l.params.clone();
            // Atom's ids are UUIDs and its times are the database's own.
            let (id, now) = match schema.runtime {
                Runtime::Atom => (
                    Value::Text("00000000-0000-0000-0000-000000000001".into()),
                    Value::Text("2000-01-01T00:00:00Z".into()),
                ),
                Runtime::Proton => (Value::Int(1), Value::Int(0)),
            };
            params.extend([
                ("caller".to_string(), id.clone()),
                ("caller_kind".to_string(), Value::Text("user".into())),
                ("tenant".to_string(), id),
                ("now".to_string(), now),
            ]);
            Some((m.name.clone(), list::inline(&l.sql, &params, d)))
        })
        .collect();
    queries
        .into_iter()
        .map(|(model, sql)| {
            let (prefix, col, scan) = match d {
                Dialect::Sqlite => ("EXPLAIN QUERY PLAN ", 3, "SCAN "),
                Dialect::Postgres => ("EXPLAIN ", 0, "Seq Scan"),
            };
            let rows = c
                .query(&format!("{prefix}{sql}"))
                .with_context(|| model.clone())?;
            let lines: Vec<String> = rows
                .1
                .into_iter()
                .filter_map(|r| r.get(col).cloned())
                .collect();
            let scans = lines.iter().filter(|l| l.contains(scan)).cloned().collect();
            Ok(Plan {
                model,
                lines,
                scans,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()
}

/// The rows of `sql` after the first `skip`, at most `limit`, with the names
/// of the records they point at. `of` is the table they are of; without it
/// the query is a person's own, which may change the database when `allow`ed.
pub fn rows(
    c: &mut Conn,
    sql: &str,
    all: &[Table],
    of: Option<&Table>,
    (skip, limit): (usize, usize),
    allow: bool,
) -> Result<(Page, HashMap<String, Named>)> {
    let page = match of {
        Some(_) => explore::read(c, sql, skip, limit)?,
        None => explore::run(c, sql, allow, (skip, limit))?,
    };
    let names = explore::named(c, all, of, &page).unwrap_or_default();
    Ok((page, names))
}

#[cfg(test)]
mod tests {
    use super::{add_rows, apply, explain, explore, load_new, rows, Dialect, Runtime};
    use proton_core::schema::{compile_for, Source};

    #[test]
    fn the_tables_of_the_app_come_first() {
        let source = Source {
            name: "app.cedarschema".into(),
            text: "@tenant entity Shop { admin: Role };
                   entity Tag in [Shop] { shop: Shop, name: String };
                   entity Order in [Shop] { shop: Shop, customer: Human, tags: Set<Tag> };"
                .into(),
        };
        let schema = compile_for(&[source], Runtime::Atom).schema.unwrap();
        let mut c = crate::db::memory().unwrap();
        c.batch(&proton_core::sql::ddl(&schema, Dialect::Sqlite))
            .unwrap();
        let tables = explore::tables(&mut c).unwrap();
        let ours = proton_core::explore::app_tables(&schema, &tables);
        for t in ["tenants", "tag", "order", "order_tags", "human"] {
            assert!(ours.contains(t), "{t} in {ours:?}");
        }
        assert!(tables.len() > ours.len() && !ours.contains("device"));
    }

    /// What the Data tab does, from an empty database to more rows.
    #[test]
    fn a_database_is_brought_up_to_date_and_filled() {
        let dir = std::env::temp_dir().join(format!("proton-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\nentity Tag in [Shop] { shop: Shop, name: String };",
        );
        write(
            "schema/app.cedar",
            "@id(\"read\") permit (principal, action == Action::\"read\", resource is Tag);",
        );
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let file = crate::studio::data::generate(&dir, &schema, Dialect::Sqlite).unwrap();
        assert_eq!(file.as_deref(), Some("migrations/sqlite/0001_init.sql"));
        let mut c = crate::db::memory().unwrap();
        let state = |c: &mut crate::db::Conn, dir: &std::path::Path| {
            super::state(c, dir, &super::seed_sums(dir, Dialect::Sqlite))
        };
        assert_eq!(state(&mut c, &dir).pending, ["0001_init.sql"]);
        apply(&mut c, &dir).unwrap();
        let after = state(&mut c, &dir);
        assert!(
            after.pending.is_empty() && after.stuck.is_none(),
            "{after:?}"
        );
        load_new(&mut c, &dir).unwrap();
        let seed = add_rows(&mut c, &dir, &schema, "tenants", 3).unwrap();
        assert!(dir.join("seeds").join(&seed).is_file());
        assert!(state(&mut c, &dir).seeds.is_empty());
        let all = explore::tables(&mut c).unwrap();
        let read = |c: &mut _, sql: &str, allow| rows(c, sql, &all, None, (0, 10), allow);
        let (page, _) = read(&mut c, "SELECT name FROM tenants", false).unwrap();
        assert_eq!(page.rows.len(), 3);
        assert!(read(&mut c, "DELETE FROM tenants", false).is_err());
        assert_eq!(explain(&mut c, &schema).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

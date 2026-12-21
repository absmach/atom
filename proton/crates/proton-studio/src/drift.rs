//! Where the migrations no longer give the tables Cedar describes. They run in
//! a scratch database of the dialect (SQLite in memory, Postgres in the local
//! Docker container) and its catalog is read, so hand-edited migrations count
//! as they really are.

use proton_cli::db::{self, Shape};
use proton_cli::drift::{self, Finding};
use proton_core::sql::Dialect;

type ShapeResult = Result<Shape, String>;

/// Run `ddl` and each file in turn in a fresh scratch database, reading the
/// shape after each.
fn replay(
    d: Dialect,
    ddl: &str,
    files: &[(String, String)],
) -> (ShapeResult, Vec<(String, ShapeResult)>) {
    let scratch = || match d {
        Dialect::Sqlite => db::memory(),
        Dialect::Postgres => db::scratch_pg(),
    };
    let err = |e: anyhow::Error| format!("{e:#}");
    let cedar = scratch().and_then(|mut c| {
        let r = c.batch(ddl).and_then(|_| c.shape());
        c.drop_scratch();
        r
    });
    let mut steps = Vec::new();
    match scratch() {
        Err(e) => steps.extend(
            files
                .iter()
                .map(|(n, _)| (n.clone(), Err(err(anyhow::anyhow!("{e:#}"))))),
        ),
        Ok(mut c) => {
            for (name, text) in files {
                let r = c.batch(text).and_then(|_| c.shape()).map_err(err);
                let failed = r.is_err();
                steps.push((name.clone(), r));
                if failed {
                    break;
                }
            }
            c.drop_scratch();
        }
    }
    (cedar.map_err(err), steps)
}

/// How the tables that `files` give differ from those of `ddl`, each with the
/// migration that brought it in; `None` when there are no files or one of
/// them fails to run.
pub fn differences(d: Dialect, ddl: &str, files: &[(String, String)]) -> Option<Vec<Finding>> {
    let (cedar, steps) = replay(d, ddl, files);
    let steps: Option<Vec<(String, Shape)>> =
        (steps.into_iter().map(|(n, s)| Some((n, s.ok()?)))).collect();
    let steps = steps.filter(|s| !s.is_empty())?;
    Some(drift::findings(&cedar.ok()?, &steps))
}

#[cfg(test)]
mod tests {
    use super::replay;
    use proton_core::sql::{self, Dialect};

    fn check(d: Dialect) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let ddl = sql::ddl(&schema, d);
        let files = vec![
            ("0001_init.sql".to_string(), ddl.clone()),
            (
                "0002_notes.sql".to_string(),
                "ALTER TABLE task ADD COLUMN notes TEXT;".to_string(),
            ),
            (
                "0003_bad.sql".to_string(),
                "ALTER TABLE nowhere ADD COLUMN x TEXT;".to_string(),
            ),
        ];
        let (cedar, steps) = replay(d, &ddl, &files);
        let cedar = cedar.unwrap();
        assert!(cedar.iter().any(|t| t.name == "project_member"));
        assert_eq!(steps.len(), 3);
        let task = |i: usize| {
            steps[i]
                .1
                .as_ref()
                .unwrap()
                .iter()
                .find(|t| t.name == "task")
                .unwrap()
                .clone()
        };
        assert!(!task(0).columns.iter().any(|c| c.name == "notes"));
        assert!(task(1)
            .columns
            .iter()
            .any(|c| c.name == "notes" && c.nullable));
        assert_eq!(
            cedar.iter().find(|t| t.name == "task"),
            Some(&task(0)),
            "init is the generated tables"
        );
        assert!(
            steps[2].1.is_err(),
            "a failing migration stops the replay with its error"
        );
    }

    #[test]
    fn replays_sqlite_migrations_in_order() {
        check(Dialect::Sqlite);
    }

    /// Needs Docker: `cargo test -p proton-studio -- --ignored`.
    #[test]
    #[ignore]
    fn replays_postgres_migrations_in_order() {
        check(Dialect::Postgres);
    }
}

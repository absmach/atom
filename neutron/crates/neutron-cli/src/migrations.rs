//! The migration files of a project, in `migrations/<dialect>/`: numbered
//! SQL files and `schema.json`, the snapshot of what Neutron generated last
//! (see `neutron_core::migrate`).

use anyhow::{Context, Result};
use neutron_core::migrate::{self, Change, Snapshot};
use neutron_core::sql::{self, Dialect};
use neutron_core::Schema;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct File {
    pub name: String,
    pub text: String,
    /// Changed since Neutron wrote it (or not written by Neutron).
    pub edited: bool,
}

#[derive(Serialize)]
pub struct Migrations {
    pub dialect: Dialect,
    /// Relative to the project: `migrations/postgres`.
    pub dir: String,
    pub files: Vec<File>,
    /// What the next migration would contain.
    pub pending: Vec<Change>,
    /// On Atom, the `principal_info` view when it changed since the last
    /// migration (`Some(None)`: it is gone).
    #[serde(skip)]
    view_change: Option<Option<String>>,
    #[serde(skip)]
    snapshot: Snapshot,
}

fn folder(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => "migrations/postgres",
        Dialect::Sqlite => "migrations/sqlite",
    }
}

fn snapshot_path(root: &Path, d: Dialect) -> PathBuf {
    root.join(folder(d)).join("schema.json")
}

pub fn load(root: &Path, schema: &Schema, d: Dialect) -> Result<Migrations> {
    let dir = root.join(folder(d));
    let snapshot = match std::fs::read_to_string(snapshot_path(root, d)) {
        Ok(t) => serde_json::from_str(&t).context("reading migrations snapshot")?,
        Err(_) => Snapshot::new(d),
    };
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".sql"))
            .collect();
        names.sort();
        for name in names {
            let text = std::fs::read_to_string(dir.join(&name))?;
            let edited = snapshot.files.get(&name) != Some(&migrate::checksum(&text));
            files.push(File { name, text, edited });
        }
    }
    let pending = migrate::diff(&snapshot.tables, &sql::tables(schema, d), d);
    let view = sql::principal_view(schema, d);
    let view_change = (view != snapshot.principal_view).then_some(view);
    Ok(Migrations {
        dialect: d,
        dir: folder(d).into(),
        files,
        pending,
        view_change,
        snapshot,
    })
}

impl Migrations {
    /// On Atom, the `principal_info` view when the next migration remakes
    /// it: `Some(None)` when it drops it.
    pub fn view_change(&self) -> Option<Option<&str>> {
        self.view_change.as_ref().map(|v| v.as_deref())
    }

    /// Nothing waits for a migration.
    pub fn up_to_date(&self) -> bool {
        self.pending.is_empty() && self.view_change.is_none()
    }

    /// The pending changes as SQL, the view included: it is dropped first and
    /// made again last, so that table changes never trip over it.
    pub fn render(&self, title: &str) -> String {
        let mut text = migrate::render(title, &self.pending);
        if let Some(view) = &self.view_change {
            let drop = "DROP VIEW IF EXISTS \"principal_info\";\n\n";
            match text.find("\n\n") {
                Some(i) => text.insert_str(i + 2, drop),
                None => text.push_str(drop),
            }
            if let Some(v) = view {
                if !text.ends_with("\n\n") {
                    text.push('\n');
                }
                text.push_str(v);
            }
        }
        text
    }

    /// The tables as the migration files create them, if there are any.
    pub fn ddl(&self) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        Some(
            self.files
                .iter()
                .map(|f| f.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// Write the pending changes as the next migration. `None` when there
    /// is nothing to write.
    pub fn write(mut self, root: &Path, schema: &Schema, name: &str) -> Result<Option<String>> {
        if self.up_to_date() {
            return Ok(None);
        }
        let first = self.files.is_empty();
        let file = migrate::file_name(
            self.files.len() + 1,
            if first && name.is_empty() {
                "init"
            } else {
                name
            },
        );
        let title = file.trim_end_matches(".sql");
        let text = self.render(title);
        let dir = root.join(folder(self.dialect));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(&file), &text)?;
        self.snapshot.tables = sql::tables(schema, self.dialect);
        self.snapshot.principal_view = sql::principal_view(schema, self.dialect);
        self.snapshot
            .files
            .insert(file.clone(), migrate::checksum(&text));
        std::fs::write(
            snapshot_path(root, self.dialect),
            serde_json::to_string_pretty(&self.snapshot)? + "\n",
        )?;
        Ok(Some(format!("{}/{file}", folder(self.dialect))))
    }
}

/// The tables for a sandbox: from the migration files when the project has
/// them, else generated. Also says which.
pub fn tables_sql(root: &Path, schema: &Schema, d: Dialect) -> Result<(String, String)> {
    let m = load(root, schema, d)?;
    // Tested against, migrations that lag the model fail on what they lack:
    // say so instead.
    if m.ddl().is_some() && !m.up_to_date() {
        anyhow::bail!(
            "{} is behind the model ({} pending changes): write a migration first (`neutron migrate`, or Write migration in Studio's SQL view)",
            m.dir,
            m.pending.len() + usize::from(m.view_change.is_some())
        );
    }
    Ok(match m.ddl() {
        Some(ddl) => (
            ddl,
            format!("tables from {} ({} files)", m.dir, m.files.len()),
        ),
        None => (sql::ddl(schema, d), "generated tables".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(dir: &Path, extra: &str) -> Schema {
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::write(dir.join("neutron.toml"), "runtime = \"atom\"\n").unwrap();
        std::fs::write(
            dir.join("schema/app.cedarschema"),
            format!("@tenant entity Shop {{ name: String, member: Role }};\n{extra}"),
        )
        .unwrap();
        neutron_core::project::load(dir).unwrap().schema.unwrap()
    }

    #[test]
    fn on_atom_the_view_of_callers_follows_the_principal_models() {
        let dir = std::env::temp_dir().join(format!("neutron-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = project(&dir, "");
        let first = load(&dir, &s, Dialect::Postgres).unwrap().write(&dir, &s, "").unwrap().unwrap();
        let text = std::fs::read_to_string(dir.join(first)).unwrap();
        assert!(text.contains("CREATE VIEW \"principal_info\""), "{text}");
        assert!(load(&dir, &s, Dialect::Postgres).unwrap().up_to_date());

        let s = project(&dir, "@principal entity Sensor in [Shop] { serial: String };\n");
        let second = load(&dir, &s, Dialect::Postgres).unwrap().write(&dir, &s, "sensors").unwrap().unwrap();
        let text = std::fs::read_to_string(dir.join(second)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let drop = text.find("DROP VIEW IF EXISTS \"principal_info\"").expect("dropped first");
        let table = text.find("CREATE TABLE \"sensor\"").expect("the new table");
        let view = text.find("CREATE VIEW \"principal_info\"").expect("made again");
        assert!(drop < table && table < view, "{text}");
        assert!(text[view..].contains("FROM \"sensor\" t"), "{text}");
    }
}

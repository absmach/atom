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
    Ok(Migrations {
        dialect: d,
        dir: folder(d).into(),
        files,
        pending,
        snapshot,
    })
}

impl Migrations {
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
        if self.pending.is_empty() {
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
        let text = migrate::render(title, &self.pending);
        let dir = root.join(folder(self.dialect));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(&file), &text)?;
        self.snapshot.tables = sql::tables(schema, self.dialect);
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
    Ok(match m.ddl() {
        Some(ddl) => (
            ddl,
            format!("tables from {} ({} files)", m.dir, m.files.len()),
        ),
        None => (sql::ddl(schema, d), "generated tables".into()),
    })
}

//! The migration files of a project, in `migrations/<dialect>/`: numbered
//! SQL files and `schema.json`, the snapshot of what Proton generated last
//! (see `proton_core::migrate`).

use crate::draft::Draft;
use anyhow::{Context, Result};
use proton_core::migrate::{self, Change, Snapshot};
use proton_core::sql::{self, Dialect};
use proton_core::Schema;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct File {
    pub name: String,
    pub text: String,
    /// Changed since Proton wrote it (or not written by Proton).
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
    /// The last file, while it still follows the model.
    pub draft: Option<Draft>,
    #[serde(skip)]
    pub(crate) snapshot: Snapshot,
}

pub(crate) fn folder(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => "migrations/postgres",
        Dialect::Sqlite => "migrations/sqlite",
    }
}

pub(crate) fn snapshot_path(root: &Path, d: Dialect) -> PathBuf {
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
    let mut m = Migrations {
        dialect: d,
        dir: folder(d).into(),
        files,
        pending,
        view_change,
        draft: None,
        snapshot,
    };
    m.draft = m.read_draft();
    Ok(m)
}

/// `changes` as SQL, with the `principal_info` view when that changes too: it
/// is dropped first and made again last, so that table changes never trip
/// over it.
pub(crate) fn script(title: &str, changes: &[Change], view: Option<Option<&str>>) -> String {
    let mut text = migrate::render(title, changes);
    if let Some(view) = view {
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

impl Migrations {
    /// On Atom, the `principal_info` view when the next migration remakes
    /// it: `Some(None)` when it drops it.
    pub fn view_change(&self) -> Option<Option<&str>> {
        self.view_change.as_ref().map(|v| v.as_deref())
    }

    /// The first change a migration leaves for a person to make, its
    /// `-- review:` marker still there, which Atom refuses to start with:
    /// why, naming the file.
    pub fn left_to_review(&self) -> Option<String> {
        self.files.iter().find_map(|f| {
            let note = proton_core::migrate::unhandled(&f.text).first().copied()?;
            Some(format!(
                "{}/{} has a change left for you to make: {note}",
                self.dir, f.name
            ))
        })
    }

    /// Nothing waits for a migration.
    pub fn up_to_date(&self) -> bool {
        self.pending.is_empty() && self.view_change.is_none()
    }

    /// The pending changes as SQL, the view included.
    pub fn render(&self, title: &str) -> String {
        script(title, &self.pending, self.view_change())
    }

    /// The tables as the migration files create them, if there are any.
    pub fn ddl(&self) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        Some(
            self.files
                .iter()
                .map(|f| migrate::script(&f.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// Write the pending changes as the next migration. `None` when there
    /// is nothing to write.
    pub fn write(self, root: &Path, schema: &Schema, name: &str) -> Result<Option<String>> {
        Ok(self.write_files(root, schema, name, false)?.pop())
    }

    /// [`write`](Self::write), which brings an open draft up to date, and with `concurrently` the indexes on tables
    /// that exist already in a file of their own after it, built while the
    /// tables are written to (PostgreSQL only). The files written.
    pub fn write_files(
        mut self,
        root: &Path,
        schema: &Schema,
        name: &str,
        concurrently: bool,
    ) -> Result<Vec<String>> {
        if concurrently && self.dialect != Dialect::Postgres {
            anyhow::bail!("only PostgreSQL builds indexes concurrently");
        }
        if self.up_to_date() {
            return Ok(Vec::new());
        }
        if self.draft.is_some() {
            if concurrently {
                anyhow::bail!("finish the draft first: it builds its indexes with the rest");
            }
            return Ok(self.rewrite(root, schema)?.into_iter().collect());
        }
        let mut builds = Vec::new();
        if concurrently {
            (self.pending, builds) = migrate::concurrently(&self.pending);
        }
        let first = self.files.is_empty();
        let name = match (first, name) {
            (true, "") => "init",
            _ => name,
        };
        let mut number = self.files.len() + 1;
        let mut texts = Vec::new();
        if !self.up_to_date() {
            let file = migrate::file_name(number, name);
            let text = self.render(file.trim_end_matches(".sql"));
            texts.push((file, text));
            number += 1;
        }
        if !builds.is_empty() {
            let name = match texts.is_empty() {
                true if !name.is_empty() => name.to_string(),
                _ => format!("{name} indexes"),
            };
            let file = migrate::file_name(number, &name);
            let text = migrate::render_outside(file.trim_end_matches(".sql"), &builds);
            texts.push((file, text));
        }
        let dir = root.join(folder(self.dialect));
        std::fs::create_dir_all(&dir)?;
        for (file, text) in &texts {
            std::fs::write(dir.join(file), text)?;
            self.snapshot
                .files
                .insert(file.clone(), migrate::checksum(text));
        }
        self.snapshot.tables = sql::tables(schema, self.dialect);
        self.snapshot.principal_view = sql::principal_view(schema, self.dialect);
        std::fs::write(
            snapshot_path(root, self.dialect),
            serde_json::to_string_pretty(&self.snapshot)? + "\n",
        )?;
        Ok(texts
            .into_iter()
            .map(|(file, _)| format!("{}/{file}", folder(self.dialect)))
            .collect())
    }
}

/// Where SQL written by hand starts and ends in a migration file: what is
/// between them is carried into the file a squash writes.
const KEEP: &str = "-- proton: keep";
const END: &str = "-- proton: end";

/// `text` without its kept blocks, and the blocks (each with its markers).
pub(crate) fn kept(name: &str, text: &str) -> Result<(String, Vec<String>)> {
    let (mut outside, mut blocks) = (String::new(), Vec::new());
    let mut block: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let marker = line.trim();
        match &mut block {
            None if marker == KEEP => block = Some(line.to_string()),
            None => outside.push_str(line),
            Some(b) => {
                b.push_str(line);
                if marker == END {
                    blocks.extend(block.take());
                }
            }
        }
    }
    if block.is_some() {
        anyhow::bail!("{name}: `{KEEP}` without `{END}`");
    }
    Ok((outside, blocks))
}

/// Replace the migration files with one that creates the tables as they
/// stand, for when the model has settled. SQL written by hand between
/// `-- proton: keep` and `-- proton: end` is carried over, after the
/// tables; an edit elsewhere would be lost: refused unless `force`. `None`
/// when there is one file or none, and nothing pending.
pub fn squash(root: &Path, schema: &Schema, d: Dialect, force: bool) -> Result<Option<String>> {
    let m = load(root, schema, d)?;
    if m.files.len() < 2 && m.up_to_date() {
        return Ok(None);
    }
    let (mut carried, mut lost) = (Vec::new(), Vec::new());
    for f in &m.files {
        let (outside, blocks) = kept(&f.name, &f.text)?;
        carried.extend(blocks);
        // What Proton wrote, or, in a file of the project's own, nothing
        // but comments.
        let intact = match m.snapshot.files.get(&f.name) {
            Some(sum) => *sum == migrate::checksum(&outside),
            None => outside
                .lines()
                .all(|l| l.trim().is_empty() || l.trim().starts_with("--")),
        };
        if !intact {
            lost.push(f.name.as_str());
        }
    }
    if !lost.is_empty() && !force {
        anyhow::bail!(
            "changed by hand: {}; squashing writes the tables from the model and loses those edits: put what must stay between `{KEEP}` and `{END}`, or squash with --force",
            lost.join(", ")
        );
    }
    let dir = root.join(folder(d));
    for f in &m.files {
        std::fs::remove_file(dir.join(&f.name))?;
    }
    let _ = std::fs::remove_file(snapshot_path(root, d));
    let file = load(root, schema, d)?.write(root, schema, "init")?;
    if let (Some(file), false) = (&file, carried.is_empty()) {
        let path = root.join(file);
        let mut text = std::fs::read_to_string(&path)?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&carried.concat());
        std::fs::write(&path, text)?;
    }
    Ok(file)
}

/// The tables for a sandbox: from the migration files when the project has
/// them, else generated. Also says which.
pub fn tables_sql(root: &Path, schema: &Schema, d: Dialect) -> Result<(String, String)> {
    let m = load(root, schema, d)?;
    // Tested against, migrations that lag the model fail on what they lack:
    // say so instead.
    if m.ddl().is_some() && !m.up_to_date() {
        anyhow::bail!(
            "{} is behind the model ({} pending changes): write a migration first (`proton migrate`, or Write migration in Studio's SQL view)",
            m.dir,
            m.pending.len() + usize::from(m.view_change.is_some())
        );
    }
    // The runtime's own tables are not migrated; a sandbox has them anyway.
    Ok(match m.ddl() {
        Some(ddl) => (
            ddl + &sql::external_ddl(schema, d),
            format!("tables from {} ({} files)", m.dir, m.files.len()),
        ),
        None => (sql::ddl(schema, d), "generated tables".into()),
    })
}

/// The tables that `sql` makes, changes or drops, each once.
pub fn tables_in(sql: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in sql.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let is = |w: &str| words.iter().position(|x| x.eq_ignore_ascii_case(w));
        let at = match (is("TABLE"), is("INDEX")) {
            _ if line.starts_with("--") || line.starts_with(' ') => None,
            (Some(1), _) => Some(2),
            (_, Some(1 | 2)) => is("ON").map(|i| i + 1),
            _ => None,
        };
        let Some(at) = at else { continue };
        let skip =
            |w: &&&str| !["IF", "NOT", "EXISTS", "ONLY"].contains(&w.to_uppercase().as_str());
        let Some(name) = words[at..].iter().find(skip) else {
            continue;
        };
        let name = name.split('(').next().unwrap_or(name);
        let name = name.trim_matches(['"', ';', ',']).to_string();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_names_the_tables_it_touches() {
        let sql = "-- CREATE TABLE no\nCREATE TABLE \"order\" (\n  \"on\" TEXT\n);\n\
                   CREATE UNIQUE INDEX \"a_ix\" ON \"item\" (\"x\");\nDROP INDEX \"b_ix\";\n\
                   ALTER TABLE \"order\" ADD COLUMN y TEXT;\ncreate table if not exists tag(id INT);\n\
                   DROP TABLE old;\nCREATE VIEW v AS SELECT 1;";
        assert_eq!(tables_in(sql), ["order", "item", "tag", "old"]);
    }

    fn project(dir: &Path, extra: &str) -> Schema {
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::write(dir.join("proton.toml"), "runtime = \"atom\"\n").unwrap();
        std::fs::write(
            dir.join("schema/app.cedarschema"),
            format!("@tenant entity Shop {{ name: String, admin: Role, member: Role }};\n{extra}"),
        )
        .unwrap();
        proton_core::project::load(dir).unwrap().schema.unwrap()
    }

    #[test]
    fn squashing_keeps_what_is_marked_to_keep() {
        let dir = std::env::temp_dir().join(format!("proton-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = project(&dir, "");
        load(&dir, &s, Dialect::Sqlite)
            .unwrap()
            .write(&dir, &s, "")
            .unwrap();
        let s = project(
            &dir,
            "entity Note in [Shop] { shop: Shop, title: String };\n",
        );
        load(&dir, &s, Dialect::Sqlite)
            .unwrap()
            .write(&dir, &s, "notes")
            .unwrap();
        let folder = dir.join("migrations/sqlite");
        let second = folder.join(&load(&dir, &s, Dialect::Sqlite).unwrap().files[1].name);
        let trigger = "-- proton: keep\nCREATE TRIGGER note_title AFTER INSERT ON note BEGIN SELECT 1; END;\n-- proton: end\n";
        let text = std::fs::read_to_string(&second).unwrap();
        std::fs::write(&second, format!("{text}{trigger}")).unwrap();
        // A file of the project's own, all kept.
        let index = "-- my index\n-- proton: keep\nCREATE INDEX note_title_lower ON note (lower(title));\n-- proton: end\n";
        std::fs::write(folder.join("0003_mine.sql"), index).unwrap();
        // An unclosed block is refused, before anything changes.
        std::fs::write(folder.join("0004_open.sql"), "-- proton: keep\nSELECT 1;\n").unwrap();
        let e = squash(&dir, &s, Dialect::Sqlite, false)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("0004_open.sql: `-- proton: keep` without `-- proton: end`"),
            "{e}"
        );
        std::fs::remove_file(folder.join("0004_open.sql")).unwrap();

        squash(&dir, &s, Dialect::Sqlite, false).unwrap();
        let m = load(&dir, &s, Dialect::Sqlite).unwrap();
        assert_eq!(m.files.len(), 1);
        let init = &m.files[0].text;
        assert!(
            init.contains(trigger) && init.contains("CREATE INDEX note_title_lower"),
            "{init}"
        );
        // The kept SQL runs on the tables it follows.
        let (ddl, _) = tables_sql(&dir, &s, Dialect::Sqlite).unwrap();
        crate::sandbox::Sandbox::with_tables(&ddl).unwrap();
        // Squashed again, it stays: what is kept is no loss.
        let s = project(
            &dir,
            "entity Note in [Shop] { shop: Shop, title: String, body?: String };\n",
        );
        load(&dir, &s, Dialect::Sqlite)
            .unwrap()
            .write(&dir, &s, "body")
            .unwrap();
        squash(&dir, &s, Dialect::Sqlite, false).unwrap();
        let init = &load(&dir, &s, Dialect::Sqlite).unwrap().files[0].text;
        assert_eq!(
            init.matches("CREATE TRIGGER note_title").count(),
            1,
            "{init}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn squashing_leaves_one_file_that_makes_the_same_tables() {
        let dir = std::env::temp_dir().join(format!("proton-squash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = project(&dir, "");
        load(&dir, &s, Dialect::Sqlite)
            .unwrap()
            .write(&dir, &s, "")
            .unwrap();
        let s = project(
            &dir,
            "@principal entity Sensor in [Shop] { serial: String };\n",
        );
        load(&dir, &s, Dialect::Sqlite)
            .unwrap()
            .write(&dir, &s, "sensors")
            .unwrap();
        assert_eq!(load(&dir, &s, Dialect::Sqlite).unwrap().files.len(), 2);

        // A file changed by hand would lose its edits.
        let second = dir
            .join("migrations/sqlite")
            .join(&load(&dir, &s, Dialect::Sqlite).unwrap().files[1].name);
        let text = std::fs::read_to_string(&second).unwrap();
        std::fs::write(&second, format!("{text}\n-- mine\n")).unwrap();
        assert!(squash(&dir, &s, Dialect::Sqlite, false)
            .unwrap_err()
            .to_string()
            .contains("changed by hand"));

        assert_eq!(
            squash(&dir, &s, Dialect::Sqlite, true).unwrap().as_deref(),
            Some("migrations/sqlite/0001_init.sql")
        );
        let m = load(&dir, &s, Dialect::Sqlite).unwrap();
        assert_eq!(
            m.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["0001_init.sql"]
        );
        assert!(m.up_to_date() && !m.files[0].edited);
        assert!(
            m.files[0].text.contains("CREATE TABLE \"sensor\""),
            "{}",
            m.files[0].text
        );
        assert_eq!(
            squash(&dir, &s, Dialect::Sqlite, false).unwrap(),
            None,
            "one file: nothing to squash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_indexes_are_written_after_the_rest() {
        let dir = std::env::temp_dir().join(format!("proton-concurrent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let item = |ix: &str, extra: &str| {
            format!("{ix} entity Item in [Shop] {{ shop: Shop, name: String{extra} }};\n")
        };
        let write = |s: &Schema, name: &str, d| {
            let m = load(&dir, s, d).unwrap();
            m.write_files(&dir, s, name, true)
        };
        let s = project(&dir, &item("", ""));
        assert_eq!(
            write(&s, "", Dialect::Postgres).unwrap(),
            ["migrations/postgres/0001_init.sql"]
        );
        let s = project(&dir, &item("@indexes(\"name\")", ", note?: String"));
        assert_eq!(
            write(&s, "notes", Dialect::Postgres).unwrap(),
            [
                "migrations/postgres/0002_notes.sql",
                "migrations/postgres/0003_notes_indexes.sql"
            ]
        );
        let s = project(&dir, &item("@indexes(\"name; note\")", ", note?: String"));
        assert_eq!(
            write(&s, "by note", Dialect::Postgres).unwrap(),
            ["migrations/postgres/0004_by_note.sql"]
        );
        let m = load(&dir, &s, Dialect::Postgres).unwrap();
        assert!(m.up_to_date() && m.files.iter().all(|f| !f.edited));
        assert!(m.files[3].text.contains("CREATE INDEX CONCURRENTLY"));
        assert!(!m.ddl().unwrap().contains("CONCURRENTLY"));
        assert!(write(&s, "", Dialect::Sqlite).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn on_atom_the_view_of_callers_follows_the_principal_models() {
        let dir = std::env::temp_dir().join(format!("proton-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = project(&dir, "");
        let first = load(&dir, &s, Dialect::Postgres)
            .unwrap()
            .write(&dir, &s, "")
            .unwrap()
            .unwrap();
        let text = std::fs::read_to_string(dir.join(first)).unwrap();
        assert!(text.contains("CREATE VIEW \"principal_info\""), "{text}");
        assert!(load(&dir, &s, Dialect::Postgres).unwrap().up_to_date());

        let s = project(
            &dir,
            "@principal entity Sensor in [Shop] { serial: String };\n",
        );
        let second = load(&dir, &s, Dialect::Postgres)
            .unwrap()
            .write(&dir, &s, "sensors")
            .unwrap()
            .unwrap();
        let text = std::fs::read_to_string(dir.join(second)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let drop = text
            .find("DROP VIEW IF EXISTS \"principal_info\"")
            .expect("dropped first");
        let table = text.find("CREATE TABLE \"sensor\"").expect("the new table");
        let view = text
            .find("CREATE VIEW \"principal_info\"")
            .expect("made again");
        assert!(drop < table && table < view, "{text}");
        assert!(text[view..].contains("FROM \"sensor\" t"), "{text}");
    }
}

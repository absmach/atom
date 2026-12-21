//! A draft: the last migration while the model still changes. It is a file
//! like any other, written anew from the tables before it at each change of
//! the model, until someone finishes or discards it. The snapshot
//! (`schema.json`) says which file it is.

use crate::migrations::{folder, kept, load, script, snapshot_path, Migrations};
use anyhow::{bail, ensure, Context, Result};
use proton_core::migrate::{self, Before, Change};
use proton_core::sql::{self, Dialect};
use proton_core::Schema;
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Serialize)]
pub struct Draft {
    pub file: String,
    /// What it changes.
    pub changes: Vec<Change>,
    /// Changed by hand outside a `-- proton: keep` block, so it no longer
    /// follows the model: writing it anew would lose that.
    pub by_hand: bool,
}

impl Migrations {
    pub(crate) fn read_draft(&self) -> Option<Draft> {
        let before = self.snapshot.draft.as_ref()?;
        let text = self.files.iter().find(|f| f.name == before.file);
        let written = self.snapshot.files.get(&before.file);
        let by_hand = text.is_some_and(|f| match kept(&f.name, &f.text) {
            Ok((outside, _)) => written != Some(&migrate::checksum(&outside)),
            Err(_) => true,
        });
        Some(Draft {
            file: before.file.clone(),
            changes: migrate::diff(&before.tables, &self.snapshot.tables, self.dialect),
            by_hand,
        })
    }

    fn save(&self, root: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.snapshot)? + "\n";
        Ok(std::fs::write(snapshot_path(root, self.dialect), text)?)
    }

    /// Write the pending changes as a draft, or bring the open one up to
    /// date. The file, unless there is nothing to write.
    pub fn draft(self, root: &Path, schema: &Schema, name: &str) -> Result<Option<String>> {
        if self.draft.is_some() || self.up_to_date() {
            return self.write(root, schema, name);
        }
        let d = self.dialect;
        let (tables, view) = (
            self.snapshot.tables.clone(),
            self.snapshot.principal_view.clone(),
        );
        let written = self.write(root, schema, name)?;
        let mut m = load(root, schema, d)?;
        let last = m.files.last().context("the draft was not written")?;
        m.snapshot.draft = Some(Before {
            file: last.name.clone(),
            tables,
            principal_view: view,
        });
        m.save(root)?;
        Ok(written)
    }

    /// Write the open draft anew, from the tables before it to the model's.
    pub(crate) fn rewrite(mut self, root: &Path, schema: &Schema) -> Result<Option<String>> {
        let (Some(draft), Some(before)) = (&self.draft, &self.snapshot.draft) else {
            bail!("there is no draft");
        };
        let file = draft.file.clone();
        ensure!(
            !draft.by_hand,
            "{file} is a draft changed by hand: finish it, and the change goes in the next migration; \
             or put your SQL between `-- proton: keep` and `-- proton: end`"
        );
        let text = self.files.iter().find(|f| f.name == file);
        let blocks = match text {
            Some(f) => kept(&f.name, &f.text)?.1.concat(),
            None => String::new(),
        };
        let tables = sql::tables(schema, self.dialect);
        let view = sql::principal_view(schema, self.dialect);
        let text = script(
            file.trim_end_matches(".sql"),
            &migrate::diff(&before.tables, &tables, self.dialect),
            (view != before.principal_view).then_some(view.as_deref()),
        );
        self.snapshot.tables = tables;
        self.snapshot.principal_view = view;
        self.snapshot
            .files
            .insert(file.clone(), migrate::checksum(&text));
        let text = text + &blocks;
        let file = format!("{}/{file}", folder(self.dialect));
        std::fs::write(root.join(&file), text)?;
        self.save(root)?;
        Ok(Some(file))
    }
}

/// Bring the open draft, if there is one, up to date with the model. One
/// changed by hand stays as it is. The file, when it was written.
pub fn follow(root: &Path, schema: &Schema, d: Dialect) -> Result<Option<String>> {
    // Studio and the app it runs both do, at the same change.
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock();
    let m = load(root, schema, d)?;
    match &m.draft {
        Some(draft) if !draft.by_hand && !m.up_to_date() => m.rewrite(root, schema),
        _ => Ok(None),
    }
}

/// Make the draft a migration like the others: later changes go in the next.
pub fn finish(root: &Path, schema: &Schema, d: Dialect) -> Result<String> {
    let mut m = load(root, schema, d)?;
    let draft = m.draft.take().context("there is no draft to finish")?;
    let view = |s: &migrate::Snapshot| s.draft.as_ref().map(|b| b.principal_view.clone());
    ensure!(
        draft.by_hand
            || !draft.changes.is_empty()
            || view(&m.snapshot) != Some(m.snapshot.principal_view.clone()),
        "{} changes nothing: discard it",
        draft.file
    );
    m.snapshot.draft = None;
    m.save(root)?;
    Ok(format!("{}/{}", folder(d), draft.file))
}

/// Remove the draft; the model keeps its changes, which wait for a migration
/// again. One with SQL written by hand goes only with `force`.
pub fn discard(root: &Path, schema: &Schema, d: Dialect, force: bool) -> Result<String> {
    let mut m = load(root, schema, d)?;
    let draft = m.draft.take().context("there is no draft to discard")?;
    let path = root.join(folder(d)).join(&draft.file);
    let edited = m.files.iter().any(|f| f.name == draft.file && f.edited);
    ensure!(
        force || !edited,
        "{} has SQL written by hand, which would be lost: discard it with force",
        draft.file
    );
    let before = m.snapshot.draft.take().context("no draft")?;
    m.snapshot.files.remove(&draft.file);
    m.snapshot.tables = before.tables;
    m.snapshot.principal_view = before.principal_view;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    match m.snapshot.files.is_empty() {
        true => std::fs::remove_file(snapshot_path(root, d))?,
        false => m.save(root)?,
    }
    Ok(format!("{}/{}", folder(d), draft.file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A project with `item`'s fields as `fields` has them.
    fn project(dir: &Path, fields: &str) -> Schema {
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::write(dir.join("proton.toml"), "runtime = \"atom\"\n").unwrap();
        let schema = format!(
            "@tenant entity Shop {{ name: String, admin: Role, member: Role }};
             entity Item in [Shop] {{ shop: Shop{fields} }};"
        );
        std::fs::write(dir.join("schema/app.cedarschema"), schema).unwrap();
        proton_core::project::load(dir).unwrap().schema.unwrap()
    }

    fn folder_for(test: &str, d: Dialect) -> PathBuf {
        let name = format!("proton-draft-{test}-{d:?}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn names(m: &Migrations) -> Vec<&str> {
        m.files.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn a_draft_follows_the_model_until_it_is_finished() {
        let d = Dialect::Sqlite;
        let dir = folder_for("model", d);
        let at = |s: &Schema| load(&dir, s, d).unwrap();
        let s = project(&dir, "");
        at(&s).write(&dir, &s, "").unwrap();
        assert!(finish(&dir, &s, d).is_err());

        let s = project(&dir, ", note?: String");
        let file = "migrations/sqlite/0002_notes.sql";
        let wrote = at(&s).draft(&dir, &s, "notes").unwrap();
        assert_eq!(wrote.as_deref(), Some(file));
        // One file, with what the model has now and nothing it gave up.
        let s = project(&dir, ", size?: Long, color?: String");
        assert_eq!(follow(&dir, &s, d).unwrap().as_deref(), Some(file));
        assert_eq!(follow(&dir, &s, d).unwrap(), None);
        let m = at(&s);
        assert!(m.up_to_date() && !m.files[1].edited);
        assert_eq!(names(&m), ["0001_init.sql", "0002_notes.sql"]);
        let text = &m.files[1].text;
        assert!(text.contains("\"size\"") && text.contains("\"color\""));
        assert!(!text.contains("\"note\""), "{text}");
        assert_eq!(m.draft.unwrap().changes.len(), 2);

        // Finished, it stays; the next change starts another file.
        assert_eq!(finish(&dir, &s, d).unwrap(), file);
        let s = project(&dir, ", size?: Long");
        assert_eq!(follow(&dir, &s, d).unwrap(), None);
        at(&s).draft(&dir, &s, "less").unwrap();
        assert_eq!(
            names(&at(&s)),
            ["0001_init.sql", "0002_notes.sql", "0003_less.sql"]
        );
        // Discarded, its changes wait again.
        discard(&dir, &s, d, false).unwrap();
        let m = at(&s);
        assert_eq!((m.files.len(), m.pending.len()), (2, 1));
        assert!(m.draft.is_none());

        // The first migration may be one too.
        std::fs::remove_dir_all(&dir).unwrap();
        let s = project(&dir, "");
        at(&s).draft(&dir, &s, "").unwrap();
        discard(&dir, &s, d, false).unwrap();
        assert!(!snapshot_path(&dir, d).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sql_written_by_hand_is_never_lost() {
        let d = Dialect::Sqlite;
        let dir = folder_for("hand", d);
        let s = project(&dir, "");
        load(&dir, &s, d).unwrap().draft(&dir, &s, "").unwrap();
        let path = dir.join("migrations/sqlite/0001_init.sql");
        let add = |text: &str| {
            let now = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, now + text).unwrap();
        };
        let mine = "-- proton: keep\nCREATE INDEX mine ON item (shop_id);\n-- proton: end\n";
        add(mine);
        let s = project(&dir, ", note?: String");
        follow(&dir, &s, d).unwrap().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"note\"") && text.ends_with(mine), "{text}");
        assert!(discard(&dir, &s, d, false).is_err());

        // Outside such a block it is the person's file from then on.
        add("CREATE INDEX other ON item (note);\n");
        let s = project(&dir, ", note?: String, size?: Long");
        assert_eq!(follow(&dir, &s, d).unwrap(), None);
        let m = load(&dir, &s, d).unwrap();
        assert!(m.draft.as_ref().unwrap().by_hand && !m.up_to_date());
        let e = m.write(&dir, &s, "").unwrap_err().to_string();
        assert!(e.contains("finish it"), "{e}");
        finish(&dir, &s, d).unwrap();
        load(&dir, &s, d).unwrap().write(&dir, &s, "size").unwrap();
        assert_eq!(load(&dir, &s, d).unwrap().files.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

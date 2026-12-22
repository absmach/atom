//! Changes made on the canvas, written where the element is: its text and
//! its classes. The page works them out, with `packages/canvas/src/source.js`
//! and a parser of the source, from the file as it read it; here they are
//! written only while the file is still that, and each can be undone while
//! the file is as it left it.

use crate::kept::{self, Stale};
use anyhow::{ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DONE: &str = ".proton/canvas/edits.json";
/// How many are kept to undo.
const KEPT: usize = 50;

#[derive(Debug, Default, Deserialize)]
pub struct Change {
    /// The mark: `src/…:line:column`, under `ui/`.
    pub at: String,
    /// The file as the change was worked out from.
    pub before: String,
    pub after: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Done {
    file: String,
    before: String,
    after: String,
}

/// The file a mark names, which must be the UI's own source.
fn file(dir: &Path, at: &str) -> Result<(String, PathBuf)> {
    let (rest, _) = at.rsplit_once(':').context("the mark names no place")?;
    let (file, _) = rest.rsplit_once(':').context("the mark names no place")?;
    let root = dir.join("ui").canonicalize()?;
    let path = root.join(file).canonicalize().context("the file is gone")?;
    ensure!(
        path.starts_with(&root) && !path.components().any(|c| c.as_os_str() == "node_modules"),
        "the mark is not of the UI's source"
    );
    Ok((format!("ui/{file}"), path))
}

/// The file a mark names, and what it says.
pub fn source(dir: &Path, at: &str) -> Result<(String, String)> {
    let (name, path) = file(dir, at)?;
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {name}"))?;
    Ok((name, text))
}

/// Write the change, while the file is as it was worked out from: the file
/// it went to.
pub fn write(dir: &Path, c: &Change) -> Result<String> {
    let (name, path) = file(dir, &c.at)?;
    kept::update(&dir.join(DONE), |done: &mut Vec<Done>| {
        let now = std::fs::read_to_string(&path).with_context(|| format!("reading {name}"))?;
        if now != c.before {
            return Err(Stale(format!("{name} changed since the page read it: try again")).into());
        }
        if c.after == c.before {
            return Ok(name.clone());
        }
        kept::replace(&path, c.after.as_bytes())?;
        done.push(Done {
            file: name.clone(),
            before: c.before.clone(),
            after: c.after.clone(),
        });
        let skip = done.len().saturating_sub(KEPT);
        done.drain(..skip);
        Ok(name.clone())
    })
}

/// Undo the last change: the file it went to.
pub fn undo(dir: &Path) -> Result<String> {
    kept::update(&dir.join(DONE), |done: &mut Vec<Done>| {
        let last = done.last().context("there is nothing to undo")?;
        let path = dir.join(&last.file);
        let now = std::fs::read_to_string(&path).context("the file is gone")?;
        if now != last.after {
            let why = format!(
                "{} changed since: undo it there, or with the agent's own undo",
                last.file
            );
            return Err(Stale(why).into());
        }
        kept::replace(&path, last.before.as_bytes())?;
        let last = done.pop().context("there is nothing to undo")?;
        Ok(last.file)
    })
}

/// How many can be undone.
pub fn undoable(dir: &Path) -> usize {
    kept::load::<Vec<Done>>(&dir.join(DONE)).map_or(0, |d| d.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn stale(r: Result<String>) -> bool {
        r.is_err_and(|e| e.downcast_ref::<Stale>().is_some())
    }

    #[test]
    fn a_change_is_written_while_the_file_is_as_read_and_undone_while_as_left() {
        let dir = std::env::temp_dir().join(format!("proton-edit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("ui/src")).unwrap();
        fs::create_dir_all(dir.join("ui/node_modules/x")).unwrap();
        fs::write(dir.join("ui/src/a.tsx"), "one").unwrap();
        fs::write(dir.join("ui/node_modules/x/b.tsx"), "theirs").unwrap();
        fs::write(dir.join("outside.tsx"), "mine").unwrap();
        let at = "src/a.tsx:1:0";
        let change = |before: &str, after: &str| Change {
            at: at.into(),
            before: before.into(),
            after: after.into(),
        };

        assert_eq!(
            source(&dir, at).unwrap(),
            ("ui/src/a.tsx".into(), "one".into())
        );
        assert!(
            stale(write(&dir, &change("zero", "two"))),
            "read before a change"
        );
        assert_eq!(fs::read_to_string(dir.join("ui/src/a.tsx")).unwrap(), "one");
        assert_eq!(undoable(&dir), 0);
        assert_eq!(write(&dir, &change("one", "two")).unwrap(), "ui/src/a.tsx");
        write(&dir, &change("two", "three")).unwrap();
        assert_eq!(undoable(&dir), 2);

        fs::write(dir.join("ui/src/a.tsx"), "mine").unwrap();
        assert!(stale(undo(&dir)), "it would lose mine");
        assert_eq!(undoable(&dir), 2);
        fs::write(dir.join("ui/src/a.tsx"), "three").unwrap();
        undo(&dir).unwrap();
        undo(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join("ui/src/a.tsx")).unwrap(), "one");
        assert!(undo(&dir).is_err(), "nothing is left to undo");

        for elsewhere in [
            "../outside.tsx:1:0",
            "node_modules/x/b.tsx:1:0",
            "/etc/passwd:1:0",
        ] {
            assert!(source(&dir, elsewhere).is_err(), "{elsewhere}");
            let c = Change {
                at: elsewhere.into(),
                ..change("mine", "x")
            };
            assert!(write(&dir, &c).is_err(), "{elsewhere}");
        }
        assert_eq!(fs::read_to_string(dir.join("outside.tsx")).unwrap(), "mine");
        fs::remove_dir_all(&dir).unwrap();
    }
}

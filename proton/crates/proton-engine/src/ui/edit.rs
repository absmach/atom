//! Changes made on the canvas, written where the element is: its text and
//! its classes. The page works them out, with `packages/canvas/src/jsx/edit.js`
//! and a parser of the source, from the file as it read it; here they are
//! written only while the file is still that, several at a time where a page
//! kept them for a while, and each can be undone while the file is as it left
//! it.

use crate::kept::{self, Stale};
use anyhow::{ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DONE: &str = ".proton/canvas/edits.json";
/// What was undone, to do again: until another change is made.
const UNDONE: &str = ".proton/canvas/undone.json";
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

/// Write the changes, each worked out from what the ones before it left, while
/// the files are as the first ones had them: all or none, each file once, and
/// each change a step to undo. The file that the last one went to.
pub fn write(dir: &Path, changes: &[Change]) -> Result<String> {
    let to = changes
        .iter()
        .map(|c| file(dir, &c.at))
        .collect::<Result<Vec<_>>>()?;
    let (last, _) = to.last().context("there is nothing to write")?;
    lists(dir, |done, undone| {
        let mut says: Vec<(&Path, &str)> = Vec::new();
        let mut made = Vec::new();
        for (c, (name, path)) in changes.iter().zip(&to) {
            let known = says.iter().position(|(p, _)| p == path);
            let same = match known {
                Some(i) => says[i].1 == c.before,
                None => {
                    std::fs::read_to_string(path).with_context(|| format!("reading {name}"))?
                        == c.before
                }
            };
            if !same {
                let why = format!("{name} changed since the page read it: try again");
                return Err(Stale(why).into());
            }
            if c.after == c.before {
                continue;
            }
            match known {
                Some(i) => says[i].1 = &c.after,
                None => says.push((path, &c.after)),
            }
            made.push(Done {
                file: name.clone(),
                before: c.before.clone(),
                after: c.after.clone(),
            });
        }
        if made.is_empty() {
            return Ok(last.clone());
        }
        for (path, text) in says {
            kept::replace(path, text.as_bytes())?;
        }
        done.append(&mut made);
        let skip = done.len().saturating_sub(KEPT);
        done.drain(..skip);
        // What was undone does not follow from these.
        undone.clear();
        Ok(last.clone())
    })
}

/// Undo the last change: the file it went to.
pub fn undo(dir: &Path) -> Result<String> {
    lists(dir, |done, undone| {
        let last = done.pop().context("there is nothing to undo")?;
        put(dir, &last, &last.after, &last.before)?;
        let file = last.file.clone();
        undone.push(last);
        Ok(file)
    })
}

/// Do again what was last undone: the file it went to.
pub fn redo(dir: &Path) -> Result<String> {
    lists(dir, |done, undone| {
        let last = undone.pop().context("there is nothing to do again")?;
        put(dir, &last, &last.before, &last.after)?;
        let file = last.file.clone();
        done.push(last);
        Ok(file)
    })
}

/// Change what was done and undone, held in this order by all who do. Neither
/// is written when `change` fails.
fn lists<R>(
    dir: &Path,
    change: impl FnOnce(&mut Vec<Done>, &mut Vec<Done>) -> Result<R>,
) -> Result<R> {
    kept::update(&dir.join(DONE), |done| {
        kept::update(&dir.join(UNDONE), |undone| change(done, undone))
    })
}

/// Have the file of a change say `to`, while it says `from`.
fn put(dir: &Path, c: &Done, from: &str, to: &str) -> Result<()> {
    let path = dir.join(&c.file);
    let now = std::fs::read_to_string(&path).context("the file is gone")?;
    if now != from {
        let why = format!(
            "{} changed since: change it there, or with the agent's own undo",
            c.file
        );
        return Err(Stale(why).into());
    }
    kept::replace(&path, to.as_bytes())
}

/// How many can be undone, and done again.
pub fn steps(dir: &Path) -> (usize, usize) {
    let of = |list| kept::load::<Vec<Done>>(&dir.join(list)).map_or(0, |d| d.len());
    (of(DONE), of(UNDONE))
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

        let write_all = |changes: &[Change]| super::write(&dir, changes);
        let write = |_: &PathBuf, change: &Change| write_all(std::slice::from_ref(change));

        assert_eq!(
            source(&dir, at).unwrap(),
            ("ui/src/a.tsx".into(), "one".into())
        );
        assert!(
            stale(write(&dir, &change("zero", "two"))),
            "read before a change"
        );
        assert_eq!(fs::read_to_string(dir.join("ui/src/a.tsx")).unwrap(), "one");
        assert_eq!(steps(&dir), (0, 0));
        assert_eq!(write(&dir, &change("one", "two")).unwrap(), "ui/src/a.tsx");
        write(&dir, &change("two", "three")).unwrap();
        assert_eq!(steps(&dir), (2, 0));

        fs::write(dir.join("ui/src/a.tsx"), "mine").unwrap();
        assert!(stale(undo(&dir)), "it would lose mine");
        assert_eq!(steps(&dir), (2, 0));
        fs::write(dir.join("ui/src/a.tsx"), "three").unwrap();
        undo(&dir).unwrap();
        undo(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join("ui/src/a.tsx")).unwrap(), "one");
        assert!(undo(&dir).is_err(), "nothing is left to undo");

        // What was undone is done again, in order, until something else is.
        let says = || fs::read_to_string(dir.join("ui/src/a.tsx")).unwrap();
        redo(&dir).unwrap();
        assert_eq!((says().as_str(), steps(&dir)), ("two", (1, 1)));
        fs::write(dir.join("ui/src/a.tsx"), "mine").unwrap();
        assert!(stale(redo(&dir)), "it would lose mine");
        fs::write(dir.join("ui/src/a.tsx"), "two").unwrap();
        redo(&dir).unwrap();
        assert_eq!((says().as_str(), steps(&dir)), ("three", (2, 0)));
        undo(&dir).unwrap();
        write(&dir, &change("two", "four")).unwrap();
        assert_eq!(steps(&dir), (2, 0));
        assert!(redo(&dir).is_err(), "it followed from what is gone");
        undo(&dir).unwrap();
        undo(&dir).unwrap();

        // Several at once: each is a step, of its own file.
        fs::write(dir.join("ui/src/b.tsx"), "uno").unwrap();
        let of = |file: &str, before: &str, after: &str| Change {
            at: format!("src/{file}.tsx:1:0"),
            ..change(before, after)
        };
        let both =
            || ["a", "b"].map(|f| fs::read_to_string(dir.join(format!("ui/src/{f}.tsx"))).unwrap());
        let last = write_all(&[
            of("a", "one", "two"),
            of("b", "uno", "due"),
            of("a", "two", "three"),
        ]);
        assert_eq!(last.unwrap(), "ui/src/a.tsx");
        assert_eq!(
            (both(), steps(&dir)),
            (["three", "due"].map(String::from), (3, 0))
        );
        undo(&dir).unwrap();
        assert_eq!(both(), ["two", "due"]);
        undo(&dir).unwrap();
        undo(&dir).unwrap();
        assert_eq!(both(), ["one", "uno"]);
        assert!(stale(write_all(&[
            of("b", "uno", "due"),
            of("a", "zero", "two")
        ])));
        assert!(stale(write_all(&[
            of("b", "uno", "due"),
            of("b", "uno", "tre")
        ])));
        assert_eq!(
            (both(), steps(&dir).0),
            (["one", "uno"].map(String::from), 0)
        );
        assert!(write_all(&[]).is_err());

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

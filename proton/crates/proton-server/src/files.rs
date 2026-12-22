//! The project's own files, and none but them.

use anyhow::{bail, ensure, Context as _, Result};
use proton_engine::kept::{self, Stale};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// The kinds of file a project is made of.
const KINDS: [&str; 5] = ["cedarschema", "cedar", "toml", "sql", "md"];

/// Where `name` is in the project `dir`, itself without links: a file of a
/// project's kind that no link leads out of it.
fn within(dir: &Path, name: &str) -> Result<PathBuf> {
    let rel = Path::new(name);
    let plain = |c: Component| match c {
        // Neither `..`, nor git's or an agent's settings.
        Component::Normal(c) => !c.to_string_lossy().starts_with('.'),
        _ => false,
    };
    ensure!(
        !name.is_empty() && rel.components().all(plain),
        "`{name}` is not a file of the project"
    );
    let kind = rel.extension().and_then(|e| e.to_str()).unwrap_or("");
    ensure!(
        KINDS.contains(&kind),
        "a project's files are .{}",
        KINDS.join(", .")
    );
    let path = dir.join(rel);
    // What is there already of the way must not lead out.
    let mut there = path.as_path();
    while there.symlink_metadata().is_err() {
        there = there.parent().context("no folder")?;
    }
    let real = there
        .canonicalize()
        .with_context(|| format!("`{name}` leads nowhere"))?;
    if !real.starts_with(dir) {
        bail!("`{name}` leads out of the project");
    }
    Ok(path)
}

pub fn read(dir: &Path, name: &str) -> Result<String> {
    std::fs::read_to_string(within(dir, name)?).with_context(|| format!("reading {name}"))
}

/// Write `name` whole, while it says `was`, or is not there when `was` is
/// none: what changed it meanwhile is not lost.
pub fn write(dir: &Path, name: &str, text: &str, was: Option<&str>) -> Result<()> {
    let path = within(dir, name)?;
    // One writer at a time, so that what was compared is what is replaced.
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let now = match std::fs::read_to_string(&path) {
        Ok(now) => Some(now),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("reading {name}")),
    };
    if now.as_deref() != was {
        let why = match now {
            Some(_) => format!("{name} changed meanwhile: read it again"),
            None => format!("{name} is gone meanwhile"),
        };
        return Err(Stale(why).into());
    }
    kept::replace(&path, text.as_bytes()).with_context(|| format!("writing {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_written_only_while_it_says_what_was_read() {
        let dir = std::env::temp_dir().join(format!("proton-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let stale = |r: Result<()>| r.is_err_and(|e| e.downcast_ref::<Stale>().is_some());

        write(&dir, "schema/a.cedar", "one", None).unwrap();
        assert!(
            stale(write(&dir, "schema/a.cedar", "two", None)),
            "it is there now"
        );
        assert!(stale(write(&dir, "schema/a.cedar", "two", Some("zero"))));
        assert_eq!(read(&dir, "schema/a.cedar").unwrap(), "one");
        write(&dir, "schema/a.cedar", "two", Some("one")).unwrap();
        assert_eq!(read(&dir, "schema/a.cedar").unwrap(), "two");
        assert!(
            stale(write(&dir, "schema/b.cedar", "x", Some("y"))),
            "it is not there"
        );
        assert!(write(&dir, "../a.cedar", "x", None).is_err());
        assert!(write(&dir, "a.rs", "x", None).is_err());
        let left: Vec<_> = std::fs::read_dir(dir.join("schema")).unwrap().collect();
        assert_eq!(left.len(), 1, "nothing beside it");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

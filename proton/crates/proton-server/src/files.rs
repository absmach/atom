//! The project's own files, and none but them.

use anyhow::{bail, ensure, Context as _, Result};
use proton_engine::kept;
#[cfg(test)]
use proton_engine::kept::Stale;
use std::path::{Component, Path, PathBuf};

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
    let script = rel.starts_with("operations") && ["ts", "js"].contains(&kind);
    ensure!(
        script || KINDS.contains(&kind),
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
    ensure!(
        !name.ends_with(".d.ts"),
        "`{name}` is written from the models"
    );
    kept::swap(&path, name, text, was)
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
        for no in [
            "a.rs",
            "ui/a.ts",
            "operations/atom.d.ts",
            "operations/../a.ts",
        ] {
            assert!(write(&dir, no, "x", None).is_err(), "{no}");
        }
        write(&dir, "operations/a.ts", "x", None).unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.join("schema")).unwrap().collect();
        assert_eq!(left.len(), 1, "nothing beside it");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

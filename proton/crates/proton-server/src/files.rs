//! The project's own files, and none but them.

use anyhow::{bail, ensure, Context as _, Result};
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

pub fn write(dir: &Path, name: &str, text: &str) -> Result<()> {
    let path = within(dir, name)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, text).with_context(|| format!("writing {name}"))
}

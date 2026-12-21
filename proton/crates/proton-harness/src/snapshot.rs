//! How a folder's files are at one moment, kept so that they can be put back.

use crate::event::Change;
use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// What is not the project's own: what tools make from it, download or keep.
/// A change in one of these is neither seen nor undone.
const LEFT_OUT: [&str; 9] = [
    ".git",
    ".proton",
    "node_modules",
    "target",
    ".venv",
    "__pycache__",
    ".next",
    ".cache",
    ".agents",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum File {
    Text {
        sha: String,
        /// Its permissions, where files have them.
        mode: u32,
    },
    Link(PathBuf),
}

/// Every file by its path from the folder, with `/` between the parts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot(pub BTreeMap<String, File>);

impl Snapshot {
    /// The files in `dir`; with `keep`, a folder that gets what is in them.
    pub fn take(dir: &Path, keep: Option<&Path>) -> Result<Self> {
        let mut all = BTreeMap::new();
        read(dir, dir, keep, &mut all)?;
        Ok(Self(all))
    }

    /// What it takes to get from this to `now`.
    pub fn changes(&self, now: &Self) -> Vec<(String, Change)> {
        let mut out = Vec::new();
        for (path, file) in &now.0 {
            match self.0.get(path) {
                None => out.push((path.clone(), Change::Added)),
                Some(before) if before != file => out.push((path.clone(), Change::Changed)),
                Some(_) => {}
            }
        }
        let gone = self.0.keys().filter(|p| !now.0.contains_key(*p));
        out.extend(gone.map(|p| (p.clone(), Change::Removed)));
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Put `path` in `dir` back as it was here, from what was kept.
    pub fn restore(&self, dir: &Path, keep: &Path, path: &str) -> Result<()> {
        let to = dir.join(path);
        let context = || format!("putting back {path}");
        // A link is replaced, never written through.
        if fs::symlink_metadata(&to).is_ok_and(|m| m.is_symlink()) {
            fs::remove_file(&to).with_context(context)?;
        }
        let Some(file) = self.0.get(path) else {
            if to.is_file() {
                fs::remove_file(&to).with_context(context)?;
            }
            // Folders that only the change needed.
            for parent in to.ancestors().skip(1).take_while(|p| *p != dir) {
                if fs::remove_dir(parent).is_err() {
                    break;
                }
            }
            return Ok(());
        };
        if to.is_dir() {
            // Empty by now: what was added in it is taken away first.
            fs::remove_dir(&to).with_context(context)?;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).with_context(context)?;
        }
        match file {
            File::Link(target) => link(target, &to).with_context(context),
            File::Text { sha, mode } => {
                let bytes = fs::read(keep.join(sha)).with_context(context)?;
                fs::write(&to, bytes).with_context(context)?;
                set_mode(&to, *mode).with_context(context)
            }
        }
    }
}

fn read(
    root: &Path,
    at: &Path,
    keep: Option<&Path>,
    all: &mut BTreeMap<String, File>,
) -> Result<()> {
    let entries = fs::read_dir(at).with_context(|| format!("reading {}", at.display()))?;
    for entry in entries {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        let name = entry.file_name();
        if kind.is_dir() {
            if !LEFT_OUT.iter().any(|l| name == *l) {
                read(root, &path, keep, all)?;
            }
            continue;
        }
        let parts = path.strip_prefix(root)?.components();
        let parts: Vec<_> = parts.map(|c| c.as_os_str().to_string_lossy()).collect();
        let file = if kind.is_symlink() {
            File::Link(fs::read_link(&path)?)
        } else if kind.is_file() {
            let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let sha = Sha256::digest(&bytes);
            let sha: String = sha.iter().map(|b| format!("{b:02x}")).collect();
            if let Some(keep) = keep {
                store(&keep.join(&sha), &bytes)?;
            }
            File::Text {
                sha,
                mode: mode(&entry.metadata()?),
            }
        } else {
            // A socket or a pipe.
            continue;
        };
        all.insert(parts.join("/"), file);
    }
    Ok(())
}

/// Whole or not at all: half a file under its hash would be put back.
fn store(to: &Path, bytes: &[u8]) -> Result<()> {
    if to.exists() {
        return Ok(());
    }
    let half = to.with_extension("part");
    fs::write(&half, bytes).and_then(|()| fs::rename(&half, to))?;
    Ok(())
}

#[cfg(unix)]
fn mode(m: &fs::Metadata) -> u32 {
    std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777
}

#[cfg(not(unix))]
fn mode(_: &fs::Metadata) -> u32 {
    0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_put_back() {
        let root = std::env::temp_dir().join(format!("harness-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (dir, keep) = (root.join("app"), root.join("keep"));
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::create_dir_all(&keep).unwrap();
        fs::write(dir.join("a/b/one"), "1").unwrap();
        fs::write(dir.join("two"), "2").unwrap();
        fs::write(dir.join("becomes-a-folder"), "3").unwrap();
        let before = Snapshot::take(&dir, Some(&keep)).unwrap();

        fs::remove_dir_all(dir.join("a")).unwrap();
        fs::write(dir.join("two"), "changed").unwrap();
        fs::remove_file(dir.join("becomes-a-folder")).unwrap();
        fs::create_dir_all(dir.join("becomes-a-folder/deep")).unwrap();
        fs::write(dir.join("becomes-a-folder/deep/x"), "x").unwrap();
        fs::write(dir.join("node_modules/x"), "x").unwrap();
        let now = Snapshot::take(&dir, None).unwrap();
        let changes = before.changes(&now);
        assert_eq!(changes.len(), 4, "{changes:?}");

        let (added, others): (Vec<_>, Vec<_>) =
            changes.into_iter().partition(|c| c.1 == Change::Added);
        for (path, _) in added.into_iter().chain(others) {
            before.restore(&dir, &keep, &path).unwrap();
        }
        assert_eq!(Snapshot::take(&dir, None).unwrap(), before);
        assert!(dir.join("node_modules/x").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}

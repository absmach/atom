//! How a folder's files are at one moment, kept so that they can be put back.

use crate::event::Change;
use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// What is not the project's own: what tools make from it, download or keep.
/// A change in one of these is neither seen nor undone. `build` is not one:
/// in some projects it is the source of the build.
const LEFT_OUT: [&str; 13] = [
    ".git",
    ".proton",
    "node_modules",
    "target",
    ".venv",
    "__pycache__",
    ".next",
    ".cache",
    ".agents",
    "dist",
    "coverage",
    ".vite",
    ".turbo",
];

/// How recently a file may have changed and still have its hash taken again:
/// a time that close to now may hide a second change of the same size.
const RECENT: std::time::Duration = std::time::Duration::from_secs(2);

/// The hashes of files read before, by path, with the size and time of
/// change they had then: a file that kept both is not read again.
#[derive(Default)]
pub struct Hashes(BTreeMap<String, (u64, std::time::SystemTime, String)>);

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
        Self::take_known(dir, keep, &mut Hashes::default())
    }

    /// [`Snapshot::take`], reading again only the files that changed since
    /// `hashes` had them, and keeping their hashes there for the next.
    pub fn take_known(dir: &Path, keep: Option<&Path>, hashes: &mut Hashes) -> Result<Self> {
        let mut all = BTreeMap::new();
        let mut seen = Hashes::default();
        let reading = Reading {
            root: dir,
            keep,
            known: hashes,
            now: std::time::SystemTime::now(),
        };
        read(&reading, dir, &mut all, &mut seen)?;
        *hashes = seen;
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

/// What a snapshot is taken of, and with.
struct Reading<'a> {
    root: &'a Path,
    keep: Option<&'a Path>,
    known: &'a Hashes,
    now: std::time::SystemTime,
}

impl Reading<'_> {
    /// The hash of the file at `path`, as known, if it kept its size and
    /// time of change, these are not too recent, and what it holds is kept
    /// where it has to be.
    fn known(&self, path: &str, meta: &fs::Metadata) -> Option<String> {
        let (len, changed, sha) = self.known.0.get(path)?;
        let at = meta.modified().ok()?;
        let old = self.now.duration_since(at).is_ok_and(|d| d >= RECENT);
        let kept = self.keep.is_none_or(|k| k.join(sha).exists());
        (*len == meta.len() && *changed == at && old && kept).then(|| sha.clone())
    }
}

fn read(
    reading: &Reading,
    at: &Path,
    all: &mut BTreeMap<String, File>,
    seen: &mut Hashes,
) -> Result<()> {
    let (root, keep) = (reading.root, reading.keep);
    let entries = fs::read_dir(at).with_context(|| format!("reading {}", at.display()))?;
    for entry in entries {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        let name = entry.file_name();
        if kind.is_dir() {
            if !LEFT_OUT.iter().any(|l| name == *l) {
                read(reading, &path, all, seen)?;
            }
            continue;
        }
        let parts = path.strip_prefix(root)?.components();
        let parts: Vec<_> = parts.map(|c| c.as_os_str().to_string_lossy()).collect();
        let name = parts.join("/");
        let file = if kind.is_symlink() {
            File::Link(fs::read_link(&path)?)
        } else if kind.is_file() {
            let meta = entry.metadata()?;
            let sha = match reading.known(&name, &meta) {
                Some(sha) => sha,
                None => {
                    let read = || format!("reading {}", path.display());
                    let bytes = fs::read(&path).with_context(read)?;
                    let sha = Sha256::digest(&bytes);
                    let sha: String = sha.iter().map(|b| format!("{b:02x}")).collect();
                    if let Some(keep) = keep {
                        store(&keep.join(&sha), &bytes)?;
                    }
                    sha
                }
            };
            if let Ok(at) = meta.modified() {
                seen.0.insert(name.clone(), (meta.len(), at, sha.clone()));
            }
            File::Text {
                sha,
                mode: mode(&meta),
            }
        } else {
            // A socket or a pipe.
            continue;
        };
        all.insert(name, file);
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

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proton-hashes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Set when a file changed, as if long ago.
    fn age(path: &Path, secs: u64) {
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    fn sha(s: &Snapshot, path: &str) -> String {
        match &s.0[path] {
            File::Text { sha, .. } => sha.clone(),
            File::Link(_) => panic!("a file"),
        }
    }

    #[test]
    fn a_file_that_kept_its_size_and_time_is_not_read_again() {
        let dir = folder("kept");
        fs::write(dir.join("a.txt"), "one").unwrap();
        age(&dir.join("a.txt"), 60);
        let mut hashes = Hashes::default();
        let first = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        // The same size and time, other bytes: not read, so the hash stays.
        let when = fs::metadata(dir.join("a.txt")).unwrap().modified().unwrap();
        fs::write(dir.join("a.txt"), "two").unwrap();
        fs::File::options()
            .write(true)
            .open(dir.join("a.txt"))
            .unwrap()
            .set_modified(when)
            .unwrap();
        let again = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        assert_eq!(sha(&again, "a.txt"), sha(&first, "a.txt"));
        // Another time of change, with the same size: read again.
        age(&dir.join("a.txt"), 30);
        let changed = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        assert_ne!(sha(&changed, "a.txt"), sha(&first, "a.txt"));
        assert_eq!(changed, Snapshot::take(&dir, None).unwrap());
        // Gone and back: nothing is known of it.
        fs::remove_file(dir.join("a.txt")).unwrap();
        assert!(Snapshot::take_known(&dir, None, &mut hashes)
            .unwrap()
            .0
            .is_empty());
        assert!(hashes.0.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_changed_just_now_is_read_again_whatever_its_time() {
        let dir = folder("recent");
        fs::write(dir.join("a.txt"), "one").unwrap();
        let mut hashes = Hashes::default();
        let first = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        let when = fs::metadata(dir.join("a.txt")).unwrap().modified().unwrap();
        fs::write(dir.join("a.txt"), "two").unwrap();
        fs::File::options()
            .write(true)
            .open(dir.join("a.txt"))
            .unwrap()
            .set_modified(when)
            .unwrap();
        let again = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        assert_ne!(
            sha(&again, "a.txt"),
            sha(&first, "a.txt"),
            "two writes in one moment"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_hash_is_taken_again_where_its_bytes_are_not_kept() {
        let dir = folder("keep");
        let keep = folder("keep-to");
        fs::write(dir.join("a.txt"), "one").unwrap();
        age(&dir.join("a.txt"), 60);
        let mut hashes = Hashes::default();
        let seen = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        let kept = Snapshot::take_known(&dir, Some(&keep), &mut hashes).unwrap();
        assert_eq!(seen, kept);
        assert_eq!(
            fs::read_to_string(keep.join(sha(&kept, "a.txt"))).unwrap(),
            "one"
        );
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&keep).unwrap();
    }

    /// A round's snapshot of 2,000 files of 20 KB, read whole and as known.
    #[test]
    #[ignore = "a measure, not a check"]
    fn bench_a_round() {
        let dir = folder("bench");
        for i in 0..2000 {
            let at = dir.join(format!("src/{}/f{i}.ts", i % 40));
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(&at, vec![b'x'; 20_000]).unwrap();
            age(&at, 60);
        }
        let t = std::time::Instant::now();
        let whole = Snapshot::take(&dir, None).unwrap();
        let read = t.elapsed();
        let mut hashes = Hashes::default();
        Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        let t = std::time::Instant::now();
        let known = Snapshot::take_known(&dir, None, &mut hashes).unwrap();
        let again = t.elapsed();
        assert_eq!(whole, known);
        eprintln!("BENCH a round of 2,000 files: read whole {read:?}, as known {again:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_builds_make_is_left_out() {
        let dir = folder("built");
        for d in ["dist", "ui/dist", "coverage", "ui/.vite", "build"] {
            fs::create_dir_all(dir.join(d)).unwrap();
            fs::write(dir.join(d).join("x.js"), "x").unwrap();
        }
        let all = Snapshot::take(&dir, None).unwrap();
        assert_eq!(all.0.keys().collect::<Vec<_>>(), ["build/x.js"]);
        fs::remove_dir_all(&dir).unwrap();
    }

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

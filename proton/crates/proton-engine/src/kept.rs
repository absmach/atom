//! Files written whole or not at all, and lists in files that more than one
//! writer changes: Studio's requests, and the agent's turns, at once.

use anyhow::{Context as _, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A change worked out from what a file no longer says: whoever asked for it
/// reads the file again. Over HTTP it is a conflict.
#[derive(Debug)]
pub struct Stale(pub String);

impl std::fmt::Display for Stale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Stale {}

/// Put `bytes` in `path`: beside it first, then in its place, so that a
/// reader sees what was there or all of what is new, and a crash midway
/// leaves the file as it was. A file that was there keeps its permissions.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("no folder")?;
    fs::create_dir_all(folder)?;
    let name = path.file_name().context("no file name")?.to_string_lossy();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let part = folder.join(format!(".{name}.{}-{n}.part", std::process::id()));
    let written = (|| {
        let mut file = fs::File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(was) = fs::metadata(path) {
            fs::set_permissions(&part, was.permissions())?;
        }
        fs::rename(&part, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

/// Write `path`, which the project knows as `name`, whole, while it says
/// `was`, or is not there when `was` is none: what changed it meanwhile, in
/// Studio or out of it, is not lost. Otherwise [`Stale`].
pub fn swap(path: &Path, name: &str, text: &str, was: Option<&str>) -> Result<()> {
    // One writer at a time, so that what was compared is what is replaced.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let now = match fs::read_to_string(path) {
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
    replace(path, text.as_bytes()).with_context(|| format!("writing {name}"))
}

/// The lock of `path`, held while it is read and written again.
fn lock(path: &Path) -> Result<fs::File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let lock = PathBuf::from(name);
    fs::create_dir_all(lock.parent().context("no folder")?)?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)?;
    file.lock()?;
    Ok(file)
}

/// What `path` holds as JSON; its default when there is no such file.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).with_context(|| format!("{} is broken", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

/// Change what `path` holds while no one else does, in this process or
/// another: `change` sees it as it is, and what it leaves is written, unless
/// it fails.
pub fn update<T, R>(path: &Path, change: impl FnOnce(&mut T) -> Result<R>) -> Result<R>
where
    T: Serialize + DeserializeOwned + Default,
{
    let _held = lock(path)?;
    let mut value: T = load(path)?;
    let out = change(&mut value)?;
    replace(path, &serde_json::to_vec_pretty(&value)?)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writers_at_once_lose_nothing() {
        let dir = std::env::temp_dir().join(format!("proton-kept-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("list.json");
        std::thread::scope(|s| {
            for i in 0..8 {
                let path = &path;
                s.spawn(move || {
                    for j in 0..25 {
                        update(path, |list: &mut Vec<u32>| {
                            list.push(i * 100 + j);
                            Ok(())
                        })
                        .unwrap();
                    }
                });
            }
        });
        let list: Vec<u32> = load(&path).unwrap();
        assert_eq!(list.len(), 200);
        // A failed change writes nothing.
        let failed: Result<()> = update(&path, |list: &mut Vec<u32>| {
            list.clear();
            anyhow::bail!("no")
        });
        assert!(failed.is_err());
        assert_eq!(load::<Vec<u32>>(&path).unwrap().len(), 200);
        // Nothing is left beside it.
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("proton-kept-mode-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("run.sh");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        fs::remove_dir_all(&dir).unwrap();
    }
}

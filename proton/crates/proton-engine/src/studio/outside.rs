//! The agents that run outside Studio, in a terminal of the person's own, and
//! have Proton's tools: each one's `proton mcp` keeps a file in `.proton/`,
//! named after the agent, and holds its lock for as long as it runs. The lock
//! goes with the process however that ends, so what is held is there.

use proton_harness::launch::{AGENTS, INSIDE};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

const FOLDER: &str = ".proton";
const STARTS: &str = "agent.";
const ENDS: &str = ".lock";

/// Whether `path`, in the project `dir`, is such a file.
pub(crate) fn is_one(dir: &Path, path: &Path) -> bool {
    path.parent() == Some(&dir.join(FOLDER)) && name(path).is_some()
}

/// The agent's name, of `agent.<process>.<name>.lock`.
fn name(path: &Path) -> Option<&str> {
    let file = path.file_name()?.to_str()?;
    let (_, name) = file
        .strip_prefix(STARTS)?
        .strip_suffix(ENDS)?
        .split_once('.')?;
    Some(name)
}

/// That an agent is there, until this is dropped or the process ends.
pub struct Here {
    _held: File,
    path: PathBuf,
}

impl Drop for Here {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Say that the agent which calls itself `name` works on the project in
/// `dir`. Nothing where there is no project yet, or for an agent that Studio
/// or `proton agent` started, whose work is shown as it is.
pub fn here(dir: &Path, name: &str) -> Option<Here> {
    // Settings are not in every project, but Studio leaves its folder in each.
    let project = dir.join("proton.toml").is_file() || dir.join(FOLDER).is_dir();
    if std::env::var_os(INSIDE).is_some() || !project {
        return None;
    }
    let known = AGENTS.iter().find(|(_, kind)| name.starts_with(kind));
    let plain = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
    let name: String = match known {
        Some((label, _)) => (*label).to_owned(),
        None => name.chars().filter(|c| plain(*c)).take(40).collect(),
    };
    let name = match name.trim() {
        "" => "An agent",
        name => name,
    };
    let folder = dir.join(FOLDER);
    std::fs::create_dir_all(&folder).ok()?;
    let path = folder.join(format!("{STARTS}{}.{name}{ENDS}", std::process::id()));
    // Whoever lists them may take it for one that was left, before it is held.
    for _ in 0..3 {
        let file = File::create(&path).ok()?;
        file.try_lock().ok()?;
        if path.exists() {
            return Some(Here { _held: file, path });
        }
    }
    None
}

/// The names of those that are there now. The file of one that was ended
/// before it could remove it goes.
pub fn there(dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(dir.join(FOLDER)).into_iter().flatten();
    let mut names: Vec<String> = files
        .filter_map(|f| {
            let path = f.ok()?.path();
            let name = name(&path)?.to_owned();
            // Shared, so that two that look at once do not see each other.
            match File::open(&path).ok()?.try_lock_shared() {
                Err(TryLockError::WouldBlock) => Some(name),
                Err(TryLockError::Error(_)) => None,
                Ok(()) => {
                    let _ = std::fs::remove_file(&path);
                    None
                }
            }
        })
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_is_there_until_it_ends() {
        let dir = std::env::temp_dir().join(format!("proton-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(here(&dir, "claude-code").is_none(), "no project");
        assert!(!dir.join(FOLDER).exists());
        std::fs::write(dir.join("proton.toml"), "").unwrap();

        let claude = here(&dir, "claude-code").unwrap();
        let _other = here(&dir, "../Zed: 1.2").unwrap();
        assert_eq!(there(&dir), ["Claude Code", "Zed 12"]);
        drop(claude);
        assert_eq!(there(&dir), ["Zed 12"]);

        // One that was killed left its file, which nobody holds.
        let left = dir.join(".proton/agent.1.Codex.lock");
        std::fs::write(&left, "").unwrap();
        assert!(is_one(&dir, &left));
        assert!(!is_one(&dir, &dir.join(".proton/tasks.json.lock")));
        assert_eq!(there(&dir), ["Zed 12"]);
        assert!(!left.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

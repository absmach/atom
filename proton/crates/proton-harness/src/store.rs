//! The turns taken in a folder, kept in its `.proton/turns`: what was asked,
//! what was said, and the files before and after.

use crate::event::{Change, Event, Outcome};
use crate::snapshot::Snapshot;
use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};

/// Older turns are forgotten, with what only they kept.
const KEPT: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// At work, or whoever ran it ended without a word.
    Running,
    Ended(Outcome),
    Undone,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    pub id: u64,
    pub agent: String,
    pub model: Option<String>,
    /// What was asked for.
    pub prompt: String,
    /// The agent's own name for the conversation.
    pub conversation: Option<String>,
    /// The turn this one goes on from.
    pub after: Option<u64>,
    pub status: Status,
    /// Seconds since 1970.
    pub began: u64,
    pub ended: Option<u64>,
    /// What a person has to agree to.
    pub held: Vec<String>,
}

/// The turns of one folder.
pub struct Store {
    dir: PathBuf,
    turns: PathBuf,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Store {
    pub fn of(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            turns: dir.join(".proton/turns"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where what is in files is kept, by its hash.
    pub(crate) fn kept(&self) -> PathBuf {
        self.turns.join("files")
    }

    fn at(&self, id: u64) -> PathBuf {
        self.turns.join(id.to_string())
    }

    /// Held by whoever changes the turns or the files by them: one turn at a
    /// time. It is let go when the file is dropped, or its holder dies.
    pub(crate) fn lock(&self) -> Result<fs::File> {
        fs::create_dir_all(self.kept())?;
        // Files may hold secrets, and so do their copies: never in git.
        let ignore = self.turns.join(".gitignore");
        if !ignore.exists() {
            fs::write(ignore, "*\n")?;
        }
        let file = fs::File::create(self.turns.join("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(fs::TryLockError::WouldBlock) => bail!("an agent is at work on this project"),
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }

    pub fn busy(&self) -> bool {
        self.turns.exists() && self.lock().is_err()
    }

    /// Every turn, the newest first.
    pub fn turns(&self) -> Vec<Turn> {
        let entries = fs::read_dir(&self.turns).into_iter().flatten().flatten();
        let mut ids: Vec<u64> = entries
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids.into_iter()
            .filter_map(|id| self.turn(id).ok())
            .collect()
    }

    pub fn turn(&self, id: u64) -> Result<Turn> {
        self.read(id, "turn.json")
            .with_context(|| format!("there is no turn {id}"))
    }

    pub fn events(&self, id: u64) -> Vec<Event> {
        let Ok(file) = fs::File::open(self.at(id).join("events.jsonl")) else {
            return Vec::new();
        };
        let lines = std::io::BufReader::new(file).lines().map_while(Result::ok);
        lines
            .filter_map(|l| serde_json::from_str(&l).ok())
            .collect()
    }

    fn read<T: serde::de::DeserializeOwned>(&self, id: u64, name: &str) -> Result<T> {
        let text = fs::read(self.at(id).join(name))?;
        Ok(serde_json::from_slice(&text)?)
    }

    fn write(&self, id: u64, name: &str, what: &impl Serialize) -> Result<()> {
        let to = self.at(id).join(name);
        let half = to.with_extension("part");
        fs::write(&half, serde_json::to_vec(what)?)?;
        Ok(fs::rename(half, to)?)
    }

    pub(crate) fn save(&self, turn: &Turn) -> Result<()> {
        self.write(turn.id, "turn.json", turn)
    }

    /// Begin a turn: number it, and keep the files as they are.
    pub(crate) fn begin(&self, mut turn: Turn) -> Result<(Turn, Snapshot)> {
        turn.id = self.turns().first().map_or(1, |t| t.id + 1);
        fs::create_dir_all(self.at(turn.id))?;
        let before = Snapshot::take(&self.dir, Some(&self.kept()))?;
        self.write(turn.id, "before.json", &before)?;
        self.save(&turn)?;
        Ok((turn, before))
    }

    pub(crate) fn log(&self, id: u64) -> Result<fs::File> {
        Ok(fs::File::options()
            .create(true)
            .append(true)
            .open(self.at(id).join("events.jsonl"))?)
    }

    pub(crate) fn finish(&self, turn: &Turn, after: &Snapshot) -> Result<()> {
        self.write(turn.id, "after.json", after)?;
        self.save(turn)
    }

    /// What the turn did to the files.
    pub fn changes(&self, id: u64) -> Result<Vec<(String, Change)>> {
        let before: Snapshot = self.read(id, "before.json")?;
        let after = match self.read(id, "after.json") {
            Ok(after) => after,
            Err(_) => Snapshot::take(&self.dir, None)?,
        };
        Ok(before.changes(&after))
    }

    /// The turn a person has to agree to, or undo, before another begins.
    pub fn waiting(&self) -> Option<Turn> {
        let last = self
            .turns()
            .into_iter()
            .find(|t| t.status != Status::Undone)?;
        (last.status == Status::Ended(Outcome::Waiting)).then_some(last)
    }

    /// A person agrees to what the turn did.
    pub fn accept(&self, id: u64) -> Result<Turn> {
        let _lock = self.lock()?;
        let mut turn = self.turn(id)?;
        if turn.status != Status::Ended(Outcome::Waiting) {
            bail!("turn {id} does not wait for anyone");
        }
        turn.status = Status::Ended(Outcome::Done);
        self.save(&turn)?;
        Ok(turn)
    }

    /// Put every file back as it was before the turn, which must be the last
    /// that was not undone. A file changed since is not touched, nor any
    /// other then, unless `force`.
    pub fn undo(&self, id: u64, force: bool) -> Result<Vec<(String, Change)>> {
        let _lock = self.lock()?;
        let mut turn = self.turn(id)?;
        if turn.status == Status::Undone {
            bail!("turn {id} is undone already");
        }
        let later = self
            .turns()
            .into_iter()
            .take_while(|t| t.id > id)
            .find(|t| t.status != Status::Undone);
        if let Some(later) = later {
            bail!(
                "undo turn {} first: it began from what this one left",
                later.id
            );
        }
        let before: Snapshot = self.read(id, "before.json")?;
        let now = Snapshot::take(&self.dir, None)?;
        let after: Snapshot = self.read(id, "after.json").unwrap_or_else(|_| now.clone());
        let mut changes = before.changes(&after);
        let since: Vec<&str> = changes
            .iter()
            .map(|c| c.0.as_str())
            .filter(|p| now.0.get(*p) != after.0.get(*p) && now.0.get(*p) != before.0.get(*p))
            .collect();
        if !since.is_empty() && !force {
            bail!(
                "changed since the turn, and would be lost: {}",
                since.join(", ")
            );
        }
        // What was added goes first: a file may have to come back where a
        // folder is now.
        changes.sort_by_key(|c| c.1 != Change::Added);
        for (path, _) in &changes {
            before.restore(&self.dir, &self.kept(), path)?;
        }
        turn.status = Status::Undone;
        self.save(&turn)?;
        Ok(changes)
    }

    /// Forget all but the last turns.
    pub(crate) fn prune(&self) -> Result<()> {
        let turns = self.turns();
        if turns.len() <= KEPT {
            return Ok(());
        }
        for old in &turns[KEPT..] {
            fs::remove_dir_all(self.at(old.id))?;
        }
        let mut used = std::collections::HashSet::new();
        for t in &turns[..KEPT] {
            let before: Snapshot = self.read(t.id, "before.json")?;
            used.extend(before.0.into_values().filter_map(|f| match f {
                crate::snapshot::File::Text { sha, .. } => Some(sha),
                crate::snapshot::File::Link(_) => None,
            }));
        }
        for file in fs::read_dir(self.kept())?.flatten() {
            if !file.file_name().to_str().is_some_and(|n| used.contains(n)) {
                fs::remove_file(file.path())?;
            }
        }
        Ok(())
    }
}

/// Add an event to a turn's log.
pub(crate) fn note(log: &mut fs::File, event: &Event) -> Result<()> {
    let mut line = serde_json::to_vec(event)?;
    line.push(b'\n');
    Ok(log.write_all(&line)?)
}

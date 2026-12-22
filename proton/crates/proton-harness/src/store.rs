//! The turns taken in a folder, kept in its `.proton/turns`: what was asked,
//! what was said, and the files before and after.

use crate::event::{Change, Event, Outcome};
use crate::snapshot::{Hashes, Snapshot};
use anyhow::{anyhow, bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Older turns are forgotten, with what only they kept.
const KEPT: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// At work, or whoever ran it ended without a word.
    Running,
    Ended(Outcome),
    /// Whoever ran it died at work: what it left is not known for sure, and
    /// [`Store::recover`] puts back what a person chooses.
    Interrupted,
    /// Recovered, but not all of it was put back.
    Recovered,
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
    /// A person agreed to what it held, or to what an interrupted turn left.
    #[serde(default)]
    pub accepted: bool,
}

/// What tells who changed a file that is not as it was before a turn that
/// was interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// The turn said it changed it, and it is as the turn left it.
    Turns,
    /// The turn said it changed it, and it changed again since.
    ChangedSince,
    /// Changed after the turn's last sign of life: someone else's.
    Later,
    /// Nothing tells: the turn may have changed it in the round it died in.
    Unknown,
}

/// A file that is not as it was before the turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Differs {
    pub path: String,
    pub change: Change,
    pub evidence: Evidence,
    /// Whether it is put back unless a person says otherwise: only what is
    /// surely the turn's.
    pub restore: bool,
}

/// Which files a recovery puts back.
pub enum Choose<'a> {
    /// Those surely the turn's.
    Surely,
    All,
    Only(&'a [String]),
}

/// The files as they were before a recovery, to put them back again.
#[derive(Serialize, Deserialize)]
struct Recovered {
    files: Snapshot,
    paths: Vec<String>,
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
    pub(crate) fn begin(&self, mut turn: Turn, hashes: &mut Hashes) -> Result<(Turn, Snapshot)> {
        turn.id = self.turns().first().map_or(1, |t| t.id + 1);
        fs::create_dir_all(self.at(turn.id))?;
        let before = Snapshot::take_known(&self.dir, Some(&self.kept()), hashes)?;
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
        let after: Snapshot = (self.read(id, "after.json"))
            .or_else(|_| self.read(id, "seen.json"))
            .map_err(|_| anyhow!("what turn {id} left is not known: it has no record of it"))?;
        Ok(before.changes(&after))
    }

    /// The files as the last round of a turn left them, while it works.
    pub(crate) fn seen(&self, id: u64, files: &Snapshot) -> Result<()> {
        self.write(id, "seen.json", files)
    }

    /// Turns that were at work when whoever ran them died. The lock is held.
    pub(crate) fn settle_held(&self) -> Result<()> {
        for mut t in self.turns() {
            if t.status == Status::Running {
                t.status = Status::Interrupted;
                t.ended.get_or_insert_with(now);
                self.save(&t)?;
            }
        }
        Ok(())
    }

    /// Say which turns died at work, unless one is at work now.
    pub fn settle(&self) -> Result<()> {
        if !self.turns.exists() {
            return Ok(());
        }
        match self.lock() {
            Ok(_lock) => self.settle_held(),
            Err(_) => Ok(()),
        }
    }

    /// The turn a person has to agree to, recover or undo before another
    /// begins: one that holds something, however it ended, or one that died
    /// at work.
    pub fn waiting(&self) -> Option<Turn> {
        let last = self
            .turns()
            .into_iter()
            .find(|t| t.status != Status::Undone)?;
        let holds = !last.held.is_empty() || last.status == Status::Ended(Outcome::Waiting);
        let unknown = last.status == Status::Interrupted;
        ((holds || unknown) && !last.accepted).then_some(last)
    }

    /// A person agrees to what the turn did, or left.
    pub fn accept(&self, id: u64) -> Result<Turn> {
        let _lock = self.lock()?;
        self.settle_held()?;
        if self.waiting().map(|t| t.id) != Some(id) {
            bail!("turn {id} does not wait for anyone");
        }
        let mut turn = self.turn(id)?;
        turn.accepted = true;
        if turn.status == Status::Ended(Outcome::Waiting) {
            turn.status = Status::Ended(Outcome::Done);
        }
        self.save(&turn)?;
        Ok(turn)
    }

    /// Put every file back as it was before the turn, which must be the last
    /// that was not undone. A file changed since is not touched, nor any
    /// other then, unless `force`.
    pub fn undo(&self, id: u64, force: bool) -> Result<Vec<(String, Change)>> {
        let _lock = self.lock()?;
        self.settle_held()?;
        let mut turn = self.last(id)?;
        if turn.status == Status::Recovered {
            bail!("turn {id} was recovered: what is left of it is no longer the turn's to undo");
        }
        let before: Snapshot = self.read(id, "before.json")?;
        // Without what the turn left, a file changed since would pass for the
        // turn's, and be lost.
        let after: Snapshot = self.read(id, "after.json").map_err(|e| {
            anyhow!(
                "turn {id} has no record of what it left ({e}). `proton agent recover {id}` \
                 shows what differs and who changed it, and puts back what you choose"
            )
        })?;
        let now = Snapshot::take(&self.dir, None)?;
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

    /// Turn `id`, which must be the last that was not undone.
    fn last(&self, id: u64) -> Result<Turn> {
        let turn = self.turn(id)?;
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
        Ok(turn)
    }

    /// When the turn last gave a sign of life: what it wrote last. Not its
    /// `turn.json`, which a person's answer writes too.
    fn last_seen(&self, turn: &Turn) -> SystemTime {
        let began = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(turn.began);
        ["events.jsonl", "seen.json", "after.json"]
            .iter()
            .filter_map(|f| fs::metadata(self.at(turn.id).join(f)).ok()?.modified().ok())
            .fold(began, SystemTime::max)
    }

    /// Every file not as it was before turn `id`, and what tells who changed
    /// it. Changes nothing.
    pub fn recovery(&self, id: u64) -> Result<Vec<Differs>> {
        let turn = self.last(id)?;
        let before: Snapshot = self.read(id, "before.json")?;
        let now = Snapshot::take(&self.dir, None)?;
        let left: Option<Snapshot> = (self.read(id, "after.json"))
            .or_else(|_| self.read(id, "seen.json"))
            .ok();
        let mut said: BTreeSet<String> = (self.events(id).into_iter())
            .filter_map(|e| match e {
                Event::File { path, .. } => Some(path),
                _ => None,
            })
            .collect();
        if let Some(left) = &left {
            said.extend(before.changes(left).into_iter().map(|c| c.0));
        }
        let alive = self.last_seen(&turn);
        let out = before.changes(&now).into_iter().map(|(path, change)| {
            let at = fs::symlink_metadata(self.dir.join(&path)).and_then(|m| m.modified());
            let later = at.is_ok_and(|t| t > alive);
            let evidence = match (said.contains(&path), &left) {
                (true, Some(left)) if left.0.get(&path) == now.0.get(&path) => Evidence::Turns,
                (true, Some(_)) => Evidence::ChangedSince,
                (true, None) if later => Evidence::ChangedSince,
                (true, None) => Evidence::Turns,
                (false, _) if later => Evidence::Later,
                (false, _) => Evidence::Unknown,
            };
            Differs {
                restore: evidence == Evidence::Turns,
                path,
                change,
                evidence,
            }
        });
        Ok(out.collect())
    }

    /// Put back the files `choose` names as they were before turn `id`,
    /// keeping first what they are now, for [`Store::unrecover`]. What is
    /// left of the turn after is the person's.
    pub fn recover(&self, id: u64, choose: Choose) -> Result<Vec<Differs>> {
        let _lock = self.lock()?;
        self.settle_held()?;
        let mut turn = self.last(id)?;
        let all = self.recovery(id)?;
        if let Choose::Only(paths) = &choose {
            if let Some(p) = paths.iter().find(|p| !all.iter().any(|d| &d.path == *p)) {
                bail!("{p} is as it was before turn {id}: there is nothing to put back");
            }
        }
        let mut chosen: Vec<Differs> = (all.iter())
            .filter(|d| match &choose {
                Choose::Surely => d.restore,
                Choose::All => true,
                Choose::Only(paths) => paths.contains(&d.path),
            })
            .cloned()
            .collect();
        if chosen.is_empty() && !all.is_empty() {
            bail!("no file is surely turn {id}'s: name those to put back");
        }
        let before: Snapshot = self.read(id, "before.json")?;
        let paths = chosen.iter().map(|d| d.path.clone()).collect();
        let files = Snapshot::take(&self.dir, Some(&self.kept()))?;
        self.write(id, "recovered.json", &Recovered { files, paths })?;
        chosen.sort_by_key(|d| d.change != Change::Added);
        for d in &chosen {
            before.restore(&self.dir, &self.kept(), &d.path)?;
        }
        turn.status = match chosen.len() == all.len() {
            true => Status::Undone,
            false => Status::Recovered,
        };
        turn.accepted = true;
        self.save(&turn)?;
        Ok(chosen)
    }

    /// Put the files a recovery of turn `id` changed back as they were
    /// before it.
    pub fn unrecover(&self, id: u64) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let Recovered { files, paths } = self
            .read(id, "recovered.json")
            .map_err(|_| anyhow!("turn {id} was not recovered"))?;
        let mut turn = self.turn(id)?;
        if let Some(later) = self
            .turns()
            .into_iter()
            .find(|t| t.id > id && t.status != Status::Undone)
        {
            bail!("turn {} began after the recovery: undo it first", later.id);
        }
        // What the recovery put back must be as it left it, or a change made
        // since would be lost.
        let before: Snapshot = self.read(id, "before.json")?;
        let now = Snapshot::take(&self.dir, None)?;
        let moved: Vec<&str> = (paths.iter())
            .filter(|p| before.0.get(*p) != now.0.get(*p))
            .map(String::as_str)
            .collect();
        if !moved.is_empty() {
            bail!("changed since the recovery: {}", moved.join(", "));
        }
        for path in &paths {
            files.restore(&self.dir, &self.kept(), path)?;
        }
        fs::remove_file(self.at(id).join("recovered.json"))?;
        turn.status = Status::Interrupted;
        turn.accepted = false;
        self.save(&turn)?;
        Ok(paths)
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
        let text = |f: crate::snapshot::File| match f {
            crate::snapshot::File::Text { sha, .. } => Some(sha),
            crate::snapshot::File::Link(_) => None,
        };
        for t in &turns[..KEPT] {
            let before: Snapshot = self.read(t.id, "before.json")?;
            used.extend(before.0.into_values().filter_map(text));
            if let Ok(r) = self.read::<Recovered>(t.id, "recovered.json") {
                used.extend(r.files.0.into_values().filter_map(text));
            }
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

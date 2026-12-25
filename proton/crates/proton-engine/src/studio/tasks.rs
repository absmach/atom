//! What Studio asks of an agent that runs outside it, in a terminal of the
//! person's own: kept with the project, in `.proton/tasks.json`, until the
//! agent takes it with Proton's `tasks` tool, and says with `task_done` that
//! it is done. Studio and those tools change the list at once, so each change
//! holds the file's lock: see [`crate::kept`].

use crate::kept;
use crate::studio::brief::About;
use crate::ui::notes;
use anyhow::{ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FILE: &str = ".proton/tasks.json";
/// How many that are done are kept, to be read again.
const KEPT: usize = 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    /// What the person asked for, in a few words.
    pub said: String,
    /// The words for the agent, and what of the project goes before them once
    /// it takes them: the project may be another by then.
    pub text: String,
    pub about: About,
    /// The notes on the canvas that it is about.
    #[serde(default)]
    pub notes: Vec<u64>,
    #[serde(default)]
    pub state: State,
    /// What the agent said of it at the end.
    #[serde(default)]
    pub report: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Open,
    /// An agent took it.
    Taken,
    Done,
}

#[derive(Default, Serialize, Deserialize)]
struct List {
    /// The last number given, which no other task gets: an agent may still
    /// have one that was removed.
    last: u64,
    tasks: Vec<Task>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// All of them, the oldest first.
pub fn load(dir: &Path) -> Result<Vec<Task>> {
    Ok(kept::load::<List>(&file(dir))?.tasks)
}

fn change<R>(dir: &Path, id: u64, change: impl FnOnce(&mut Task) -> R) -> Result<R> {
    kept::update(&file(dir), |list: &mut List| {
        let task = list.tasks.iter_mut().find(|t| t.id == id);
        Ok(change(task.with_context(|| {
            format!("there is no task {id}: it may have been taken back")
        })?))
    })
}

/// Have it wait for an agent. One that waits already is not asked for twice.
pub fn add(dir: &Path, said: String, about: About, text: String, notes: Vec<u64>) -> Result<Task> {
    ensure!(!text.trim().is_empty(), "the task says nothing");
    kept::update(&file(dir), |list: &mut List| {
        let same = |t: &&Task| t.state == State::Open && t.text == text;
        if let Some(there) = list.tasks.iter().find(same) {
            return Ok(there.clone());
        }
        list.last += 1;
        let task = Task {
            id: list.last,
            said,
            text,
            about,
            notes,
            state: State::Open,
            report: String::new(),
        };
        list.tasks.push(task.clone());
        let done = list.tasks.iter().filter(|t| t.state == State::Done);
        let mut old = done.count().saturating_sub(KEPT);
        list.tasks.retain(|t| {
            let goes = t.state == State::Done && old > 0;
            old -= usize::from(goes);
            !goes
        });
        Ok(task)
    })
}

/// Take the one that waits longest, or `id`, which may be read again until it
/// is done; and how many wait after it. Two agents never get the same one
/// without naming it.
pub fn take(dir: &Path, id: Option<u64>) -> Result<(Option<Task>, usize)> {
    // Looking for one writes nothing where there is none.
    if id.is_none() && !load(dir)?.iter().any(|t| t.state == State::Open) {
        return Ok((None, 0));
    }
    kept::update(&file(dir), |list: &mut List| {
        let wanted = |t: &&mut Task| match id {
            Some(id) => t.id == id && t.state != State::Done,
            None => t.state == State::Open,
        };
        let task = list.tasks.iter_mut().find(wanted).map(|t| {
            t.state = State::Taken;
            t.clone()
        });
        ensure!(
            task.is_some() || id.is_none(),
            "there is no such task to do: it is done, or was taken back"
        );
        let left = list.tasks.iter().filter(|t| t.state == State::Open);
        Ok((task, left.count()))
    })
}

pub fn done(dir: &Path, id: u64, report: &str) -> Result<()> {
    change(dir, id, |t| {
        t.state = State::Done;
        t.report = report.trim().to_owned();
    })
}

/// Have it wait again, as when the agent that took it ended.
pub fn reopen(dir: &Path, id: u64) -> Result<()> {
    change(dir, id, |t| {
        t.state = State::Open;
        t.report.clear();
    })
}

/// Take it back. The notes it was about are open again, but those done.
pub fn remove(dir: &Path, id: u64) -> Result<()> {
    let gone = kept::update(&file(dir), |list: &mut List| {
        let at = list.tasks.iter().position(|t| t.id == id);
        Ok(at.map(|at| list.tasks.remove(at)))
    })?;
    let Some(task) = gone.filter(|t| t.state != State::Done && !t.notes.is_empty()) else {
        return Ok(());
    };
    let taken: Vec<u64> = (notes::load(dir)?.iter())
        .filter(|n| n.state == notes::State::Taken && task.notes.contains(&n.id))
        .map(|n| n.id)
        .collect();
    notes::mark(dir, &taken, notes::State::Open)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(dir: &Path, text: &str) -> u64 {
        let (said, text) = (text.to_owned(), text.to_owned());
        add(dir, said, About::Nothing, text, Vec::new()).unwrap().id
    }

    #[test]
    fn each_task_goes_to_one_agent_until_it_is_done_or_taken_back() {
        let dir = std::env::temp_dir().join(format!("proton-tasks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(take(&dir, None).unwrap().0.is_none());
        assert!(!dir.join(FILE).exists());

        assert_eq!([ask(&dir, "one"), ask(&dir, "two")], [1, 2]);
        assert_eq!(ask(&dir, "two"), 2, "asked for twice");
        let next = || {
            let (task, left) = take(&dir, None).unwrap();
            (task.map(|t| t.id), left)
        };
        assert_eq!(
            [next(), next(), next()],
            [(Some(1), 1), (Some(2), 0), (None, 0)]
        );
        // The agent that has it reads it again; one that ended leaves it.
        assert_eq!(take(&dir, Some(1)).unwrap().0.unwrap().text, "one");
        reopen(&dir, 1).unwrap();
        assert_eq!(next(), (Some(1), 0));
        done(&dir, 1, " Made. ").unwrap();
        assert!(take(&dir, Some(1)).is_err());
        assert_eq!(load(&dir).unwrap()[0].report, "Made.");

        // What was taken back is nobody's to finish, nor is its number.
        remove(&dir, 2).unwrap();
        assert!(done(&dir, 2, "").is_err());
        assert_eq!(ask(&dir, "three"), 3);
        for n in 0..=KEPT {
            let id = ask(&dir, &format!("more {n}"));
            done(&dir, id, "").unwrap();
        }
        ask(&dir, "last");
        let all = load(&dir).unwrap();
        assert_eq!(all.len(), KEPT + 2, "the old ones that are done go");
        assert!(all.iter().any(|t| t.text == "three"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

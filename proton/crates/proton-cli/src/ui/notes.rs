//! Notes on the screens of the app's UI, pinned to an element, for an agent
//! to act on. They are kept with the project, in `.proton/canvas/notes.json`,
//! and know the turn that took them up.

use anyhow::{ensure, Context as _, Result};
use proton_harness::event::Outcome;
use proton_harness::store::{Status, Store};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const FILE: &str = ".proton/canvas/notes.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub screen: String,
    pub role: String,
    /// Where the element is written, `src/…:line:column` under `ui/`.
    pub at: Option<String>,
    pub selector: String,
    /// What the element shows, to find it in words.
    pub shows: String,
    pub text: String,
    /// The agent's turn that took it up.
    #[serde(default)]
    pub turn: Option<u64>,
}

/// A note as a page reads it: whether its turn has done it.
#[derive(Debug, Serialize)]
pub struct Seen {
    #[serde(flatten)]
    pub note: Note,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    /// Its turn is at work, or waits for a person.
    Taken,
    Done,
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Result<Vec<Note>> {
    match std::fs::read_to_string(file(dir)) {
        Ok(text) => serde_json::from_str(&text).with_context(|| format!("{FILE} is broken")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn save(dir: &Path, notes: &[Note]) -> Result<()> {
    let path = file(dir);
    std::fs::create_dir_all(path.parent().context("no folder")?)?;
    let part = path.with_extension("json.part");
    std::fs::write(&part, serde_json::to_vec_pretty(notes)?)?;
    std::fs::rename(part, path)?;
    Ok(())
}

/// The notes, with how far each is. A turn that was undone, or did not get
/// done, leaves its notes open again.
pub fn seen(dir: &Path) -> Result<Vec<Seen>> {
    let store = Store::of(dir);
    let state = |n: &Note| match n.turn.and_then(|t| store.turn(t).ok()) {
        None => State::Open,
        Some(t) => match t.status {
            Status::Running | Status::Ended(Outcome::Waiting) => State::Taken,
            Status::Ended(Outcome::Done) => State::Done,
            _ => State::Open,
        },
    };
    let notes = load(dir)?.into_iter();
    Ok(notes
        .map(|note| Seen {
            state: state(&note),
            note,
        })
        .collect())
}

pub fn add(dir: &Path, mut note: Note) -> Result<Note> {
    ensure!(!note.text.trim().is_empty(), "the note says nothing");
    let mut notes = load(dir)?;
    note.id = notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
    note.turn = None;
    notes.push(note.clone());
    save(dir, &notes)?;
    Ok(note)
}

pub fn change(dir: &Path, id: u64, text: &str) -> Result<()> {
    let mut notes = load(dir)?;
    let note = notes
        .iter_mut()
        .find(|n| n.id == id)
        .context("no such note")?;
    note.text = text.to_owned();
    save(dir, &notes)
}

pub fn remove(dir: &Path, id: u64) -> Result<()> {
    let mut notes = load(dir)?;
    notes.retain(|n| n.id != id);
    save(dir, &notes)
}

/// Those a turn takes up.
pub fn taken(dir: &Path, ids: &[u64], turn: u64) -> Result<()> {
    let mut notes = load(dir)?;
    for n in notes.iter_mut().filter(|n| ids.contains(&n.id)) {
        n.turn = Some(turn);
    }
    save(dir, &notes)
}

/// What an agent is asked: each note, on its screen, where the element is.
pub fn ask(dir: &Path, ids: &[u64]) -> Result<String> {
    let notes: Vec<Note> = (load(dir)?.into_iter())
        .filter(|n| ids.contains(&n.id))
        .collect();
    ensure!(!notes.is_empty(), "there are no such notes");
    let mut s = String::from(
        "Someone looked at the app's UI on the canvas and left notes on its screens. \
         Do what each asks, in the UI's code under `ui/`, keeping to `ui/DESIGN.md` \
         and `ui/AGENTS.md`. Where the element is written is given as file, line and \
         column under `ui/`; if the file has changed since, find it by what it shows. \
         If a note asks for what the rules or the API do not allow, say so and leave it.\n",
    );
    for (i, n) in notes.iter().enumerate() {
        let _ = writeln!(s, "\n## {}. On `{}`, as {}\n", i + 1, n.screen, n.role);
        let _ = writeln!(s, "{}\n", n.text.trim());
        match &n.at {
            Some(at) => _ = writeln!(s, "- The element: `ui/{at}`"),
            None => _ = writeln!(s, "- The element: `{}` (not marked)", n.selector),
        }
        if !n.shows.trim().is_empty() {
            let shows: String = n.shows.chars().take(160).collect();
            let _ = writeln!(s, "- It shows: {}", shows.replace('\n', " "));
        }
    }
    Ok(s)
}

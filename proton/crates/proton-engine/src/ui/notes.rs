//! Notes on the screens of the app's UI, pinned to an element, for an agent
//! to act on. They are kept with the project, in `.proton/canvas/notes.json`,
//! and know how far each is: the agent says when one is done, with Proton's
//! `ui_note_done` tool. Studio and that tool change them at once, so each
//! change holds the file's lock: see [`crate::kept`].

use anyhow::{ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::kept;

pub const FILE: &str = ".proton/canvas/notes.json";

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
    /// The components that drew it, from the nearest, where each is used.
    #[serde(default)]
    pub used: Vec<Use>,
    #[serde(default)]
    pub state: State,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Use {
    pub name: String,
    pub at: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Open,
    /// An agent was asked for it.
    Taken,
    Done,
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Result<Vec<Note>> {
    kept::load(&file(dir))
}

fn update<R>(dir: &Path, change: impl FnOnce(&mut Vec<Note>) -> Result<R>) -> Result<R> {
    kept::update(&file(dir), change)
}

pub fn add(dir: &Path, mut note: Note) -> Result<Note> {
    ensure!(!note.text.trim().is_empty(), "the note says nothing");
    update(dir, |notes| {
        note.id = notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        note.state = State::Open;
        notes.push(note.clone());
        Ok(note)
    })
}

pub fn change(dir: &Path, id: u64, text: &str) -> Result<()> {
    update(dir, |notes| {
        let note = notes
            .iter_mut()
            .find(|n| n.id == id)
            .context("no such note")?;
        note.text = text.to_owned();
        // Said otherwise, it is to be done again.
        note.state = State::Open;
        Ok(())
    })
}

pub fn remove(dir: &Path, id: u64) -> Result<()> {
    update(dir, |notes| {
        notes.retain(|n| n.id != id);
        Ok(())
    })
}

/// Say how far the notes `ids` are.
pub fn mark(dir: &Path, ids: &[u64], state: State) -> Result<()> {
    update(dir, |notes| {
        for id in ids {
            let note = notes.iter_mut().find(|n| n.id == *id);
            note.with_context(|| format!("there is no note {id}"))?
                .state = state;
        }
        Ok(())
    })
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
         A component is often used in many places: change it where it is used here, as \
         by what it is given, unless the note means every one of them. \
         If a note asks for what the rules or the API do not allow, say so and leave it. \
         As you finish each, call Proton's `ui_note_done` tool with its number.\n",
    );
    for n in &notes {
        let _ = writeln!(s, "\n## Note {}, on `{}`, as {}\n", n.id, n.screen, n.role);
        let _ = writeln!(s, "{}\n", n.text.trim());
        match &n.at {
            Some(at) => _ = writeln!(s, "- The element: `ui/{at}`"),
            None => _ = writeln!(s, "- The element: `{}` (not marked)", n.selector),
        }
        if !n.used.is_empty() {
            let used: Vec<String> = (n.used.iter())
                .map(|u| format!("`{}` at `ui/{}`", u.name, u.at))
                .collect();
            let _ = writeln!(s, "- It is drawn by: {}", used.join(", in "));
        }
        if !n.shows.trim().is_empty() {
            let shows: String = n.shows.chars().take(160).collect();
            let _ = writeln!(s, "- It shows: {}", shows.replace('\n', " "));
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_goes_from_open_to_done_and_is_open_again_when_changed() {
        let dir = std::env::temp_dir().join(format!("proton-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".proton/canvas")).unwrap();
        // As one was kept when a note named the turn that took it up.
        let old = r#"[{"id":4,"screen":"orders","role":"clerk","at":null,"selector":"h1",
                       "shows":"Orders","text":"Larger","turn":2}]"#;
        std::fs::write(dir.join(FILE), old).unwrap();
        let state = || load(&dir).unwrap()[0].state;
        assert_eq!(state(), State::Open);
        let asked = ask(&dir, &[4]).unwrap();
        assert!(asked.contains("## Note 4, on `orders`"), "{asked}");
        assert!(!asked.contains("drawn by"), "{asked}");
        mark(&dir, &[4], State::Taken).unwrap();
        assert_eq!(state(), State::Taken);
        mark(&dir, &[4], State::Done).unwrap();
        assert_eq!(state(), State::Done);
        assert!(mark(&dir, &[9], State::Done).is_err());
        let icon = r#"{"id":0,"screen":"orders","role":"clerk","at":"src/icon.tsx:2:4",
                       "selector":"svg","shows":"","text":"Red",
                       "used":[{"name":"Icon","at":"src/orders.tsx:9:8"}]}"#;
        let icon = add(&dir, serde_json::from_str(icon).unwrap()).unwrap();
        let asked = ask(&dir, &[icon.id]).unwrap();
        assert!(
            asked.contains("drawn by: `Icon` at `ui/src/orders.tsx:9:8`"),
            "{asked}"
        );
        change(&dir, 4, "Smaller").unwrap();
        assert_eq!(state(), State::Open);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

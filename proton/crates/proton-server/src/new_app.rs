//! A new app, led step by step: see [`proton_engine::studio::wizard`].

use crate::api::{work, Answer, Shared};
use crate::App;
use anyhow::{Context as _, Result};
use axum::extract::{Query, State};
use axum::Json;
use proton_engine::studio::agent::{installed, AGENTS};
use proton_engine::studio::answers::{Answers, PARTS, QUESTIONS};
use proton_engine::studio::spec;
use proton_engine::studio::wizard::{self, Asked, Stage, Wizard};
use proton_harness::question;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

fn state(app: &App) -> Value {
    let sections: Vec<Value> = (QUESTIONS.iter())
        .map(|q| json!({ "label": q.label, "hint": q.hint }))
        .collect();
    json!({
        "wizard": Wizard::load(&app.dir),
        "plan": Answers::load(&app.dir),
        "sections": sections,
        "parts": PARTS,
    })
}

pub async fn get(State(app): Shared) -> Answer {
    work(app, |app| Ok(state(app))).await
}

#[derive(Deserialize)]
pub struct Said {
    stage: Stage,
    about: String,
    questions: Vec<Asked>,
    plan: Option<Answers>,
}

/// Keep what the person said so far.
pub async fn put(State(app): Shared, Json(said): Json<Said>) -> Answer {
    work(app, move |app| {
        // That it is being built, and that it is, are Studio's to say.
        let asks = matches!(said.stage, Stage::About | Stage::Questions | Stage::Plan);
        anyhow::ensure!(asks, "only an agent's work takes a new app further");
        let mut w = Wizard::load(&app.dir);
        (w.stage, w.about, w.questions) = (said.stage, said.about, said.questions);
        if let Some(plan) = said.plan {
            plan.save(&app.dir)?;
        }
        w.save(&app.dir)?;
        Ok(state(app))
    })
    .await
}

/// What an agent answers to a question of Proton's.
pub fn ask(agent: &str, prompt: &str, fast: bool) -> Result<String> {
    let known = AGENTS.iter().any(|(_, kind)| *kind == agent);
    anyhow::ensure!(known && installed(agent), "`{agent}` is not installed");
    question::ask(agent, prompt, fast, Duration::from_secs(240))
}

#[derive(Deserialize)]
pub struct Agent {
    agent: String,
    /// What to change in the plan there is.
    change: Option<String>,
}

/// Questions about the app that was described: the agent's, or Proton's own
/// when it gives none, with why.
pub async fn questions(State(app): Shared, Json(by): Json<Agent>) -> Answer {
    work(app, move |app| {
        let w = Wizard::load(&app.dir);
        let asked = ask(&by.agent, &w.ask_questions(&app.dir), true)
            .and_then(|reply| wizard::questions(&reply));
        let (questions, why) = match asked {
            Ok(questions) => (questions, None),
            Err(e) => (wizard::stock(), Some(format!("{e:#}"))),
        };
        // What was said meanwhile stays.
        let stage = Stage::Questions;
        let now = Wizard::load(&app.dir);
        Wizard {
            stage,
            questions,
            ..now
        }
        .save(&app.dir)?;
        let mut state = state(app);
        state["why"] = json!(why);
        Ok(state)
    })
    .await
}

/// The plan drafted, or drafted again with a change.
pub async fn plan(State(app): Shared, Json(by): Json<Agent>) -> Answer {
    work(app, move |app| {
        let w = Wizard::load(&app.dir);
        let before = Answers::load(&app.dir);
        let change = by.change.as_deref().map(|c| (&before, c));
        let reply = ask(&by.agent, &w.ask_plan(&app.dir, change), false)?;
        wizard::plan(&reply)?.save(&app.dir)?;
        let stage = Stage::Plan;
        let now = Wizard::load(&app.dir);
        Wizard { stage, ..now }.save(&app.dir)?;
        Ok(state(app))
    })
    .await
}

/// The example app in place of one to describe, made without an agent.
pub async fn example(State(app): Shared) -> Answer {
    work(app, |app| {
        proton_engine::new::new(&app.dir, None)?;
        app.reload();
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
pub struct Document {
    name: String,
}

/// Take a document into the project, for an app that begins from it.
pub async fn document(
    State(app): Shared,
    Query(of): Query<Document>,
    body: axum::body::Bytes,
) -> Answer {
    work(app, move |app| {
        // Its name alone: a document has no place of its own to say.
        let name = std::path::Path::new(&of.name).file_name();
        let name = name.context("a document needs a name")?;
        let name_s = name.to_string_lossy();
        anyhow::ensure!(!name_s.starts_with('.'), "`{name_s}` is hidden");
        let kind = std::path::Path::new(name).extension();
        let kind = kind.map(|k| k.to_string_lossy().to_lowercase());
        anyhow::ensure!(
            kind.is_some_and(|k| spec::KINDS.contains(&k.as_str())),
            "{name_s} is not a PDF, Markdown, Word (.docx) or text file"
        );
        let folder = app.dir.join(spec::SPEC);
        std::fs::create_dir_all(&folder)?;
        let file = folder.join(name);
        std::fs::write(&file, &body)?;
        let taken = spec::take(&app.dir, &[file])?;
        let mut w = Wizard::load(&app.dir);
        // One of the same name is replaced, with its text and what was said
        // of it.
        w.leave_out(&format!("{}/{name_s}", spec::SPEC));
        w.files.extend(taken.files);
        w.notes.extend(taken.notes);
        w.save(&app.dir)?;
        Ok(state(app))
    })
    .await
}

/// Leave a document out again.
pub async fn forget(State(app): Shared, Query(of): Query<Document>) -> Answer {
    work(app, move |app| {
        let mut w = Wizard::load(&app.dir);
        let file = format!("{}/{}", spec::SPEC, of.name);
        anyhow::ensure!(
            w.files.contains(&file),
            "there is no document `{}`",
            of.name
        );
        for f in w.leave_out(&file) {
            let _ = std::fs::remove_file(app.dir.join(f));
        }
        w.save(&app.dir)?;
        Ok(state(app))
    })
    .await
}

//! Agents without a terminal: each request is a turn, whose steps, checks and
//! end are known as they come. One runs at a time, and it can be undone.

use crate::api::{work, Answer, Shared};
use crate::asked::Task;
use crate::App;
use anyhow::{anyhow, ensure, Context as _, Result};
use axum::extract::{Path, State};
use axum::Json;
use proton_engine::review;
use proton_harness::event::Event;
use proton_harness::store::Store;
use proton_harness::turn::{self, Request};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};

/// How many turns a page is shown, the last ones.
const SHOWN: usize = 30;

/// The turn at work, by what stops it.
#[derive(Default)]
pub struct Turns(Mutex<Option<Arc<AtomicBool>>>);

impl Turns {
    fn now(&self) -> MutexGuard<'_, Option<Arc<AtomicBool>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn at_work(&self) -> bool {
        self.now().is_some()
    }

    /// Ask the turn at work to stop. It ends once its agent has.
    pub fn stop(&self) {
        if let Some(stop) = &*self.now() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// The turns, the oldest first, and what was said in each.
pub async fn list(State(app): Shared) -> Answer {
    work(app, |app| {
        let store = Store::of(&app.dir);
        store.settle()?;
        let waiting = store.waiting().map(|t| t.id);
        let mut turns = store.turns();
        turns.truncate(SHOWN);
        turns.reverse();
        let turns: Vec<Value> = turns
            .iter()
            .map(|t| json!({ "turn": t, "events": store.events(t.id) }))
            .collect();
        let working = app.turns.at_work();
        Ok(json!({ "working": working, "waiting": waiting, "turns": turns }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Asked {
    #[serde(flatten)]
    task: Task,
    kind: String,
    /// A turn whose conversation goes on.
    after: Option<u64>,
}

pub async fn ask(State(app): Shared, Json(asked): Json<Asked>) -> Answer {
    work(app, move |app| {
        // The screens stay as they are asked for until they are being made.
        let _held = matches!(asked.task, Task::BuildUi).then(|| app.screens());
        let prompt = asked.task.text(app)?;
        let id = begin(app, &asked, prompt)?;
        app.asked(&asked.task)?;
        Ok(json!({ "id": id }))
    })
    .await
}

/// Begin a turn, and give its number once it has one.
fn begin(app: &Arc<App>, asked: &Asked, prompt: String) -> Result<u64> {
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut now = app.turns.now();
        ensure!(now.is_none(), "an agent is at work on this project");
        // It would pass for the turn's work, and be undone with it.
        ensure!(
            app.terminals.at_work().is_empty(),
            "an agent is at work in a terminal: wait for it, or stop it"
        );
        *now = Some(stop.clone());
    }
    app.tell("turns", Value::Null);
    let (begun, id) = mpsc::channel();
    let (kind, after) = (asked.kind.clone(), asked.after);
    let said = asked.task.said();
    let app = app.clone();
    std::thread::spawn(move || {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tools = proton_engine::agent::tools()?;
            let checks = proton_engine::agent::Checks::new(&app.dir);
            let request = Request {
                asked: Some(&said),
                after,
                ..Request::new(&kind, &prompt)
            };
            let store = Store::of(&app.dir);
            turn::run(&store, &tools, &checks, &request, &stop, &mut |e| {
                if let Event::Started { turn, .. } = e {
                    let _ = begun.send(Ok(*turn));
                }
                app.tell("turns", Value::Null);
            })
        }));
        *app.turns.now() = None;
        // Heard only by one that never began.
        let why = match ended {
            Ok(Ok(_)) => None,
            Ok(Err(e)) => Some(e),
            Err(_) => Some(anyhow!("the turn broke off")),
        };
        if let Some(why) = why {
            let _ = begun.send(Err(why));
        }
        app.tell("turns", Value::Null);
    });
    id.recv().context("the turn broke off")?
}

pub async fn stop(State(app): Shared) -> Answer {
    work(app, |app| {
        app.turns.stop();
        Ok(Value::Null)
    })
    .await
}

/// Agree to what a turn did. What else is new in who may do what still waits.
pub async fn accept(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        let turn = Store::of(&app.dir).accept(id)?;
        // The turn no longer waits, whatever becomes of the review.
        app.tell("turns", Value::Null);
        let more = {
            let _one = app.accepting.lock().unwrap_or_else(|e| e.into_inner());
            review::accept_only(&app.dir, &turn.held)?
        };
        app.tell("review", Value::Null);
        Ok(json!({ "more": more }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Undo {
    /// Files changed since, too.
    #[serde(default)]
    force: bool,
}

/// Put the files back as they were before the last turn.
pub async fn undo(State(app): Shared, Path(id): Path<u64>, Json(how): Json<Undo>) -> Answer {
    work(app, move |app| {
        let back = Store::of(&app.dir).undo(id, how.force)?;
        app.reload();
        for what in ["turns", "screens", "review"] {
            app.tell(what, Value::Null);
        }
        Ok(json!({ "back": back }))
    })
    .await
}

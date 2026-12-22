//! Agents without a terminal: one turn at a time, checked, and undone on
//! request. The turns are kept with the project, so those taken with
//! `proton agent run` show here too.

use crate::api::{work, Answer, Shared};
use crate::asked::Task;
use crate::App;
use anyhow::{bail, Result};
use axum::extract::{Path, State};
use axum::Json;
use proton_engine::studio::agent::{installed, AGENTS};
use proton_harness::agents;
use proton_harness::event::Event;
use proton_harness::store::{Choose, Store};
use proton_harness::turn::{self, Request};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// The turn that runs, if one does.
#[derive(Default)]
pub struct Work(Mutex<Option<(Arc<AtomicBool>, JoinHandle<()>)>>);

impl Work {
    fn lock(&self) -> MutexGuard<'_, Option<(Arc<AtomicBool>, JoinHandle<()>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stop(&self) {
        if let Some((stop, _)) = &*self.lock() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Stop it, and wait until the agent is gone.
    pub fn end(&self) {
        self.stop();
        let work = self.lock().take();
        if let Some((_, thread)) = work {
            let _ = thread.join();
        }
    }
}

pub async fn turns(State(app): Shared) -> Answer {
    work(app, |app| {
        let store = Store::of(&app.dir);
        store.settle()?;
        let agents: Vec<Value> = AGENTS
            .iter()
            .map(|(label, kind)| {
                let installed = installed(kind);
                json!({ "kind": kind, "label": label, "installed": installed, "can": agents::can(kind) })
            })
            .collect();
        Ok(json!({ "agents": agents, "turns": store.turns(), "busy": store.busy() }))
    })
    .await
}

pub async fn turn(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        let store = Store::of(&app.dir);
        Ok(json!({ "turn": store.turn(id)?, "events": store.events(id) }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Run {
    #[serde(flatten)]
    task: Task,
    /// What the person sees that they asked.
    asked: String,
    agent: String,
    model: Option<String>,
    /// The turn it goes on from.
    after: Option<u64>,
}

/// Begin a turn. The answer names it; the rest is news.
pub async fn run(State(app): Shared, Json(run): Json<Run>) -> Answer {
    work(app, move |app| {
        // A conversation that goes on knows the project already.
        let prompt = match (&run.task, run.after) {
            (Task::Said { text }, Some(_)) => text.clone(),
            (task, _) => task.text(app)?,
        };
        let mut now = app.turns.lock();
        if now.as_ref().is_some_and(|(_, t)| !t.is_finished()) {
            bail!("an agent is at work already");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (begun, begins) = mpsc::channel::<Result<u64, String>>();
        let task = run.task.clone();
        let thread = std::thread::spawn({
            let (app, stop) = (app.clone(), stop.clone());
            move || {
                if let Err(e) = follow(&app, &run, &prompt, &stop, &begun) {
                    let _ = begun.send(Err(format!("{e:#}")));
                }
            }
        });
        *now = Some((stop, thread));
        drop(now);
        match begins.recv() {
            Ok(Ok(turn)) => {
                if let Task::Notes { ids } = &task {
                    proton_engine::ui::notes::taken(&app.dir, ids, turn)?;
                    app.tell("notes", Value::Null);
                }
                Ok(json!({ "turn": turn }))
            }
            Ok(Err(e)) => bail!(e),
            Err(_) => bail!("the turn did not begin"),
        }
    })
    .await
}

fn follow(
    app: &App,
    run: &Run,
    prompt: &str,
    stop: &AtomicBool,
    begun: &mpsc::Sender<Result<u64, String>>,
) -> Result<()> {
    let tools = proton_engine::agent::tools()?;
    let checks = proton_engine::agent::Checks::new(&app.dir);
    let request = Request {
        model: run.model.as_deref().filter(|m| !m.trim().is_empty()),
        asked: Some(&run.asked),
        after: run.after,
        within: Duration::from_secs(60 * 60),
        ..Request::new(&run.agent, prompt)
    };
    let (mut turn, mut n) = (0, 0);
    turn::run(
        &Store::of(&app.dir),
        &tools,
        &checks,
        &request,
        stop,
        &mut |e| {
            if let Event::Started { turn: id, .. } = e {
                turn = *id;
                let _ = begun.send(Ok(turn));
            }
            // `n` tells a page that has read some of them where this one goes.
            app.tell("agent", json!({ "turn": turn, "n": n, "event": e }));
            n += 1;
        },
    )?;
    Ok(())
}

pub async fn stop(State(app): Shared) -> Answer {
    work(app, |app| {
        app.turns.stop();
        Ok(Value::Null)
    })
    .await
}

pub async fn accept(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        Store::of(&app.dir).accept(id)?;
        app.tell("agent", Value::Null);
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
pub struct Undo {
    /// Files changed since the turn, too.
    #[serde(default)]
    force: bool,
}

pub async fn undo(State(app): Shared, Path(id): Path<u64>, Json(undo): Json<Undo>) -> Answer {
    work(app, move |app| {
        let files = Store::of(&app.dir).undo(id, undo.force)?;
        app.reload();
        app.tell("agent", Value::Null);
        Ok(json!({ "files": files.len() }))
    })
    .await
}

/// What an interrupted turn left, and who changed each file.
pub async fn recovery(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        Ok(json!({ "files": Store::of(&app.dir).recovery(id)? }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Recover {
    /// The files to put back; none, those surely the turn's.
    #[serde(default)]
    only: Vec<String>,
}

pub async fn recover(State(app): Shared, Path(id): Path<u64>, Json(r): Json<Recover>) -> Answer {
    work(app, move |app| {
        let choose = match r.only.is_empty() {
            true => Choose::Surely,
            false => Choose::Only(&r.only),
        };
        let files = Store::of(&app.dir).recover(id, choose)?;
        app.reload();
        app.tell("agent", Value::Null);
        Ok(json!({ "files": files.len() }))
    })
    .await
}

pub async fn unrecover(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        let files = Store::of(&app.dir).unrecover(id)?;
        app.reload();
        app.tell("agent", Value::Null);
        Ok(json!({ "files": files.len() }))
    })
    .await
}

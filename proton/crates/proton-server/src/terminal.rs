//! Agents in terminals: each runs on a pseudo-terminal of this server, and a
//! page draws it over a WebSocket. One outlives the page that shows it, so a
//! page that is loaded again finds it where it was.

use crate::api::{work, Answer, Error, Shared};
use crate::asked::Task;
use crate::App;
use anyhow::{anyhow, Context as _, Result};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::Json;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use proton_engine::studio::agent::{self, Begin, AGENTS};
use proton_engine::ui::notes;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use tokio::sync::broadcast::{self, error::RecvError};

/// How much of what a terminal printed is kept for a page that comes later.
const KEPT: usize = 512 * 1024;
/// The subprotocol of the sockets, beside the one that says the token.
const SPEAKS: &str = "proton.terminal";

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct Terminals {
    all: Mutex<BTreeMap<u64, Arc<Terminal>>>,
    next: AtomicU64,
}

impl Terminals {
    /// Hang up on every agent.
    pub fn end(&self) {
        for (_, t) in std::mem::take(&mut *lock(&self.all)) {
            t.end();
        }
    }
}

struct Terminal {
    kind: String,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    /// To what writes on the terminal, which may have to wait.
    typed: mpsc::Sender<Vec<u8>>,
    printed: Mutex<Printed>,
}

struct Printed {
    /// The end of it.
    kept: VecDeque<u8>,
    /// Closed when the program ended.
    live: Option<broadcast::Sender<Bytes>>,
}

impl Terminal {
    fn end(&self) {
        // Asks it to hang up, and ends it when it does not.
        let _ = lock(&self.child).kill();
    }

    fn print(&self, bytes: &[u8]) {
        let mut printed = lock(&self.printed);
        printed.kept.extend(bytes);
        let over = printed.kept.len().saturating_sub(KEPT);
        printed.kept.drain(..over);
        if let Some(live) = &printed.live {
            let _ = live.send(Bytes::copy_from_slice(bytes));
        }
    }

    /// What it printed, and what it will: nothing in between is lost.
    fn follow(&self) -> (Bytes, Option<broadcast::Receiver<Bytes>>) {
        let printed = lock(&self.printed);
        let kept: Vec<u8> = printed.kept.iter().copied().collect();
        (kept.into(), printed.live.as_ref().map(|l| l.subscribe()))
    }
}

fn size((cols, rows): (u16, u16)) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 1000),
        rows: rows.clamp(2, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

pub async fn list(State(app): Shared) -> Answer {
    let agents: Vec<Value> = AGENTS
        .iter()
        .map(|(label, kind)| {
            json!({ "kind": kind, "label": label, "installed": agent::installed(kind) })
        })
        .collect();
    let all = lock(&app.terminals.all);
    let open: Vec<Value> = all
        .iter()
        .map(|(id, t)| json!({ "id": id, "kind": t.kind }))
        .collect();
    Ok(Json(json!({ "agents": agents, "open": open })))
}

#[derive(Deserialize)]
pub struct Request {
    #[serde(flatten)]
    task: Task,
    /// The terminal that is asked; without one, `kind` is started.
    id: Option<u64>,
    kind: String,
    size: (u16, u16),
}

/// Ask an agent for something, in words of Proton's.
pub async fn ask(State(app): Shared, Json(r): Json<Request>) -> Answer {
    work(app, move |app| {
        let text = r.task.text(app)?;
        // An app is begun in a terminal of its own.
        let new_app = matches!(r.task, Task::NewApp);
        let there =
            r.id.filter(|_| !new_app)
                .and_then(|id| Some((id, lock(&app.terminals.all).get(&id)?.clone())));
        let id = match there {
            Some((id, t)) => {
                // Pasted, so that a line's end in it does not send it early.
                let typed = format!("\x1b[200~{text}\x1b[201~\r");
                t.typed
                    .send(typed.into_bytes())
                    .context("this agent has ended")?;
                id
            }
            None => open(
                app,
                Start {
                    kind: r.kind,
                    prompt: Some(text),
                    again: false,
                    agreed: new_app,
                    size: r.size,
                },
            )?,
        };
        if let Task::Notes { ids } = &r.task {
            notes::mark(&app.dir, ids, notes::State::Taken)?;
            app.tell("notes", Value::Null);
        }
        Ok(json!({ "id": id }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Start {
    kind: String,
    /// The first thing it is asked.
    prompt: Option<String>,
    /// Go on with the last conversation in this folder.
    #[serde(default, rename = "continue")]
    again: bool,
    /// The person agreed to the prompt as a plan to build.
    #[serde(skip)]
    agreed: bool,
    size: (u16, u16),
}

pub async fn start(State(app): Shared, Json(start): Json<Start>) -> Answer {
    work(app, move |app| Ok(json!({ "id": open(app, start)? }))).await
}

fn open(app: &Arc<App>, start: Start) -> Result<u64> {
    let known = AGENTS.iter().any(|(_, kind)| *kind == start.kind);
    anyhow::ensure!(known, "there is no agent `{}`", start.kind);
    let begin = match start.prompt.as_deref() {
        _ if start.again => Begin::Continue,
        Some(plan) if start.agreed => Begin::Build(plan),
        prompt => Begin::New(prompt),
    };
    let how = agent::command(&start.kind, &app.dir, begin).map_err(|e| anyhow!(e))?;
    let mut command = CommandBuilder::new(&how.program);
    command.args(&how.args);
    command.cwd(&how.cwd);
    for (name, value) in &how.env {
        command.env(name, value);
    }
    let pty = native_pty_system().openpty(size(start.size))?;
    let child = pty.slave.spawn_command(command);
    let child = child.with_context(|| format!("cannot start `{}`", start.kind))?;
    // Or reading would never end.
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader()?;
    let mut writer = pty.master.take_writer()?;
    let (typed, to_type) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for bytes in to_type {
            if writer.write_all(&bytes).is_err() {
                break;
            }
        }
    });
    let id = app.terminals.next.fetch_add(1, Ordering::Relaxed);
    let terminal = Arc::new(Terminal {
        kind: start.kind,
        master: Mutex::new(pty.master),
        child: Mutex::new(child),
        typed,
        printed: Mutex::new(Printed {
            kept: VecDeque::new(),
            live: Some(broadcast::channel(1024).0),
        }),
    });
    lock(&app.terminals.all).insert(id, terminal.clone());
    app.tell("terminals", Value::Null);
    let told = Arc::downgrade(app);
    std::thread::spawn(move || {
        let mut buffer = [0; 16 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut buffer) {
            terminal.print(&buffer[..n]);
        }
        let _ = lock(&terminal.child).wait();
        lock(&terminal.printed).live = None;
        if let Some(app) = told.upgrade() {
            lock(&app.terminals.all).remove(&id);
            app.tell("terminals", Value::Null);
        }
    });
    Ok(id)
}

pub async fn stop(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        let terminal = lock(&app.terminals.all).remove(&id);
        if let Some(t) = terminal {
            t.end();
            app.tell("terminals", Value::Null);
        }
        Ok(Value::Null)
    })
    .await
}

pub async fn attach(
    State(app): Shared,
    Path(id): Path<u64>,
    socket: WebSocketUpgrade,
) -> Result<Response, Error> {
    let terminal = lock(&app.terminals.all).get(&id).cloned();
    let terminal = terminal.context("this agent has ended")?;
    Ok(socket
        .protocols([SPEAKS])
        .on_upgrade(move |socket| show(terminal, socket)))
}

/// Bytes go both ways as they are; a page says its size as `[cols, rows]`.
async fn show(terminal: Arc<Terminal>, mut socket: WebSocket) {
    let (kept, live) = terminal.follow();
    if socket.send(Message::Binary(kept)).await.is_err() {
        return;
    }
    let Some(mut live) = live else { return };
    loop {
        tokio::select! {
            printed = live.recv() => match printed {
                Ok(bytes) => {
                    if socket.send(Message::Binary(bytes)).await.is_err() {
                        return;
                    }
                }
                // Too slow for it: the page comes again, and gets the end.
                Err(RecvError::Lagged(_) | RecvError::Closed) => return,
            },
            said = socket.recv() => match said {
                Some(Ok(Message::Binary(bytes))) => {
                    let _ = terminal.typed.send(bytes.to_vec());
                }
                Some(Ok(Message::Text(text))) => {
                    if let Ok(to) = serde_json::from_str(&text) {
                        let _ = lock(&terminal.master).resize(size(to));
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return,
            },
        }
    }
}

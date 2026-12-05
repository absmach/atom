//! The agent pane: one coding agent (Claude Code or Codex, as installed on
//! this machine) running in a pseudo-terminal in the project folder, with
//! Neutron's MCP server configured for that run only. Output streams to the
//! window as `agent-output` events; `agent-exit` says the agent ended.

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use serde_json::json;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

#[derive(Default)]
pub struct Agents {
    session: Mutex<Option<Session>>,
    next: AtomicU32,
}

struct Session {
    id: u32,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl Agents {
    pub fn stop(&self) {
        if let Some(mut s) = self.session.lock().expect("agent lock").take() {
            let _ = s.child.kill();
        }
    }
}

#[derive(Clone, Serialize)]
struct Output {
    id: u32,
    data: String,
}

/// Find a program on PATH, or where per-user installs usually put it: an
/// app started from the desktop often has a shorter PATH than a shell.
fn find(program: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(h) = &home {
        for d in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin"] {
            dirs.push(h.join(d));
        }
    }
    dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    dirs.into_iter()
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

/// The agent's command line, with Neutron's MCP server for this project.
/// Claude Code gets Neutron's plugin (the Cedar skill and the MCP server,
/// run by this binary); Codex gets the MCP server.
fn command(kind: &str, dir: &Path, plugin: &Path) -> Result<CommandBuilder, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, dir) = (exe.display().to_string(), dir.display().to_string());
    let program = match kind {
        "claude" | "codex" => find(kind).ok_or_else(|| {
            format!("`{kind}` is not installed, or not on PATH or in ~/.local/bin")
        })?,
        other => return Err(format!("unknown agent `{other}`")),
    };
    let mut cmd = CommandBuilder::new(program);
    if kind == "claude" && plugin.join(".claude-plugin/plugin.json").exists() {
        cmd.arg("--plugin-dir");
        cmd.arg(plugin);
        cmd.env("NEUTRON_BIN", &exe);
    } else if kind == "claude" {
        let config =
            json!({ "mcpServers": { "neutron": { "command": exe, "args": ["mcp", dir] } } });
        cmd.args(["--mcp-config".to_string(), config.to_string()]);
    } else {
        // `-c key=value` takes TOML values; JSON strings and arrays of
        // strings are valid TOML.
        cmd.args([
            "-c".to_string(),
            format!("mcp_servers.neutron.command={}", json!(exe)),
            "-c".to_string(),
            format!("mcp_servers.neutron.args={}", json!(["mcp", dir])),
        ]);
    }
    cmd.cwd(&dir);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    Ok(cmd)
}

#[tauri::command]
pub fn agent_start(
    app: AppHandle,
    agents: State<'_, Agents>,
    project: State<'_, crate::project::Current>,
    kind: String,
    cols: u16,
    rows: u16,
) -> Result<u32, String> {
    agents.stop();
    let cmd = command(&kind, &project.dir(), &project.plugin)?;
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let id = agents.next.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        // Bytes of a UTF-8 character split across two reads.
        let mut carry: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    carry.extend_from_slice(&buf[..n]);
                    let keep = match std::str::from_utf8(&carry) {
                        Ok(_) => 0,
                        Err(e) if e.error_len().is_none() => carry.len() - e.valid_up_to(),
                        Err(_) => 0,
                    };
                    let rest = carry.split_off(carry.len() - keep);
                    let data = String::from_utf8_lossy(&carry).into_owned();
                    carry = rest;
                    let _ = app.emit("agent-output", Output { id, data });
                }
            }
        }
        let _ = app.emit("agent-exit", id);
    });
    *agents.session.lock().expect("agent lock") = Some(Session {
        id,
        master: pair.master,
        writer,
        child,
    });
    Ok(id)
}

fn with_session<T>(
    agents: &Agents,
    id: u32,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    match agents.session.lock().expect("agent lock").as_mut() {
        Some(s) if s.id == id => f(s),
        _ => Err("the agent is not running".into()),
    }
}

#[tauri::command]
pub fn agent_write(agents: State<'_, Agents>, id: u32, data: String) -> Result<(), String> {
    with_session(&agents, id, |s| {
        s.writer
            .write_all(data.as_bytes())
            .and_then(|_| s.writer.flush())
            .map_err(|e| e.to_string())
    })
}

#[tauri::command]
pub fn agent_resize(
    agents: State<'_, Agents>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    with_session(&agents, id, |s| {
        s.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())
    })
}

#[tauri::command]
pub fn agent_stop(agents: State<'_, Agents>) {
    agents.stop();
}

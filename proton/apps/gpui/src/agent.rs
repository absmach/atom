//! The agent pane: Claude Code or Codex, as installed on this machine, in a
//! terminal in the project folder, with Proton's tools configured for that
//! run only (nothing is written to their settings).

use crate::new_app::{NewAppForm, StartFromSpec, StartNewApp};
use crate::terminal::{Command, TerminalEvent, TerminalView};
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    select::{Select, SelectState},
    theme::ActiveTheme as _,
    IndexPath, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const AGENTS: [(&str, &str); 2] = [("Claude Code", "claude"), ("Codex", "codex")];

/// How long an agent may take to start on a request.
const TAKES_UP: Duration = Duration::from_secs(15);

pub enum AgentEvent {
    /// Fold the pane to its strip; the agent keeps running.
    Fold,
    /// The agent started (true) or stopped or ended (false).
    Running(bool),
    /// The agent took up a task (true), or is done or waits for an answer
    /// (false).
    Working(bool),
}

impl EventEmitter<AgentEvent> for AgentPane {}

pub struct AgentPane {
    workspace: Entity<Workspace>,
    kind: Entity<SelectState<Vec<SharedString>>>,
    /// The questions shown in a folder with no app yet.
    new_app: Entity<NewAppForm>,
    terminal: Option<Entity<TerminalView>>,
    message: Option<SharedString>,
    working: bool,
    /// Set from a request until the agent takes it up.
    _asked: Option<Task<()>>,
    _new_app: [Subscription; 2],
    _subs: Vec<Subscription>,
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

pub fn installed(program: &str) -> bool {
    find(program).is_some()
}

/// The agent's command line. Claude Code gets Proton's plugin (the Cedar
/// skills and the MCP server, run by this binary); Codex gets the MCP server.
/// A `prompt` is the first thing the agent is asked.
fn command(kind: &str, dir: &Path, prompt: Option<&str>) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, dir_s) = (exe.display().to_string(), dir.display().to_string());
    let program = find(kind)
        .ok_or_else(|| format!("`{kind}` is not installed, or not on PATH or in ~/.local/bin"))?;
    let plugin = proton_cli::studio::plugin_dir();
    let mut env = HashMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]);
    let mut args = if kind == "claude" && plugin.join(".claude-plugin/plugin.json").exists() {
        env.insert("PROTON_BIN".into(), exe);
        vec!["--plugin-dir".to_string(), plugin.display().to_string()]
    } else if kind == "claude" {
        let config =
            json!({ "mcpServers": { "proton": { "command": exe, "args": ["mcp", dir_s] } } });
        vec!["--mcp-config".to_string(), config.to_string()]
    } else {
        // `-c key=value` takes TOML values; JSON strings and arrays of
        // strings are valid TOML.
        vec![
            "-c".to_string(),
            format!("mcp_servers.proton.command={}", json!(exe)),
            "-c".to_string(),
            format!("mcp_servers.proton.args={}", json!(["mcp", dir_s])),
        ]
    };
    // After `--`, so that no option before it takes the prompt as its value.
    args.extend(prompt.into_iter().flat_map(|p| ["--".into(), p.into()]));
    Ok(Command {
        program: program.display().to_string(),
        args,
        cwd: dir.to_path_buf(),
        env,
    })
}

/// Whether an agent that names its window `title` is at work: Claude Code and
/// Codex both begin the name with a spinner then, and only then.
fn at_work(title: &str) -> bool {
    title
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{2800}'..='\u{28ff}' | '◐'..='◓'))
}

impl AgentPane {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let labels: Vec<SharedString> = AGENTS.iter().map(|(l, _)| (*l).into()).collect();
        let first = AGENTS.iter().position(|(_, p)| installed(p)).unwrap_or(0);
        let kind = cx.new(|cx| SelectState::new(labels, Some(IndexPath::new(first)), window, cx));
        let dir = workspace.read(cx).dir.clone();
        let new_app = cx.new(|cx| NewAppForm::new(dir, kind.clone(), window, cx));
        let started = cx.subscribe_in(&new_app, window, |this, _, _: &StartNewApp, window, cx| {
            let dir = this.workspace.read(cx).dir.clone();
            let text = crate::agent_context::new_app(&dir, &proton_cli::studio::plugin_dir());
            this.start(Some(&text), window, cx);
        });
        let from_spec = cx.subscribe_in(
            &new_app,
            window,
            |this, _, spec: &StartFromSpec, window, cx| {
                let dir = this.workspace.read(cx).dir.clone();
                let plugin = proton_cli::studio::plugin_dir();
                let text = crate::agent_context::from_spec(&dir, &plugin, &spec.0);
                this.start(Some(&text), window, cx);
            },
        );
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            kind,
            new_app,
            terminal: None,
            message: None,
            working: false,
            _asked: None,
            _new_app: [started, from_spec],
            _subs: Vec::new(),
        }
    }

    fn start(&mut self, prompt: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let label = self
            .kind
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let kind = AGENTS
            .iter()
            .find(|(l, _)| *l == label.as_ref())
            .map_or("claude", |a| a.1);
        let dir = self.workspace.read(cx).dir.clone();
        let started = command(kind, &dir, prompt).and_then(|c| {
            crate::terminal::start(c).map_err(|e| format!("cannot start `{kind}`: {e}"))
        });
        match started {
            Ok(started) => {
                let t = cx.new(|cx| TerminalView::new(started, cx));
                let sub =
                    cx.subscribe_in(
                        &t,
                        window,
                        |this, _, ev: &TerminalEvent, window, cx| match ev {
                            TerminalEvent::Exited => {
                                this.message = Some("The agent ended.".into());
                                this.set_working(false, cx);
                                cx.emit(AgentEvent::Running(false));
                                cx.notify();
                            }
                            TerminalEvent::Title(title) => {
                                let working = at_work(title);
                                // Until it takes a request up, its name says idle.
                                if working || this._asked.is_none() {
                                    // Done while you were elsewhere: say so.
                                    if this.working && !working && !window.is_window_active() {
                                        window.request_attention();
                                    }
                                    this.set_working(working, cx);
                                }
                            }
                            TerminalEvent::Bell => {
                                if !window.is_window_active() {
                                    window.request_attention();
                                }
                            }
                        },
                    );
                window.focus(&t.focus_handle(cx), cx);
                self._subs = vec![sub];
                self.terminal = Some(t);
                self.message = None;
                cx.emit(AgentEvent::Running(true));
            }
            Err(e) => self.message = Some(e.into()),
        }
        cx.notify();
    }

    fn set_working(&mut self, working: bool, cx: &mut Context<Self>) {
        self._asked = None;
        if self.working != working {
            self.working = working;
            cx.emit(AgentEvent::Working(working));
        }
    }

    /// Hand the agent a request: typed and sent when it is running, the first
    /// thing it is asked when it is not.
    pub fn ask(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.as_ref().is_none_or(|t| t.read(cx).exited) {
            self.stop(cx);
            self.start(Some(text), window, cx);
        } else if let Some(t) = &self.terminal {
            let t = t.read(cx);
            t.paste(text);
            t.write(b"\r".as_slice());
        }
        if self.terminal.is_none() {
            return;
        }
        // At work from now; but an agent that does not say so is not for ever.
        self.set_working(true, cx);
        self._asked = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TAKES_UP).await;
            let _ = this.update(cx, |this, cx| this.set_working(false, cx));
        }));
    }

    /// Stop the agent; dropping the terminal hangs up on it.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.terminal.take().is_some() {
            cx.emit(AgentEvent::Running(false));
        }
        self._subs.clear();
        self.set_working(false, cx);
        cx.notify();
    }
}

impl Render for AgentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let running = self.terminal.is_some();
        let empty = self.workspace.read(cx).is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().font_weight(FontWeight::BOLD).child("Agent"))
                    // The questions pick the agent themselves.
                    .when(running || !empty, |d| {
                        d.child(div().w(px(150.)).child(Select::new(&self.kind).small()))
                    })
                    .when(!running && !empty, |d| {
                        d.child(Button::new("start").tooltip("Start the agent in the project folder, with Proton's tools").primary().small().label("Start").on_click(
                            cx.listener(|this, _, window, cx| this.start(None, window, cx)),
                        ))
                    })
                    .when(running, |d| {
                        d.child(Button::new("restart").tooltip(if empty { "Stop the agent and go back to your answers" } else { "Stop the agent and start a new run" }).ghost().small().label(if empty { "Back to the questions" } else { "Restart" }).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.stop(cx);
                                // With no app yet, stopping shows the questions again.
                                if !this.workspace.read(cx).is_empty() {
                                    this.start(None, window, cx);
                                }
                            }),
                        ))
                    })
                    .child(div().flex_1())
                    .child(Button::new("fold").tooltip("Fold this pane; the agent keeps running. Click the strip to open it again").ghost().small().icon(IconName::PanelRightClose).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(AgentEvent::Fold)),
                    )),
            )
            .when_some(self.message.clone(), |d, m| {
                d.child(div().px_2().py_1().text_sm().text_color(theme.warning).child(m))
            })
            .child(div().flex_1().min_h_0().map(|d| match &self.terminal {
                Some(t) => d.child(t.clone()),
                None if empty => d.child(self.new_app.clone()),
                None => d.p_3().text_sm().text_color(theme.muted_foreground).child(
                    "Start Claude Code or Codex in the project folder. It gets Proton's \
                     MCP tools for this run (Claude Code also the Cedar skill); its edits \
                     reload the model and proofs here.",
                ),
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::at_work;

    #[test]
    fn the_window_name_tells_an_agent_at_work() {
        for name in ["◐ Claude Code", "◑ Claude Code", "⠋ app", "⠂ Build the UI"] {
            assert!(at_work(name), "{name}");
        }
        for name in ["✳ Claude Code", "Claude Code", "app", ""] {
            assert!(!at_work(name), "{name}");
        }
    }
}

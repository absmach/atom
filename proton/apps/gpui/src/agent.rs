//! The agent pane: Claude Code or Codex, as installed on this machine, in a
//! terminal in the project folder, with Proton's tools configured for that
//! run only (nothing is written to their settings). Claude Code loads Proton's
//! plugin for the run; Codex has no such option, so Proton's skills are linked
//! into the project's `.agents/skills`, where Codex finds them.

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
    /// Move the agents into a window of their own (true), or back (false).
    PopOut(bool),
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
    /// The agents running here, each in a tab; requests go to the one shown.
    sessions: Vec<Session>,
    shown: usize,
    message: Option<SharedString>,
    /// Shown in a window of its own, not beside the project.
    pub popped: bool,
    /// Whether any agent is at work, as last told.
    working: bool,
    _new_app: [Subscription; 2],
}

struct Session {
    terminal: Entity<TerminalView>,
    /// The agent's name for itself, or the program's.
    title: SharedString,
    working: bool,
    /// Set from a request until the agent takes it up.
    asked: Option<Task<()>>,
    _sub: Subscription,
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
/// How a session begins: afresh, maybe with a first request, or where the
/// last conversation in the folder left off.
#[derive(Clone, Copy)]
enum Begin<'a> {
    New(Option<&'a str>),
    Continue,
}

fn command(kind: &str, dir: &Path, begin: Begin) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, dir_s) = (exe.display().to_string(), dir.display().to_string());
    let program = find(kind)
        .ok_or_else(|| format!("`{kind}` is not installed, or not on PATH or in ~/.local/bin"))?;
    let plugin = proton_cli::studio::plugin_dir();
    let mut env = HashMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]);
    let has_plugin = plugin.join(".claude-plugin/plugin.json").exists();
    if kind == "codex" {
        link_skills(dir, &plugin.join("skills"))
            .map_err(|e| format!("cannot link Proton's skills into {SKILLS}: {e}"))?;
    }
    if kind == "claude" && has_plugin {
        env.insert("PROTON_BIN".into(), exe.clone());
    }
    Ok(Command {
        program: program.display().to_string(),
        args: args(
            kind,
            begin,
            &exe,
            &dir_s,
            has_plugin.then_some(plugin.as_path()),
        ),
        cwd: dir.to_path_buf(),
        env,
    })
}

/// Where Codex looks for a project's own skills.
const SKILLS: &str = ".agents/skills";

/// Link each of Proton's skills into the project's [`SKILLS`], and keep the
/// links out of git: they point into this machine's install. A skill of the
/// project's own by the same name is left alone.
fn link_skills(dir: &Path, skills: &Path) -> std::io::Result<()> {
    let into = dir.join(SKILLS);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(skills)? {
        let from = entry?.path();
        let Some(name) = from.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !from.join("SKILL.md").is_file() {
            continue;
        }
        std::fs::create_dir_all(&into)?;
        let link = into.join(name);
        match std::fs::symlink_metadata(&link) {
            Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&link)?,
            Ok(_) => continue,
            Err(_) => {}
        }
        link_dir(&from, &link)?;
        names.push(name.to_string());
    }
    if names.is_empty() {
        return Ok(());
    }
    names.sort();
    let ignore = format!(
        "# Proton Studio links its skills here for Codex; they point into this machine's install.\n{}\n",
        names.join("\n")
    );
    let path = into.join(".gitignore");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(&ignore) {
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        let own = kept
            .lines()
            .filter(|l| !l.starts_with('#') && !names.iter().any(|n| n == l));
        let own: Vec<&str> = own.filter(|l| !l.is_empty()).collect();
        let text = if own.is_empty() {
            ignore
        } else {
            format!("{}\n{ignore}", own.join("\n"))
        };
        std::fs::write(path, text)?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_dir(from: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, link)
}

#[cfg(windows)]
fn link_dir(from: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(from, link)
}

/// The agent's arguments: Proton's tools for this run (Claude Code's plugin
/// when there is one), and how the session begins.
fn args(kind: &str, begin: Begin, exe: &str, dir: &str, plugin: Option<&Path>) -> Vec<String> {
    // Codex resumes with a command of its own, which takes the options too.
    let mut args = match (kind, begin) {
        ("codex", Begin::Continue) => vec!["resume".to_string(), "--last".to_string()],
        ("claude", Begin::Continue) => vec!["--continue".to_string()],
        _ => Vec::new(),
    };
    args.extend(if let (Some(plugin), "claude") = (plugin, kind) {
        vec!["--plugin-dir".to_string(), plugin.display().to_string()]
    } else if kind == "claude" {
        let config =
            json!({ "mcpServers": { "proton": { "command": exe, "args": ["mcp", dir] } } });
        vec!["--mcp-config".to_string(), config.to_string()]
    } else {
        // `-c key=value` takes TOML values; JSON strings and arrays of
        // strings are valid TOML.
        vec![
            "-c".to_string(),
            format!("mcp_servers.proton.command={}", json!(exe)),
            "-c".to_string(),
            format!("mcp_servers.proton.args={}", json!(["mcp", dir])),
        ]
    });
    // After `--`, so that no option before it takes the prompt as its value.
    if let Begin::New(Some(p)) = begin {
        args.extend(["--".into(), p.into()]);
    }
    args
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
        let subs = Self::listen(&new_app, window, cx);
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            kind,
            new_app,
            sessions: Vec::new(),
            shown: 0,
            message: None,
            popped: false,
            working: false,
            _new_app: subs,
        }
    }

    /// What the new-app form asks for, heard in `window`.
    fn listen(
        new_app: &Entity<NewAppForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        let started = cx.subscribe_in(new_app, window, |this, _, _: &StartNewApp, window, cx| {
            let dir = this.workspace.read(cx).dir.clone();
            let text = crate::agent_context::new_app(&dir, &proton_cli::studio::plugin_dir());
            this.start(Some(&text), window, cx);
        });
        let from_spec = cx.subscribe_in(
            new_app,
            window,
            |this, _, spec: &StartFromSpec, window, cx| {
                let dir = this.workspace.read(cx).dir.clone();
                let plugin = proton_cli::studio::plugin_dir();
                let text = crate::agent_context::from_spec(&dir, &plugin, &spec.0);
                this.start(Some(&text), window, cx);
            },
        );
        [started, from_spec]
    }

    /// Whether no agent runs.
    pub fn idle(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Shown now in `window`: what the agents and the form say is heard
    /// there, so focus, attention and new tabs go to the window they are in.
    pub fn move_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._new_app = Self::listen(&self.new_app.clone(), window, cx);
        for i in 0..self.sessions.len() {
            let t = self.sessions[i].terminal.clone();
            self.sessions[i]._sub = Self::watch(&t, window, cx);
        }
    }

    fn start(&mut self, prompt: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.open(Begin::New(prompt), window, cx);
    }

    /// Start an agent of the chosen kind in a new tab, and show it.
    fn open(&mut self, begin: Begin, window: &mut Window, cx: &mut Context<Self>) {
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
        let started = command(kind, &dir, begin).and_then(|c| {
            crate::terminal::start(c).map_err(|e| format!("cannot start `{kind}`: {e}"))
        });
        let started = match started {
            Ok(started) => started,
            Err(e) => {
                self.message = Some(e.into());
                cx.notify();
                return;
            }
        };
        let t = cx.new(|cx| TerminalView::new(started, cx));
        let sub = Self::watch(&t, window, cx);
        window.focus(&t.focus_handle(cx), cx);
        let first = self.sessions.is_empty();
        self.sessions.push(Session {
            terminal: t,
            title: label,
            working: false,
            asked: None,
            _sub: sub,
        });
        self.shown = self.sessions.len() - 1;
        self.message = None;
        if first {
            cx.emit(AgentEvent::Running(true));
        }
        cx.notify();
    }

    /// What terminal `t` says, heard in `window`.
    fn watch(
        t: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(t, window, |this, t, ev: &TerminalEvent, window, cx| {
            let Some(i) = this.sessions.iter().position(|s| s.terminal == *t) else {
                return;
            };
            match ev {
                TerminalEvent::Exited => this.close(i, window, cx),
                TerminalEvent::Title(title) => {
                    let working = at_work(title);
                    let s = &mut this.sessions[i];
                    let name = title.trim_start_matches(|c: char| !c.is_alphanumeric());
                    if !name.is_empty() {
                        s.title = name.to_string().into();
                    }
                    // Until it takes a request up, its name says idle.
                    if working || s.asked.is_none() {
                        // Done while you were elsewhere: say so.
                        if s.working && !working && !window.is_window_active() {
                            window.request_attention();
                        }
                        this.set_working(i, working, cx);
                    }
                }
                TerminalEvent::Bell => {
                    if !window.is_window_active() {
                        window.request_attention();
                    }
                }
            }
        })
    }

    fn set_working(&mut self, i: usize, working: bool, cx: &mut Context<Self>) {
        if let Some(s) = self.sessions.get_mut(i) {
            s.asked = None;
            s.working = working;
        }
        let any = self.sessions.iter().any(|s| s.working);
        if self.working != any {
            self.working = any;
            cx.emit(AgentEvent::Working(any));
        }
    }

    /// Hand the agent shown a request: typed and sent when it is running,
    /// the first thing it is asked when none is.
    pub fn ask(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.sessions.get(self.shown) {
            Some(s) => {
                let t = s.terminal.read(cx);
                t.paste(text);
                t.write(b"\r".as_slice());
            }
            None => self.start(Some(text), window, cx),
        }
        let i = self.shown;
        if i >= self.sessions.len() {
            return;
        }
        // At work from now; but an agent that does not say so is not for ever.
        self.set_working(i, true, cx);
        let t = self.sessions[i].terminal.clone();
        self.sessions[i].asked = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TAKES_UP).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(i) = this.sessions.iter().position(|s| s.terminal == t) {
                    this.set_working(i, false, cx);
                }
            });
        }));
    }

    /// Close a tab; dropping its terminal hangs up on the agent.
    fn close(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.sessions.len() {
            return;
        }
        self.sessions.remove(i);
        if self.shown >= i && self.shown > 0 {
            self.shown -= 1;
        }
        self.set_working(usize::MAX, false, cx);
        if self.sessions.is_empty() {
            cx.emit(AgentEvent::Running(false));
        } else {
            let t = &self.sessions[self.shown].terminal;
            window.focus(&t.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .overflow_x_hidden()
            .children(self.sessions.iter().enumerate().map(|(i, s)| {
                let on = i == self.shown;
                div()
                    .id(("agent-tab", i))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_2()
                    .rounded_md()
                    .text_sm()
                    .max_w(px(220.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme.secondary).text_color(theme.link))
                    .hover(|d| d.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.shown = i;
                        let t = &this.sessions[i].terminal;
                        window.focus(&t.focus_handle(cx), cx);
                        cx.notify();
                    }))
                    .when(s.working, |d| {
                        d.child(div().text_color(theme.warning).child("●"))
                    })
                    .child(div().truncate().child(s.title.clone()))
                    .child(
                        Button::new(("close-agent", i))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Stop this agent and close its tab")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close(i, window, cx);
                                cx.stop_propagation();
                            })),
                    )
            }))
    }
}

impl Render for AgentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let running = !self.sessions.is_empty();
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
                    // In a folder with no app yet, the questions start it.
                    .when(running || !empty, |d| {
                        d.child(Button::new("agent-new").tooltip("Start a new conversation with the agent in the project folder, with Proton's tools").primary().small().label(if running { "New" } else { "Start" }).on_click(
                            cx.listener(|this, _, window, cx| this.start(None, window, cx)),
                        ))
                        .child(Button::new("agent-continue").tooltip("Go on with the last conversation in this folder, as the agent's own --continue does").ghost().small().label("Continue").on_click(
                            cx.listener(|this, _, window, cx| this.open(Begin::Continue, window, cx)),
                        ))
                    })
                    .child(div().flex_1())
                    .child(Button::new("pop").ghost().small().map(|b| if self.popped {
                        b.label("Back into Studio").tooltip("Put the agents back beside the project; they keep running")
                    } else {
                        b.label("Pop out").tooltip("Move the agents into a window of their own; they keep running")
                    }).on_click(cx.listener(|this, _, _, cx| cx.emit(AgentEvent::PopOut(!this.popped)))))
                    .when(!self.popped, |d| d.child(Button::new("fold").tooltip("Fold this pane; the agent keeps running. Click the strip to open it again").ghost().small().icon(IconName::PanelRightClose).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(AgentEvent::Fold)),
                    ))),
            )
            .when_some(self.message.clone(), |d, m| {
                d.child(div().px_2().py_1().text_sm().text_color(theme.warning).child(m))
            })
            .when(running, |d| d.child(self.tabs(cx)))
            .child(div().flex_1().min_h_0().map(|d| match self.sessions.get(self.shown) {
                Some(s) => d.child(s.terminal.clone()),
                None if empty => d.child(self.new_app.clone()),
                None => d.p_3().text_sm().text_color(theme.muted_foreground).child(
                    "Start Claude Code or Codex in the project folder, with your own \
                     settings, skills and plugins, plus Proton's MCP tools and skills; its \
                     edits reload the model and proofs here.",
                ),
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{args, at_work, link_skills, Begin, SKILLS};
    use std::path::Path;

    #[test]
    fn codex_finds_proton_skills_in_the_project() {
        let plugin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/skills");
        let dir = std::env::temp_dir().join(format!("proton-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let own = dir.join(SKILLS).join("proton-cedar");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(dir.join(SKILLS).join(".gitignore"), "mine\n").unwrap();
        for _ in 0..2 {
            link_skills(&dir, &plugin).unwrap();
        }
        let linked = dir.join(SKILLS).join("proton-new-app");
        assert!(std::fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert!(linked.join("SKILL.md").is_file());
        assert!(
            !std::fs::symlink_metadata(&own).unwrap().is_symlink(),
            "its own stays"
        );
        let ignore = std::fs::read_to_string(dir.join(SKILLS).join(".gitignore")).unwrap();
        assert!(ignore.starts_with("mine\n# Proton"), "{ignore}");
        assert!(ignore.contains("\nproton-new-app\n"), "{ignore}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_agent_continues_or_begins_with_a_request() {
        let plugin = Some(Path::new("/p"));
        let claude = |b| args("claude", b, "/bin/ps", "/app", plugin);
        assert_eq!(
            claude(Begin::Continue),
            ["--continue", "--plugin-dir", "/p"]
        );
        assert_eq!(
            claude(Begin::New(Some("hi"))),
            ["--plugin-dir", "/p", "--", "hi"]
        );
        let codex = args("codex", Begin::Continue, "/bin/ps", "/app", None);
        assert_eq!(&codex[..3], ["resume", "--last", "-c"]);
        assert!(codex[5].ends_with(r#"["mcp","/app"]"#), "{codex:?}");
        let bare = args("claude", Begin::New(None), "/bin/ps", "/app", None);
        assert_eq!(bare[0], "--mcp-config");
    }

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

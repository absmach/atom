//! The agent pane: Claude Code or Codex, as installed on this machine, in a
//! terminal in the project folder, with Proton's tools configured for that
//! run only (nothing is written to their settings). Claude Code loads Proton's
//! plugin for the run; Codex has no such option, so Proton's skills are linked
//! into the project's `.agents/skills`, where Codex finds them.

use crate::new_app::{NewAppForm, StartFromSpec, StartNewApp};
use crate::terminal::{TerminalEvent, TerminalView};
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    select::{Select, SelectState},
    theme::ActiveTheme as _,
    IndexPath, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_studio::agent::{at_work, command, installed, Begin, AGENTS};
use proton_studio::brief;
use std::time::Duration;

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
            let text = brief::new_app(&dir, &proton_cli::studio::plugin_dir());
            this.start(Some(&text), window, cx);
        });
        let from_spec = cx.subscribe_in(
            new_app,
            window,
            |this, _, spec: &StartFromSpec, window, cx| {
                let dir = this.workspace.read(cx).dir.clone();
                let plugin = proton_cli::studio::plugin_dir();
                let text = brief::from_spec(&dir, &plugin, &spec.0);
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

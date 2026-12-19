//! The Run view: the app on Atom, with a database of its own, started again
//! whenever the project changes and would work; and the people to sign in to
//! Atom's console as.

use crate::next::Running;
use crate::workspace::Workspace;
use futures::StreamExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::run::database::{Person, FILE, PASSWORD};
use proton_cli::run::{sign_in_url, Event, Options, Runner};
use std::collections::VecDeque;

const LOG_LINES: usize = 200;

enum Console {
    Starting,
    Ready(String),
    Missing(String),
}

pub struct RunView {
    workspace: Entity<Workspace>,
    runner: Option<Runner>,
    /// What Atom does: starting, running at an address, or why not.
    state: Option<Event>,
    console: Console,
    people: Vec<Person>,
    log: VecDeque<String>,
    show_log: bool,
    /// Reset was clicked once: the next click does it.
    confirm_reset: bool,
    _events: Option<Task<()>>,
    _ended: [Subscription; 2],
}

impl RunView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        // Quitting waits for Atom to finish, which no background task could.
        let quit = cx.on_app_quit(|this: &mut Self, _| {
            drop(this.runner.take());
            async {}
        });
        // Closing one window of several must not hold up the others.
        let closed = cx.on_release(|this, cx| {
            let runner = this.runner.take();
            cx.background_spawn(async move { drop(runner) }).detach();
        });
        Self {
            workspace,
            runner: None,
            state: None,
            console: Console::Starting,
            people: Vec::new(),
            log: VecDeque::new(),
            show_log: false,
            confirm_reset: false,
            _events: None,
            _ended: [quit, closed],
        }
    }

    pub fn running(&self) -> Running {
        match &self.state {
            Some(Event::Starting) => Running::Starting,
            Some(Event::Running(_)) => Running::Yes,
            Some(Event::Kept(_)) => Running::Behind,
            Some(Event::Failed(why)) => Running::Failed(why.clone()),
            _ => Running::No,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        self.state = Some(Event::Starting);
        self.console = Console::Starting;
        self.people.clear();
        self.log.clear();
        match Runner::start(&dir, Options::default(), move |e| {
            let _ = tx.unbounded_send(e);
        }) {
            Ok(r) => self.runner = Some(r),
            Err(e) => self.state = Some(Event::Failed(format!("{e:#}"))),
        }
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Some(e) = rx.next().await {
                if this.update(cx, |v, cx| v.hear(e, cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn hear(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::People(p) => self.people = p,
            Event::Console(url) => self.console = Console::Ready(url),
            Event::NoConsole(why) => self.console = Console::Missing(why),
            Event::Log(line) => {
                self.log.push_back(line);
                if self.log.len() > LOG_LINES {
                    self.log.pop_front();
                }
            }
            Event::Starting | Event::Running(_) | Event::Kept(_) | Event::Failed(_) => {
                self.state = Some(e);
            }
        }
        cx.notify();
    }

    /// Stop Atom and the console, off the UI thread: they get a moment to
    /// finish.
    fn stop(&mut self, cx: &mut Context<Self>) {
        let runner = self.runner.take();
        self.state = None;
        self._events = None;
        self.confirm_reset = false;
        cx.background_spawn(async move { drop(runner) }).detach();
        cx.notify();
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let asked = self.confirm_reset;
        let row = div().flex().gap_2();
        if self.runner.is_none() {
            return row.child(
                Button::new("run")
                    .primary()
                    .label("Run the app")
                    .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
            );
        }
        row.child(
            Button::new("stop")
                .outline()
                .label("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
        )
        .child(
            Button::new("reset-run")
                .map(|b| if asked { b.danger() } else { b.outline() })
                .label(if asked {
                    "Wipe every row? Click again"
                } else {
                    "Reset and reseed"
                })
                .tooltip("Build the run's database anew from the migrations and seeds")
                .disabled(matches!(self.state, Some(Event::Starting)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_reset = !this.confirm_reset;
                    if let Some(r) = this.runner.as_ref().filter(|_| !this.confirm_reset) {
                        r.reset();
                    }
                    cx.notify();
                })),
        )
    }

    fn status(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let (color, title, detail) = match &self.state {
            Some(Event::Running(url)) => (
                theme.success,
                "Running",
                format!("Atom at {url}. Save a change and it starts again with it."),
            ),
            Some(Event::Kept(why)) => (
                theme.warning,
                "Running the last version that works",
                why.clone(),
            ),
            Some(Event::Failed(why)) => (theme.danger, "Not running", why.clone()),
            Some(Event::Starting) => (theme.warning, "Starting…", String::new()),
            _ => (
                theme.muted_foreground,
                "Not running",
                format!(
                    "Run Atom on this project, with the rows of seeds/sqlite in a database of \
                     its own ({FILE}), and sign in to its console as anyone there."
                ),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(color).child("●"))
                    .child(div().font_weight(FontWeight::BOLD).child(title)),
            )
            .when(!detail.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(detail),
                )
            })
    }

    fn sign_in(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let muted = || div().text_sm().text_color(theme.muted_foreground);
        let up = matches!(self.state, Some(Event::Running(_) | Event::Kept(_)));
        let (url, note) = match &self.console {
            Console::Ready(url) => (
                up.then_some(url),
                format!(
                    "Opens Atom's console in your browser with the form filled in. \
                     Everyone's password here is {PASSWORD}."
                ),
            ),
            Console::Starting => (
                None,
                "The console is starting; its first page takes a few seconds.".into(),
            ),
            Console::Missing(why) => (None, format!("The console is not running: {why}")),
        };
        let rows = self.people.iter().enumerate().map(|(i, p)| {
            let link = url.map(|u| sign_in_url(u, &p.identifier));
            let what = match (i, p.tenants.is_empty()) {
                (0, true) => "runs the platform".to_string(),
                (_, true) => "in no tenant".to_string(),
                _ => p.tenants.join(" · "),
            };
            div()
                .flex()
                .items_center()
                .gap_3()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(p.name.clone())
                        .child(muted().child(what)),
                )
                .child(
                    Button::new(("sign-in", i))
                        .small()
                        .outline()
                        .label("Sign in")
                        .disabled(link.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(l) = &link {
                                cx.open_url(l);
                            }
                        }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::BOLD).child("Sign in as"))
            .child(muted().child(note))
            .children(rows)
            .when(self.people.len() == 1, |d| {
                d.child(muted().child(
                    "Only the administrator so far. To try the app as its users, put seed data \
                     in seeds/sqlite (the agent can write it from the Data tab), then Reset and \
                     reseed.",
                ))
            })
    }

    fn log(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let show = self.show_log;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("run-log")
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_log = !this.show_log;
                        cx.notify();
                    }))
                    .child(if show {
                        "▾ Log, newest first"
                    } else {
                        "▸ Log"
                    }),
            )
            .when(show, |d| {
                d.child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .children(self.log.iter().rev().map(|l| div().child(l.clone()))),
                )
            })
    }
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let people = self.runner.is_some() && !self.people.is_empty();
        div().id("run-view").size_full().overflow_y_scroll().child(
            div()
                .w_full()
                .max_w(px(760.))
                .mx_auto()
                .p_6()
                .flex()
                .flex_col()
                .gap_5()
                .child(self.status(cx))
                .child(self.controls(cx))
                .when(people, |d| d.child(self.sign_in(cx)))
                .when(!self.log.is_empty(), |d| d.child(self.log(cx))),
        )
    }
}

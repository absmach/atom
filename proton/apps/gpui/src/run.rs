//! The Run view: the app on Atom and the project's database, started again
//! whenever the project changes and would work; and the people to sign in as,
//! to the app's own UI or to Atom's console.

use crate::next::Running;
use crate::workspace::Workspace;
use futures::StreamExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    text::TextView,
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::run::database::{Person, PASSWORD};
use proton_cli::run::gateway;
use proton_cli::run::look::Seen;
use proton_cli::run::{sign_in_url, Event, Options, Runner};
use proton_cli::ui::{settings::Settings, GUIDE};
use std::collections::VecDeque;

const LOG_LINES: usize = 200;

enum Console {
    Starting,
    Ready(String),
    Missing(String),
}

/// The app's own UI.
enum Web {
    None,
    Starting,
    Ready(String),
    Missing(String),
}

pub enum RunEvent {
    /// The app is up on the project's database, or went down.
    Up(bool),
}

impl EventEmitter<RunEvent> for RunView {}

pub struct RunView {
    workspace: Entity<Workspace>,
    runner: Option<Runner>,
    /// What Atom does: starting, running at an address, or why not.
    state: Option<Event>,
    console: Console,
    web: Web,
    people: Vec<Person>,
    /// What some of them see of the seeds, once a database was filled.
    seen: Option<Seen>,
    /// What it runs on, in a few words.
    database: String,
    /// The project has other seeds than the database was built with.
    old_seeds: bool,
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
            web: Web::None,
            people: Vec::new(),
            seen: None,
            database: String::new(),
            old_seeds: false,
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
        self.web = Web::None;
        self.people.clear();
        self.seen = None;
        self.log.clear();
        match Runner::start(&dir, Options::default(), move |e| {
            let _ = tx.unbounded_send(e);
        }) {
            Ok(r) => self.runner = Some(r),
            Err(e) => self.state = Some(Event::Failed(format!("{e:#}"))),
        }
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Some(e) = rx.next().await {
                // Every event waiting, in one update: a busy app logs many
                // lines at once.
                let mut batch = vec![e];
                while let Ok(e) = rx.try_recv() {
                    batch.push(e);
                }
                let heard = this.update(cx, |v, cx| {
                    for e in batch {
                        v.hear(e, cx);
                    }
                });
                if heard.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn hear(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::People(p) => self.people = p,
            Event::Seen(seen) => self.seen = Some(seen),
            Event::Database(d) => self.database = d,
            Event::OldSeeds => self.old_seeds = true,
            Event::Console(url) => self.console = Console::Ready(url),
            Event::NoConsole(why) => self.console = Console::Missing(why),
            Event::UiStarting => self.web = Web::Starting,
            Event::Ui(url) => self.web = Web::Ready(url),
            Event::NoUi(why) => self.web = Web::Missing(why),
            Event::Log(line) => {
                self.log.push_back(line);
                if self.log.len() > LOG_LINES {
                    self.log.pop_front();
                }
            }
            Event::Starting | Event::Running(_) | Event::Kept(_) | Event::Failed(_) => {
                self.old_seeds &= e != Event::Starting;
                self.state = Some(e);
                // An earlier version that still runs is up too.
                if !matches!(self.state, Some(Event::Starting)) {
                    cx.emit(RunEvent::Up(self.up()));
                }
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
        cx.emit(RunEvent::Up(false));
        cx.notify();
    }

    /// Build the database of the running app anew, and run on that.
    pub fn reset(&mut self) {
        if let Some(r) = &self.runner {
            self.seen = None;
            r.reset();
        }
    }

    /// The project's database in a few words.
    fn named(&self, cx: &App) -> String {
        let ws = self.workspace.read(cx);
        proton_cli::reset::describe(&ws.dir, ws.database())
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
                .tooltip("Build the database anew from the migrations and seeds")
                .disabled(matches!(self.state, Some(Event::Starting)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_reset = !this.confirm_reset;
                    if !this.confirm_reset {
                        this.reset();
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
                format!(
                    "Atom at {url} on {}. Save a change and it starts again with it.",
                    self.database
                ),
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
                    "Run {} on this project and its database ({}), and sign in as anyone there.",
                    if self.has_ui(cx) {
                        "the app's UI and Atom"
                    } else {
                        "Atom"
                    },
                    self.named(cx),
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

    /// Whether `ui/ui.toml` says how to start a UI of the app's own.
    fn has_ui(&self, cx: &App) -> bool {
        Settings::load(&self.workspace.read(cx).dir).is_ok_and(|s| !s.dev.trim().is_empty())
    }

    fn up(&self) -> bool {
        matches!(self.state, Some(Event::Running(_) | Event::Kept(_)))
    }

    /// The app's own UI: that it starts, where it is, or why it does not run.
    fn app(&self, cx: &App) -> Option<Div> {
        let theme = cx.theme();
        let muted = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let card = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::BOLD).child("The app's UI"));
        Some(match &self.web {
            Web::Starting => card.child(muted(
                "Starting… The first time, its packages are installed too.".into(),
            )),
            Web::Ready(url) => {
                // The administrator runs the platform, and is no user of the app.
                let user = self.people.iter().find(|p| !p.tenants.is_empty());
                let (link, says) = match user {
                    Some(p) => (
                        gateway::sign_in_url(url, &p.identifier, "/"),
                        format!("{url}, signed in as {} ({})", p.name, p.summary(" · ")),
                    ),
                    None => (url.clone(), format!("{url}, at its sign-in page")),
                };
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Button::new("open-ui")
                                .primary()
                                .label("Open the app")
                                .tooltip("The app's own UI, in your browser")
                                .disabled(!self.up())
                                .on_click(move |_, _, cx| cx.open_url(&link)),
                        )
                        // Selectable, to copy the address or who is signed in.
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(
                                    TextView::markdown("ui-address", escape(&says))
                                        .selectable(true),
                                ),
                        ),
                )
            }
            // An app without a UI of its own needs no word about it.
            Web::Missing(why) if self.workspace.read(cx).dir.join(GUIDE).exists() => {
                card.child(muted(format!("Not running: {why}")))
            }
            _ => return None,
        })
    }

    fn sign_in(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let muted = || div().text_sm().text_color(theme.muted_foreground);
        let up = self.up();
        let (url, note) = match &self.console {
            Console::Ready(url) => (
                up.then_some(url),
                format!("Opens in your browser. Everyone's password here is {PASSWORD}."),
            ),
            Console::Starting => (
                None,
                "The console is starting; its first page takes a few seconds.".into(),
            ),
            Console::Missing(why) => (None, format!("The console is not running: {why}")),
        };
        let rows = self.people.iter().enumerate().map(|(i, p)| {
            let link = url.map(|u| sign_in_url(u, &p.identifier));
            let app = match &self.web {
                Web::Ready(u) if up && !p.tenants.is_empty() => {
                    Some(gateway::sign_in_url(u, &p.identifier, "/"))
                }
                _ => None,
            };
            let what = match (i, p.tenants.is_empty()) {
                (0, true) => "runs the platform".to_string(),
                (_, true) => "in no tenant".to_string(),
                _ => p.summary(" · "),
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
                .when_some(app, |d, app| {
                    d.child(
                        Button::new(("open-app", i))
                            .small()
                            .outline()
                            .label("App")
                            .tooltip("The app's own UI, signed in")
                            .on_click(move |_, _, cx| cx.open_url(&app)),
                    )
                })
                .child(
                    Button::new(("sign-in", i))
                        .small()
                        .outline()
                        .label("Console")
                        .tooltip("Atom's console, with the form filled in")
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
            .when(self.old_seeds, |d| {
                d.child(div().text_sm().text_color(cx.theme().warning).child(
                    "The seeds changed since this database was built, or were never loaded. \
                     Reset and reseed loads them, without what was done in it since.",
                ))
            })
            .when(self.people.len() == 1 && !self.old_seeds, |d| {
                d.child(muted().child(
                    "Only the administrator so far. To try the app as its users, put seed data \
                     in seeds/ (the agent can write it from the Data tab), then Reset and reseed.",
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
                .children(self.runner.as_ref().and_then(|_| self.app(cx)))
                .children(self.seen.as_ref().map(|s| looked(s, cx)))
                .when(people, |d| d.child(self.sign_in(cx)))
                .when(!self.log.is_empty(), |d| d.child(self.log(cx))),
        )
    }
}

/// What people of each role see of the seeds, through the app's own API.
fn looked(seen: &Seen, cx: &App) -> Div {
    let theme = cx.theme();
    let line = |color: Hsla| move |text: String| div().text_sm().text_color(color).child(text);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child("The seeds through the app's API"),
        )
        .children(seen.lines().into_iter().map(line(theme.muted_foreground)))
        .children(seen.problems().into_iter().map(line(theme.warning)))
}

/// Text shown as Markdown says what it says, whatever its punctuation.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

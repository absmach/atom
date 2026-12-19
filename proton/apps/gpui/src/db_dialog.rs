//! The Database dialog: pick Postgres or SQLite, get the database, start it
//! fresh when needed, then fill it with the migrations and seed data.
//! Postgres is a server Studio runs in Docker; a server of your own is under
//! Advanced.

use crate::database::DatabaseView;
use crate::docker_pg::{self, State};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::Input,
    select::{Select, SelectEvent, SelectState},
    theme::ActiveTheme as _,
    Disableable as _, IndexPath, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::sql::Dialect;

const KINDS: [&str; 2] = ["Postgres", "SQLite"];

pub struct DatabaseDialog {
    database: Entity<DatabaseView>,
    kind: Entity<SelectState<Vec<SharedString>>>,
    /// A destructive step clicked once: the next click does it.
    confirm: Option<&'static str>,
    /// Show the box for a Postgres server of your own.
    advanced: bool,
    _subs: Vec<Subscription>,
}

impl DatabaseDialog {
    pub fn new(
        database: Entity<DatabaseView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = cx.new(|cx| {
            SelectState::new(
                KINDS.map(SharedString::from).to_vec(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let subs = vec![
            cx.observe(&database, |_, _, cx| cx.notify()),
            cx.subscribe(&kind, |this, _, _: &SelectEvent<Vec<SharedString>>, cx| {
                this.confirm = None;
                cx.notify();
            }),
        ];
        Self {
            database,
            kind,
            confirm: None,
            advanced: false,
            _subs: subs,
        }
    }

    /// Open the dialog over `window`, on the kind of database in use, looking
    /// at the container afresh.
    pub fn open(this: Entity<Self>, window: &mut Window, cx: &mut App) {
        this.update(cx, |d, cx| {
            d.confirm = None;
            let sqlite = d.database.read(cx).dialect() == Some(Dialect::Sqlite);
            d.kind.update(cx, |k, cx| {
                k.set_selected_index(Some(IndexPath::new(usize::from(sqlite))), window, cx)
            });
            d.database.update(cx, |db, cx| db.refresh_docker(cx));
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Database").w(px(720.)).child(this.clone())
        });
    }

    fn sqlite(&self, cx: &App) -> bool {
        self.kind
            .read(cx)
            .selected_index(cx)
            .is_some_and(|i| i.row == 1)
    }

    /// A destructive button: the first click asks, the second does it.
    fn twice(
        &self,
        id: &'static str,
        label: &'static str,
        sure: &'static str,
        tip: &'static str,
        disabled: bool,
        run: fn(&mut DatabaseView, &mut Context<DatabaseView>),
        cx: &mut Context<Self>,
    ) -> Button {
        let asked = self.confirm == Some(id);
        Button::new(id)
            .small()
            .map(|b| if asked { b.danger() } else { b.outline() })
            .label(if asked { sure } else { label })
            .tooltip(tip)
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.confirm == Some(id) {
                    this.confirm = None;
                    this.database.update(cx, run);
                } else {
                    this.confirm = Some(id);
                }
                cx.notify();
            }))
    }

    fn postgres(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let (busy, name, state, on_docker, url_input) = (
            db.busy(),
            db.docker_database(cx),
            db.docker.clone(),
            db.on_docker(),
            db.url.clone(),
        );
        let running = match &state {
            Some(State::Running { port }) => Some(docker_pg::url(*port, &name)),
            _ => None,
        };
        let status = match &state {
            None => "looking…".to_string(),
            Some(State::NoDocker(e)) => format!("Docker is not available: {e}"),
            Some(State::Missing) => "not created yet".into(),
            Some(State::Stopped) => "stopped".into(),
            Some(State::Running { port }) => format!("running on 127.0.0.1:{port}"),
        };
        let docker_ok = !matches!(state, Some(State::NoDocker(_)));
        let exists = matches!(state, Some(State::Running { .. }) | Some(State::Stopped));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().child(format!("Studio runs it in Docker: {status} · this project's database: {name}")))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Button::new("docker-start").small().primary().label(if on_docker { "Connected" } else { "Start and connect" }).tooltip("Start the server (create it the first time), create this project's database, and connect").disabled(busy || !docker_ok || on_docker).on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.start_docker(cx)))))
                    .child(self.twice("docker-reset", "Reset and reseed", "Wipe every row? Click again", "Wipe this project's database, apply every migration and load every seed file; other projects keep theirs", busy || !exists, DatabaseView::reset_docker, cx))
                    .child(div().flex_1())
                    .child(self.twice("docker-remove", "Remove the server", "Delete every project's data? Click again", "Remove the container and its volume: every project's database in it", busy || !exists, DatabaseView::remove_docker, cx)),
            )
            .when_some(running, |d, url| {
                let copy = url.clone();
                d.child(div().flex().items_center().gap_2().child(div().font_family(theme.mono_font_family.clone()).text_xs().child(url)).child(Button::new("copy-url").xsmall().ghost().label("Copy URL").tooltip("Copy the connection URL, for your app or a SQL client").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
            })
            .child(div().p_2().rounded_md().bg(theme.secondary).text_xs().text_color(theme.muted_foreground).flex().flex_col().gap_1()
                .child("How it works: the first time, Studio runs")
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(docker_pg::run_command()))
                .child(format!("and `docker start {}` after that. One server holds every project's database, each named after its folder, its data in the volume {} between runs.", docker_pg::CONTAINER, docker_pg::VOLUME)))
            .child(
                div()
                    .id("advanced")
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced = !this.advanced;
                        cx.notify();
                    }))
                    .child(if self.advanced { "▾ Advanced: a Postgres server of your own" } else { "▸ Advanced: a Postgres server of your own" }),
            )
            .when(self.advanced, |d| {
                d.child(div().flex().gap_2().child(div().flex_1().child(Input::new(&url_input).small())).child(Button::new("connect-pg").small().label("Connect").tooltip("Connect to this Postgres database; the password is never shown").on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.connect_pg(cx))))))
            })
    }

    fn sqlite_panel(&self, cx: &mut Context<Self>) -> Div {
        let db = self.database.read(cx);
        let (busy, path) = (db.busy(), db.path.clone());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .child("A file in the project, created when missing."),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(280.)).child(Input::new(&path).small()))
                    .child(
                        Button::new("open-sqlite")
                            .small()
                            .primary()
                            .label("Open")
                            .tooltip("Open this SQLite file, relative to the project")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.database.update(cx, |d, cx| d.open_sqlite(cx))
                            })),
                    )
                    .child(self.twice(
                        "sqlite-reset",
                        "Reset and reseed",
                        "Wipe every row? Click again",
                        "Wipe this file, apply every migration and load every seed file",
                        busy,
                        DatabaseView::reset_sqlite,
                        cx,
                    )),
            )
    }
}

impl Render for DatabaseDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let (busy, message) = (db.busy(), db.message());
        let (connected, described, pending, seeds) = (
            db.conn().is_some(),
            db.described().unwrap_or_default(),
            db.pending().map_or(0, |p| p.len()),
            db.seed_count(),
        );
        let panel = if self.sqlite(cx) {
            self.sqlite_panel(cx)
        } else {
            self.postgres(cx)
        };
        let next = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().flex().items_baseline().gap_2().child(div().font_weight(FontWeight::BOLD).child("Then fill it")).child(div().text_xs().text_color(theme.muted_foreground).child("the migrations make the tables; seed data gives them rows to try the rules on")))
            .child(div().text_sm().child(if connected { format!("Connected: {described}") } else { "Not connected yet.".into() }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Button::new("apply").small().primary().label(if pending == 0 { "Migrations applied".to_string() } else { format!("Apply {pending} migration(s)") }).disabled(busy || !connected || pending == 0).on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.apply(cx)))))
                    .child(Button::new("seed").small().label(if seeds == 0 { "No seed files yet".to_string() } else { format!("Load {seeds} seed file(s)") }).tooltip("Run the files in seeds/<dialect> on this database").disabled(busy || !connected || seeds == 0).on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.seed(cx)))))
                    .child(Button::new("ask-seed").small().ghost().label("Ask the agent for seed data").disabled(!connected).on_click(cx.listener(|this, _, window, cx| {
                        window.close_dialog(cx);
                        this.database.update(cx, |d, cx| d.ask_seed(cx));
                    }))),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "Tip: no seed data yet? Ask the agent. It reads your migrations and writes seeds/<dialect>/0001_seed.sql: \
                 two tenants, a user for every role, and the records your policies single out. When it is done, Load seeds \
                 fills the database; run it again whenever you want the same rows back.",
            ));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).child("Use"))
                    .child(div().w(px(160.)).child(Select::new(&self.kind).small())),
            )
            .child(panel)
            .child(div().h(px(1.)).bg(theme.border))
            .child(next)
            .when_some(message, |d, m| {
                d.child(div().text_xs().text_color(theme.warning).child(m))
            })
    }
}

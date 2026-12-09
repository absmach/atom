//! The Database dialog: get a database for the project in one place.
//! Postgres in Docker, run by Studio (start, empty, delete), a SQLite file,
//! or any Postgres by URL; then the migrations and seed data to fill it.

use crate::database::DatabaseView;
use crate::docker_pg::{self, State};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::Input,
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub struct DatabaseDialog {
    database: Entity<DatabaseView>,
    /// A destructive step clicked once: the next click does it.
    confirm: Option<&'static str>,
    _subs: Vec<Subscription>,
}

impl DatabaseDialog {
    pub fn new(database: Entity<DatabaseView>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&database, |_, _, cx| cx.notify())];
        Self { database, confirm: None, _subs: subs }
    }

    /// Open the dialog over `window`, looking at the container afresh.
    pub fn open(this: Entity<Self>, window: &mut Window, cx: &mut App) {
        this.update(cx, |d, cx| {
            d.confirm = None;
            d.database.update(cx, |db, cx| db.refresh_docker(cx));
        });
        window.open_dialog(cx, move |dialog, _, _| dialog.title("Database").w(px(760.)).child(this.clone()));
    }

    /// A destructive button: the first click asks, the second does it.
    fn twice(&self, id: &'static str, label: &'static str, sure: &'static str, tip: &'static str, busy: bool, run: fn(&mut DatabaseView, &mut Context<DatabaseView>), cx: &mut Context<Self>) -> Button {
        let asked = self.confirm == Some(id);
        Button::new(id)
            .small()
            .map(|b| if asked { b.danger() } else { b.outline() })
            .label(if asked { sure } else { label })
            .tooltip(tip)
            .disabled(busy)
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
}

fn section(title: &'static str, note: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().flex().items_baseline().gap_2().child(div().font_weight(FontWeight::BOLD).child(title)).child(div().text_xs().text_color(theme.muted_foreground).child(note)))
}

impl Render for DatabaseDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let (busy, name, state) = (db.busy(), db.docker_database(cx), db.docker.clone());
        let (connected, described, pending, seeds) = (db.conn().is_some(), db.described().unwrap_or_default(), db.pending().map_or(0, |p| p.len()), db.seed_count());
        let (path, url_input, message, on_docker) = (db.path.clone(), db.url.clone(), db.message(), db.on_docker());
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
        let docker = section("Postgres in Docker", "recommended: Studio runs it for you", cx)
            .child(div().text_sm().child(format!("Container {}: {status} · this project's database: {name}", docker_pg::CONTAINER)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Button::new("docker-start").small().primary().label(if on_docker { "Connected" } else { "Start and connect" }).tooltip("Start the container (create it the first time), create this project's database, and connect").disabled(busy || !docker_ok || on_docker).on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.start_docker(cx)))))
                    .child(self.twice("docker-purge", "Purge: start fresh", "Drop every table? Click again", "Drop this project's database and create it empty; other projects keep theirs", busy || running.is_none(), DatabaseView::purge_docker, cx))
                    .child(self.twice("docker-remove", "Delete the container", "Delete all its data? Click again", "Remove the container and its volume: every project's database in it", busy || !matches!(state, Some(State::Running { .. }) | Some(State::Stopped)), DatabaseView::remove_docker, cx)),
            )
            .when_some(running, |d, url| {
                let copy = url.clone();
                d.child(div().flex().items_center().gap_2().child(div().font_family(theme.mono_font_family.clone()).text_xs().child(url)).child(Button::new("copy-url").xsmall().ghost().label("Copy URL").tooltip("Copy the connection URL, for your app or a SQL client").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
            })
            .child(div().p_2().rounded_md().bg(theme.secondary).text_xs().text_color(theme.muted_foreground).flex().flex_col().gap_1()
                .child("How it works: the first time, Studio runs")
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(docker_pg::run_command()))
                .child(format!("and `docker start {}` after that. One server holds every project's database, each named after its folder. The data stays in the volume {} between runs. Purge drops and recreates this project's database; Delete removes the container and the volume, with every project's data.", docker_pg::CONTAINER, docker_pg::VOLUME)));
        let other = section("Or another database", "a SQLite file in the project, or any Postgres by URL", cx)
            .child(div().flex().gap_2().child(div().w(px(260.)).child(Input::new(&path).small())).child(Button::new("open-sqlite").small().label("Open SQLite").tooltip("Open this SQLite file, relative to the project; created when missing").on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.open_sqlite(cx))))))
            .child(div().flex().gap_2().child(div().flex_1().child(Input::new(&url_input).small())).child(Button::new("connect-pg").small().label("Connect Postgres").tooltip("Connect to this Postgres database; the password is never shown").on_click(cx.listener(|this, _, _, cx| this.database.update(cx, |d, cx| d.connect_pg(cx))))));
        let next = section("Then fill it", "the migrations make the tables; seed data gives them rows to try the rules on", cx)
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
            .child(docker)
            .child(div().h(px(1.)).bg(theme.border))
            .child(other)
            .child(div().h(px(1.)).bg(theme.border))
            .child(next)
            .when_some(message, |d, m| d.child(div().text_xs().text_color(theme.warning).child(m)))
    }
}

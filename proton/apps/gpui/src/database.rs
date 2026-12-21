//! The project's one database, which the app runs on too: open it, apply the
//! migrations, load seed data (written by the agent on request) and make more
//! of it, start it over, explain the list queries, and apply row-level
//! security and the access tables.

use crate::db::{self, Conn};
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::InputState,
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::indexes::Found;
use proton_cli::reset;
use proton_core::sql::Dialect;
use proton_studio::asks;
use proton_studio::database::{self, Plan, State};
use std::sync::{Arc, Mutex};

pub enum DatabaseEvent {
    /// Hand the agent this task.
    Ask(String),
    /// The app runs on the database: have the run start it over.
    Reset,
}

impl EventEmitter<DatabaseEvent> for DatabaseView {}

pub struct DatabaseView {
    workspace: Entity<Workspace>,
    pub url: Entity<InputState>,
    conn: Option<Arc<Mutex<Conn>>>,
    /// The dialect of `conn`, which may be at work.
    dialect: Dialect,
    /// Counts how often the database was looked at.
    version: u64,
    described: String,
    state: State,
    plans: Option<Result<Vec<Plan>, String>>,
    message: Option<SharedString>,
    busy: bool,
    /// Reset was clicked once: the next click does it.
    confirm_reset: bool,
    /// Studio's Postgres container, as last looked at.
    pub docker: Option<crate::docker_pg::State>,
    /// The kind of database the project names, as last looked at.
    kind: Dialect,
    /// The open database is the project's own.
    own: bool,
    /// The app runs, on the project's database: Atom applies migrations then.
    running: bool,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DatabaseView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("postgres://user:password@localhost/db")
        });
        let subs = vec![cx.observe(&workspace, |this, ws, cx| {
            let kind = ws.read(cx).database();
            if this.kind != kind {
                this.kind = kind;
                this.conn = None;
                this.find(cx);
            } else {
                this.refresh(cx);
            }
        })];
        let mut v = Self {
            kind: workspace.read(cx).database(),
            workspace,
            url,
            conn: None,
            dialect: Dialect::Sqlite,
            version: 0,
            described: String::new(),
            state: State::default(),
            plans: None,
            message: None,
            busy: false,
            confirm_reset: false,
            docker: None,
            own: false,
            running: false,
            _task: None,
            _subs: subs,
        };
        v.find(cx);
        v
    }

    /// The open connection, for the tables in view and the schema sidebar.
    pub fn conn(&self) -> Option<Arc<Mutex<Conn>>> {
        self.conn.clone()
    }

    /// The migrations not applied yet, when a database is open.
    pub fn pending(&self) -> Option<&[String]> {
        self.conn.as_ref().map(|_| self.state.pending.as_slice())
    }

    /// Seed files it does not have yet.
    pub fn unseeded(&self) -> &[String] {
        match self.conn {
            Some(_) => &self.state.seeds,
            None => &[],
        }
    }

    /// Whether seed files changed, or went, since they were loaded.
    pub fn old_seeds(&self) -> bool {
        self.conn.is_some() && self.state.old_seeds
    }

    /// Why it cannot go on with the migrations there are.
    pub fn why_stuck(&self) -> Option<String> {
        self.conn.as_ref().and(self.state.stuck.clone())
    }

    /// Goes up when the database may hold something else.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Something changed in it: look again.
    pub fn reread(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
    }

    /// Whether it cannot go on with the migrations there are.
    pub fn stuck(&self) -> bool {
        self.conn.is_some() && self.state.stuck.is_some()
    }

    /// What the agent should know about the database, when one is open.
    pub fn described(&self) -> Option<String> {
        self.conn.as_ref().map(|_| self.described.clone())
    }

    pub fn dialect(&self) -> Option<Dialect> {
        self.conn.as_ref().map(|_| self.dialect)
    }

    /// Run `work` on the connection off the UI thread, then refresh. It may
    /// say more than that it is done.
    fn run(
        &mut self,
        label: &str,
        work: impl FnOnce(&mut Conn) -> anyhow::Result<Option<String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        self.busy = true;
        self.message = Some(format!("{label}…").into());
        let label = label.to_string();
        let job = cx.background_spawn(async move {
            let mut c = conn
                .lock()
                .map_err(|_| "the connection broke".to_string())?;
            work(&mut c).map_err(|e| format!("{e:#}"))
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.message = Some(match r {
                    Ok(more) => format!("{label}: {}", more.unwrap_or("done".into())).into(),
                    Err(e) => format!("{label}: {e}").into(),
                });
                v.refresh(cx);
            });
        }));
        cx.notify();
    }

    fn open(&mut self, opened: anyhow::Result<Conn>, cx: &mut Context<Self>) {
        self.own = false;
        self.confirm_reset = false;
        match opened {
            Ok(c) => {
                // A file in the project reads best relative to it.
                let dir = self.workspace.read(cx).dir.display().to_string();
                self.described = c.describe().replace(&format!("{dir}/"), "");
                self.dialect = c.dialect();
                self.conn = Some(Arc::new(Mutex::new(c)));
                self.message = None;
                self.plans = None;
                self.refresh(cx);
            }
            Err(e) => self.message = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    /// Open the project's database when it is there; starts and makes nothing.
    pub fn find(&mut self, cx: &mut Context<Self>) {
        let (dir, kind) = (self.workspace.read(cx).dir.clone(), self.kind);
        self.step("Look for the database", move || reset::find(&dir, kind), cx);
    }

    /// Open the project's database, starting its server and filling a new one
    /// when needed. One that has rows stays as it is.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        let (dir, kind) = (self.workspace.read(cx).dir.clone(), self.kind);
        let open = move || reset::open(&dir, kind).map(|(c, _)| Some(c));
        self.step("Open the database", open, cx);
    }

    /// Whether the project's own database is open.
    pub fn own(&self) -> bool {
        self.own && self.conn.is_some()
    }

    /// The kind of database the project names.
    pub fn kind(&self) -> Dialect {
        self.kind
    }

    pub fn running(&self) -> bool {
        self.running
    }

    /// The app started on the database, perhaps on a new one, or stopped.
    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        self.running = running;
        // One of another server stays in view.
        if running && (self.own || self.conn.is_none()) {
            self.find(cx);
        }
        cx.notify();
    }

    /// The project's database in a few words.
    pub fn named(&self, cx: &App) -> String {
        reset::describe(&self.workspace.read(cx).dir, self.kind)
    }

    /// Name another kind of database in the project's settings; the project
    /// loads again with it.
    pub fn choose(&mut self, kind: Dialect, cx: &mut Context<Self>) {
        if kind == self.kind {
            return;
        }
        if let Err(e) = self.workspace.read(cx).set_database(kind) {
            self.message = Some(format!("writing proton.toml: {e}").into());
            cx.notify();
        }
    }

    pub fn docker_database(&self, cx: &App) -> String {
        crate::docker_pg::database(&self.workspace.read(cx).dir)
    }

    /// The indexes of the open database.
    pub fn indexes(&self) -> Option<&Vec<Found>> {
        self.conn.as_ref().and(self.state.indexes.as_ref())
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn message(&self) -> Option<SharedString> {
        self.message.clone()
    }

    /// Look at Studio's container again, off the UI thread.
    pub fn refresh_docker(&mut self, cx: &mut Context<Self>) {
        let job = cx.background_spawn(async { crate::docker_pg::state() });
        cx.spawn(async move |this, cx| {
            let s = job.await;
            let _ = this.update(cx, |v, cx| {
                v.docker = Some(s);
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the project's database with `work`, off the UI thread; `None`
    /// leaves none open.
    fn step(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> anyhow::Result<Option<Conn>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.message = Some(format!("{label}…").into());
        let job = cx.background_spawn(async move { work() });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.message = None;
                match r {
                    Ok(Some(c)) => {
                        v.open(Ok(c), cx);
                        v.own = true;
                    }
                    Ok(None) => v.conn = None,
                    Err(e) => v.message = Some(format!("{label}: {e:#}").into()),
                }
                v.refresh_docker(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Remove the container and its volume.
    pub fn remove_docker(&mut self, cx: &mut Context<Self>) {
        self.conn = None;
        let remove = || crate::docker_pg::remove().map(|_| None);
        self.step("Delete the Postgres container and its data", remove, cx);
    }

    pub fn connect_pg(&mut self, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_string();
        self.open(db::connect_pg(&url), cx);
    }

    /// Pending migrations, seed files and row counts, read off the UI thread.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let dir = self.workspace.read(cx).dir.clone();
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().ok()?;
            Some(database::state(&mut c, &dir))
        });
        cx.spawn(async move |this, cx| {
            if let Some(s) = job.await {
                let _ = this.update(cx, |v, cx| {
                    v.state = s;
                    v.version += 1;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        let work = move |c: &mut Conn| database::apply(c, &dir).map(|_| None);
        self.run("Apply migrations", work, cx);
    }

    /// Load the seed files that are new.
    pub fn seed(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        self.run(
            "Load seeds",
            move |c: &mut Conn| database::load_new(c, &dir).map(|_| None),
            cx,
        );
    }

    /// Make up `count` more rows for `table`, keep them as a seed file and
    /// load it.
    pub fn add_rows(&mut self, table: &str, count: usize, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let schema = ws.project.as_ref().and_then(|p| p.schema.clone());
        let (Some(schema), true) = (schema, self.own) else {
            return;
        };
        let (dir, table) = (ws.dir.clone(), table.to_string());
        self.run(
            &format!("Add {count} rows to {table}"),
            move |c| {
                let name = database::add_rows(c, &dir, &schema, &table, count)?;
                Ok(Some(format!("done, and kept in seeds/{name}")))
            },
            cx,
        );
    }

    /// Wipe, migrate and seed off the UI thread, then use the new database.
    /// When a file fails, the old one stays in use. A running app does it
    /// itself: it has to stop meanwhile.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        if self.running {
            cx.emit(DatabaseEvent::Reset);
            return;
        }
        let (dir, kind) = (self.workspace.read(cx).dir.clone(), self.kind);
        // Close the SQLite file before another takes its place.
        self.conn = None;
        self.busy = true;
        self.message = Some("Reset and reseed…".into());
        let job = cx.background_spawn(async move { database::reset(&dir, kind) });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (opened, message) = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Ok(Some(c)) = opened {
                    v.open(Ok(c), cx);
                    v.own = true;
                }
                v.message = Some(message.into());
                v.refresh_docker(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Run every model's list query through the database's planner, with
    /// sample caller values and no roles, so the relationship paths are the
    /// ones planned; flag whole-table scans.
    fn explain(&mut self, cx: &mut Context<Self>) {
        let schema = self.workspace.read(cx).schema().cloned();
        let (Some(conn), Some(schema)) = (self.conn.clone(), schema) else {
            return;
        };
        self.busy = true;
        let job = cx.background_spawn(async move {
            let mut c = conn
                .lock()
                .map_err(|_| "the connection broke".to_string())?;
            database::explain(&mut c, &schema).map_err(|e| format!("{e:#}"))
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.plans = Some(r);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Build the access tables of the `@materialize` models, with their
    /// triggers.
    pub fn build_access(&mut self, cx: &mut Context<Self>) {
        let (Some(schema), Some(d)) = (self.workspace.read(cx).schema(), self.dialect()) else {
            return;
        };
        let script = proton_core::materialize::script(schema, d);
        let work = move |c: &mut Conn| c.batch(&script).map(|_| None);
        self.run("Build access tables", work, cx);
    }

    /// Postgres only: apply the row-level security script.
    pub fn apply_rls(&mut self, cx: &mut Context<Self>) {
        let Some(schema) = self.workspace.read(cx).schema() else {
            return;
        };
        let script = proton_core::rls::script(schema);
        self.run(
            "Apply row-level security",
            move |c| c.batch(&script).map(|_| None),
            cx,
        );
    }

    fn ask_indexes(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(plans)) = &self.plans else { return };
        let task = asks::indexes(&self.described, plans);
        cx.emit(DatabaseEvent::Ask(task));
    }

    pub fn ask_seed(&mut self, cx: &mut Context<Self>) {
        cx.emit(DatabaseEvent::Ask(asks::SEED.into()));
    }

    /// Start over: the first click asks, the second does it.
    pub fn reset_button(&self, cx: &mut Context<Self>) -> Button {
        let asked = self.confirm_reset;
        Button::new("reset")
            .small()
            .map(|b| if asked { b.danger() } else { b.outline() })
            .label(if asked { "Wipe every row? Click again" } else { "Reset and reseed" })
            .tooltip("Wipe this database, apply every migration and load every seed file; if one fails, the old database stays")
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_reset = !this.confirm_reset;
                if !this.confirm_reset {
                    this.reset(cx);
                }
                cx.notify();
            }))
    }

    /// How the database runs the list queries, once asked.
    pub fn plans(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.conn.as_ref()?;
        let theme = cx.theme().clone();
        let head = |text: String| div().flex_1().font_weight(FontWeight::SEMIBOLD).child(text);
        let card = ui::card(cx).mt_4();
        let explain = Button::new("explain")
            .small()
            .outline()
            .label("Check on the database")
            .tooltip("Ask the database how it would run every list query, and flag those that read a whole table")
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, _, cx| this.explain(cx)));
        let row = || div().flex().items_center().gap_2();
        Some(match &self.plans {
            None => card
                .child(row().child(head("List queries".into())).child(explain))
                .into_any_element(),
            Some(Err(e)) => card
                .child(row().child(head("List queries".into())).child(explain))
                .child(div().text_sm().text_color(theme.danger).child(e.clone()))
                .into_any_element(),
            Some(Ok(plans)) => {
                let slow: Vec<&Plan> = plans.iter().filter(|p| !p.scans.is_empty()).collect();
                let title = match slow.len() {
                    0 => "Every list query uses an index".to_string(),
                    n => format!("{n} of {} list queries read a whole table", plans.len()),
                };
                card.child(row().child(head(title)).child(explain))
                    .children(slow.iter().map(|p| {
                        div().text_sm().child(p.model.clone()).child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .font_family(theme.mono_font_family.clone())
                                .children(p.lines.iter().map(|l| div().child(l.clone()))),
                        )
                    }))
                    .when(!slow.is_empty(), |d| {
                        d.child(
                            div().flex().child(
                                Button::new("ask-indexes")
                                    .small()
                                    .outline()
                                    .label("Ask agent to fix")
                                    .on_click(cx.listener(|this, _, _, cx| this.ask_indexes(cx))),
                            ),
                        )
                    })
                    .into_any_element()
            }
        })
    }
}

//! The database block of the Data tab. It shows the project's one database,
//! which the app runs on too: apply the migrations, load seed data (written
//! by the agent on request), start it over, explain the list queries, and apply row-level
//! security and the access tables.

use crate::db::{self, Conn};
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::InputState,
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::draft;
use proton_cli::indexes::Found;
use proton_cli::more;
use proton_cli::reset;
use proton_cli::run::database::give_passwords;
use proton_cli::seeds;
use proton_core::sql::{self, Dialect};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the agent is asked when the project needs sample data.
const SEED_TASK: &str = "Write sample data for this project in seeds/0001_demo.toml, or the next numbered \
     file when there are seeds already: [fixtures] and [[grant]], as access.tests.toml has them. It is for any \
     database, so write no SQL, and no script that fills a database. Cover at least two tenants; in each, people \
     holding every role, one member with no role, and someone who belongs only to the other tenant; records of \
     every model, owned by and shared with different people, including the cases the policies single out \
     (statuses, owners, members, optional fields set and unset). Use names and texts a person would recognise. \
     Where a list would hold more than a handful, add [[generate]] blocks instead of writing the records out. \
     Then call the seeds tool (or run `proton seeds`), which checks it, and fix what it reports. Do not change the schema, \
     policies, properties or migrations. When it passes, say what the data holds and that Reset and reseed \
     loads it.";

pub enum DatabaseEvent {
    /// Hand the agent this task.
    Ask(String),
    /// Open the Database dialog.
    Setup,
    /// The app runs on the database: have the run start it over.
    Reset,
}

impl EventEmitter<DatabaseEvent> for DatabaseView {}

/// A list query's plan on the database, and the lines that scan a whole
/// table.
#[derive(Clone)]
struct Plan {
    model: String,
    lines: Vec<String>,
    scans: Vec<String>,
}

#[derive(Default, Clone)]
struct State {
    /// The migrations it has not applied, and a draft that changed since.
    pending: Vec<String>,
    /// Why it cannot go on with the migrations there are.
    stuck: Option<String>,
    /// The seed files for this database that it does not have yet.
    seeds: Vec<String>,
    /// Seed files changed, or went, since they were loaded.
    old_seeds: bool,
    counts: Vec<(String, Option<i64>)>,
    /// `None` when they could not be read.
    indexes: Option<Vec<Found>>,
}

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

/// Load the seed files that the database does not have.
fn load_new(c: &mut Conn, dir: &Path) -> anyhow::Result<Option<String>> {
    let loaded = c.seeded()?;
    for (name, text) in seeds::sql(dir, c.dialect())? {
        if !loaded.iter().any(|l| l.0 == name) {
            c.seed(&name, &text)?;
        }
    }
    // They sign in like the people who were there.
    give_passwords(c)?;
    Ok(None)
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
    pub fn unseeded(&self) -> usize {
        self.state.seeds.len()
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

    fn materialized(&self, cx: &App) -> bool {
        self.workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.as_ref())
            .is_some_and(|s| s.models.values().any(|m| m.materialize))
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

    fn migrations(&self, cx: &App) -> Option<PathBuf> {
        let folder = db::dialect_dir(self.dialect()?);
        Some(self.workspace.read(cx).dir.join("migrations").join(folder))
    }

    /// Pending migrations, seed files and row counts, read off the UI thread.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(mig), Some(dialect)) =
            (self.conn.clone(), self.migrations(cx), self.dialect())
        else {
            return;
        };
        let tables: Vec<String> = match (
            self.workspace
                .read(cx)
                .project
                .as_ref()
                .and_then(|p| p.schema.as_ref()),
            self.dialect(),
        ) {
            (Some(s), Some(d)) => sql::tables(s, d).into_iter().map(|t| t.name).collect(),
            _ => Vec::new(),
        };
        let dir = self.workspace.read(cx).dir.clone();
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().ok()?;
            let applied = c.applied().unwrap_or_default();
            let files = db::sql_files(&mig).into_iter().map(|f| f.0);
            let mut pending: Vec<String> = files
                .filter(|n| !applied.iter().any(|a| a.0 == *n))
                .collect();
            let stuck = match draft::step(&dir, dialect, &applied) {
                Ok(step) => {
                    pending.splice(0..0, step.map(|s| s.name));
                    None
                }
                Err(e) => Some(format!("{e:#}")),
            };
            // Seeds that are wrong are shown as such with the files.
            let files = seeds::sql(&dir, dialect).unwrap_or_default();
            let (files, loaded) = (db::checksums(&files), c.seeded().unwrap_or_default());
            let old_seeds = loaded.iter().any(|l| !files.contains(l));
            let seeds = files
                .into_iter()
                .map(|f| f.0)
                .filter(|n| !loaded.iter().any(|l| l.0 == *n))
                .collect();
            let counts = tables
                .into_iter()
                .map(|t| {
                    let n = c
                        .query(&format!("SELECT count(*) FROM \"{t}\""))
                        .ok()
                        .and_then(|r| r.1.first()?.first()?.parse().ok());
                    (t, n)
                })
                .collect();
            let indexes = c.indexes().ok();
            Some(State {
                pending,
                stuck,
                seeds,
                old_seeds,
                counts,
                indexes,
            })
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
        let Some(dir) = self.migrations(cx) else {
            return;
        };
        let root = self.workspace.read(cx).dir.clone();
        self.run(
            "Apply migrations",
            move |c| {
                if let Some(step) = draft::step(&root, c.dialect(), &c.applied()?)? {
                    c.follow(&step)?;
                }
                let applied = c.applied()?;
                for (name, text) in db::sql_files(&dir) {
                    if !applied.iter().any(|a| a.0 == name) {
                        c.apply(&name, &text)?;
                    }
                }
                Ok(None)
            },
            cx,
        );
    }

    /// Load the seed files that are new.
    pub fn seed(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        self.run("Load seeds", move |c| load_new(c, &dir), cx);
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
                let name = more::add(&dir, &schema, &table, count)?;
                load_new(c, &dir).inspect_err(|_| {
                    // Rows the database refuses are not worth keeping.
                    let _ = std::fs::remove_file(dir.join("seeds").join(&name));
                })?;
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
        let job = cx.background_spawn(async move {
            match reset::reset(&dir, kind) {
                Ok((c, filled)) => (Ok(Some(c)), format!("Started over: {}", filled.summary())),
                Err(e) => (reset::find(&dir, kind), format!("Not reset: {e:#}")),
            }
        });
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
        use proton_core::list::{self, ListQuery, Value};
        let (Some(conn), Some(d)) = (self.conn.clone(), self.dialect()) else {
            return;
        };
        let Some(schema) = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.clone())
        else {
            return;
        };
        let none = std::collections::BTreeSet::new();
        let queries: Vec<(String, String)> = schema
            .models
            .values()
            .filter(|m| !m.join && m.access.action(proton_core::policy::Action::Read).is_some())
            .filter_map(|m| {
                let l = list::list(
                    &schema,
                    &ListQuery {
                        model: m.name.clone(),
                        ..Default::default()
                    },
                    Some(&none),
                    d,
                )
                .ok()?;
                let mut params = l.params.clone();
                params.extend([
                    ("caller".to_string(), Value::Int(1)),
                    ("caller_kind".to_string(), Value::Text("user".into())),
                    ("tenant".to_string(), Value::Int(1)),
                    ("now".to_string(), Value::Int(0)),
                ]);
                Some((m.name.clone(), list::inline(&l.sql, &params, d)))
            })
            .collect();
        self.busy = true;
        let job = cx.background_spawn(async move {
            let mut c = conn
                .lock()
                .map_err(|_| "the connection broke".to_string())?;
            queries
                .into_iter()
                .map(|(model, sql)| {
                    let (prefix, col, scan) = match d {
                        Dialect::Sqlite => ("EXPLAIN QUERY PLAN ", 3, "SCAN "),
                        Dialect::Postgres => ("EXPLAIN ", 0, "Seq Scan"),
                    };
                    let rows = c
                        .query(&format!("{prefix}{sql}"))
                        .map_err(|e| format!("{model}: {e:#}"))?;
                    let lines: Vec<String> = rows
                        .1
                        .into_iter()
                        .filter_map(|r| r.get(col).cloned())
                        .collect();
                    let scans = lines.iter().filter(|l| l.contains(scan)).cloned().collect();
                    Ok(Plan {
                        model,
                        lines,
                        scans,
                    })
                })
                .collect::<Result<Vec<_>, String>>()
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
    fn build_access(&mut self, cx: &mut Context<Self>) {
        let (Some(schema), Some(d)) = (
            self.workspace
                .read(cx)
                .project
                .as_ref()
                .and_then(|p| p.schema.clone()),
            self.dialect(),
        ) else {
            return;
        };
        let script = proton_core::materialize::script(&schema, d);
        self.run(
            "Build access tables",
            move |c| c.batch(&script).map(|_| None),
            cx,
        );
    }

    /// Postgres only: apply the row-level security script.
    fn apply_rls(&mut self, cx: &mut Context<Self>) {
        let Some(schema) = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.clone())
        else {
            return;
        };
        let script = proton_core::rls::script(&schema);
        self.run(
            "Apply row-level security",
            move |c| c.batch(&script).map(|_| None),
            cx,
        );
    }

    fn ask_indexes(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(plans)) = &self.plans else { return };
        let scans: Vec<String> = plans
            .iter()
            .filter(|p| !p.scans.is_empty())
            .map(|p| format!("{}: {}", p.model, p.scans.join(" | ")))
            .collect();
        let task = format!(
            "The list queries scan whole tables on {} ({}). Find why with the proton list and advise tools, add \
             @indexes to the entities in the .cedarschema files where an index serves the access rules or the lists \
             (field names, the tenant field first for tenant models), then write the migration with the migrate \
             tool. Do not change the policies. Small tables are scanned anyway: say so if that is all it is.",
            self.described,
            scans.join("; ")
        );
        cx.emit(DatabaseEvent::Ask(task));
    }

    pub fn ask_seed(&mut self, cx: &mut Context<Self>) {
        cx.emit(DatabaseEvent::Ask(SEED_TASK.into()));
    }
}

impl Render for DatabaseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let connected = self.conn.is_some();
        let sqlite = self.dialect() == Some(Dialect::Sqlite);
        // Row-level security is for Proton's own runtime: Atom applies the rules in the SQL it runs.
        let atom = (self.workspace.read(cx).project.as_ref())
            .is_some_and(|p| p.runtime == proton_core::Runtime::Atom);
        let s = self.state.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).mr_2().child("Database"))
                    .child(Button::new("setup").tooltip("Choose Postgres or SQLite for the project, see its address, or look at another server").small().outline().label("Database…").on_click(cx.listener(|_, _, _, cx| cx.emit(DatabaseEvent::Setup)))),
            )
            .when(!connected && !self.busy, |d| {
                let why = match self.kind {
                    Dialect::Postgres => "Not open: its server is stopped, or there is none yet.",
                    Dialect::Sqlite => "No database yet.",
                };
                d.child(div().text_sm().text_color(theme.muted_foreground).child(format!(
                    "{why} Open it here, or run the app, which does the same: a new one gets its tables from the \
                     migrations and its first rows from the seeds.",
                )))
                .child(div().flex().child(Button::new("make").small().primary().label("Open the database").tooltip("Start its server when needed; a new database gets the migrations and seeds, one that has rows stays as it is").on_click(cx.listener(|this, _, _, cx| this.start(cx)))))
            })
            .when(connected, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(if self.own { self.named(cx) } else { format!("Another database: {}", self.described) }))
                        .when(!self.own, |d| {
                            d.child(Button::new("back").small().outline().label("Back to the project's").on_click(cx.listener(|this, _, _, cx| this.find(cx))))
                        })
                        .child(
                            Button::new("apply").tooltip(if self.running { "The running app applies them itself" } else { "Run the migrations this database has not applied yet, each in a transaction" }).small().primary().disabled(self.busy || self.running || s.stuck.is_some() || s.pending.is_empty())
                                .label(if s.pending.is_empty() { "Migrations applied".to_string() } else { format!("Apply {} migration(s)", s.pending.len()) })
                                .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                        )
                        .when(!s.seeds.is_empty(), |d| {
                            d.child(
                                Button::new("seed").tooltip("Load the seed files this database does not have yet").small().disabled(self.busy || !s.pending.is_empty())
                                    .label(format!("Load {} new seed file(s)", s.seeds.len()))
                                    .on_click(cx.listener(|this, _, _, cx| this.seed(cx))),
                            )
                        })
                        .when(self.own, |d| {
                            let asked = self.confirm_reset;
                            d.child(
                                Button::new("reset").tooltip("Wipe this database, apply every migration and load every seed file; if one fails, the old database stays").small().disabled(self.busy)
                                    .map(|b| if asked { b.danger() } else { b.outline() })
                                    .label(if asked { "Wipe every row? Click again" } else { "Reset and reseed" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_reset = !this.confirm_reset;
                                        if !this.confirm_reset {
                                            this.reset(cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(Button::new("ask-seed").tooltip("Have the agent write seed data that exercises the access rules").small().label("Ask the agent for seed data").on_click(cx.listener(|this, _, _, cx| this.ask_seed(cx))))
                        .child(Button::new("explain").tooltip("Run every list query through the database's planner and flag whole-table scans").small().label("Explain lists").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.explain(cx))))
                        .when(self.materialized(cx), |d| {
                            d.child(Button::new("build-access").tooltip("Create the access tables of the @materialize models, with their triggers").small().label("Build access tables").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.build_access(cx))))
                        })
                        .when(!sqlite && !atom, |d| {
                            d.child(Button::new("apply-rls").tooltip("Install row-level security: Postgres then enforces the access rules itself").small().label("Apply row-level security").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.apply_rls(cx))))
                        })
,
                )
                .child(div().flex().flex_wrap().gap_x_3().text_sm().text_color(theme.muted_foreground).children(s.counts.iter().map(|(t, n)| {
                    div().child(match n {
                        Some(n) => format!("{t} {n}"),
                        None => format!("{t} –"),
                    })
                })))
            })
            .when_some(s.stuck.filter(|_| self.own()), |d, why| {
                d.child(div().text_sm().text_color(theme.warning).child(why))
            })
            .when(connected && s.old_seeds, |d| {
                d.child(div().text_sm().text_color(theme.warning).child(
                    "Seed files changed since they were loaded: Reset and reseed loads them as they are now.",
                ))
            })
            .when_some(self.message.clone(), |d, m| d.child(div().text_sm().text_color(theme.warning).child(m)))
            .map(|d| match &self.plans {
                None => d,
                Some(Err(e)) => d.child(div().text_sm().text_color(theme.danger).child(e.clone())),
                Some(Ok(plans)) => {
                    let scanning = plans.iter().filter(|p| !p.scans.is_empty()).count();
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(div().text_color(if scanning == 0 { theme.success } else { theme.warning }).child(if scanning == 0 {
                                "every list query uses an index".to_string()
                            } else {
                                format!("{scanning} of {} list queries scan a whole table", plans.len())
                            }))
                            .when(scanning > 0, |d| {
                                d.child(Button::new("ask-indexes").tooltip("Hand the scanning plans to the agent, to add indexes").small().label("Ask the agent to fix the scans").on_click(cx.listener(|this, _, _, cx| this.ask_indexes(cx))))
                            }),
                    )
                    .children(plans.iter().map(|p| {
                        div()
                            .flex()
                            .flex_col()
                            .text_xs()
                            .child(div().font_weight(FontWeight::BOLD).text_color(if p.scans.is_empty() { theme.foreground } else { theme.warning }).child(p.model.clone()))
                            .children(p.lines.iter().map(|l| div().pl_3().font_family(theme.mono_font_family.clone()).child(l.clone())))
                    }))
                }
            })
    }
}

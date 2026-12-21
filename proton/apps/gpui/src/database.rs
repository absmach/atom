//! The database block of the Data tab: open or create a SQLite file or
//! connect to Postgres, apply the migrations, load seed data (written by
//! the agent on request), explain the list queries, and apply row-level
//! security and the access tables. Queries go through the query box.

use crate::db::{self, Conn, Rows};
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::InputState,
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::reset::{self, Target};
use proton_cli::seeds;
use proton_core::sql::{self, Dialect};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the agent is asked when the project needs sample data.
const SEED_TASK: &str = "Write sample data for this project in seeds/0001_demo.toml, or the next numbered \
     file when there are seeds already: [fixtures] and [[grant]], as access.tests.toml has them. It is for any \
     database, so write no SQL, and no script that fills a database. Cover at least two tenants; in each, people \
     holding every role, one member with no role, and someone who belongs only to the other tenant; records of \
     every model, owned by and shared with different people, including the cases the policies single out \
     (statuses, owners, members, optional fields set and unset). Use names and texts a person would recognise. \
     Then call the seeds tool (or run `proton seeds`) and fix what it reports. Do not change the schema, \
     policies, properties or migrations. When it passes, say what the data holds and that Reset and reseed \
     loads it.";

pub enum DatabaseEvent {
    /// Hand the agent this task.
    Ask(String),
    /// Open the Database dialog.
    Setup,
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
    pending: Vec<String>,
    /// How many seed files are for this database.
    seeds: usize,
    counts: Vec<(String, Option<i64>)>,
}

pub struct DatabaseView {
    workspace: Entity<Workspace>,
    pub path: Entity<InputState>,
    pub url: Entity<InputState>,
    conn: Option<Arc<Mutex<Conn>>>,
    described: String,
    state: State,
    plans: Option<Result<Vec<Plan>, String>>,
    message: Option<SharedString>,
    busy: bool,
    /// Reset was clicked once: the next click does it.
    confirm_reset: bool,
    /// Studio's Postgres container, as last looked at.
    pub docker: Option<crate::docker_pg::State>,
    /// The open database is the project's, in Studio's container.
    on_docker: bool,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DatabaseView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            s.set_value(reset::SQLITE, window, cx);
            s
        });
        let url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("postgres://user:password@localhost/db")
        });
        let subs = vec![cx.observe(&workspace, |this, _, cx| this.refresh(cx))];
        Self {
            workspace,
            path,
            url,
            conn: None,
            described: String::new(),
            state: State::default(),
            plans: None,
            message: None,
            busy: false,
            confirm_reset: false,
            docker: None,
            on_docker: false,
            _task: None,
            _subs: subs,
        }
    }

    /// The open connection, for the query box and the schema sidebar.
    pub fn conn(&self) -> Option<Arc<Mutex<Conn>>> {
        self.conn.clone()
    }

    /// The migrations not applied yet, when a database is open.
    pub fn pending(&self) -> Option<&[String]> {
        self.conn.as_ref().map(|_| self.state.pending.as_slice())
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
        self.conn
            .as_ref()
            .map(|c| c.lock().map_or(Dialect::Sqlite, |c| c.dialect()))
    }

    /// Run `work` on the connection off the UI thread, then refresh.
    fn run(
        &mut self,
        label: &str,
        work: impl FnOnce(&mut Conn) -> anyhow::Result<Option<Rows>> + Send + 'static,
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
                    Ok(_) => format!("{label}: done").into(),
                    Err(e) => format!("{label}: {e}").into(),
                });
                v.refresh(cx);
            });
        }));
        cx.notify();
    }

    fn open(&mut self, opened: anyhow::Result<Conn>, cx: &mut Context<Self>) {
        self.on_docker = false;
        self.confirm_reset = false;
        match opened {
            Ok(c) => {
                // A file in the project reads best relative to it.
                let dir = self.workspace.read(cx).dir.display().to_string();
                self.described = c.describe().replace(&format!("{dir}/"), "");
                self.conn = Some(Arc::new(Mutex::new(c)));
                self.message = None;
                self.plans = None;
                self.refresh(cx);
            }
            Err(e) => self.message = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    pub fn open_sqlite(&mut self, cx: &mut Context<Self>) {
        let path = self.workspace.read(cx).dir.join(self.sqlite_file(cx));
        self.open(db::open_sqlite(&path), cx);
    }

    /// The file in the path box, or the usual one.
    fn sqlite_file(&self, cx: &App) -> PathBuf {
        match self.path.read(cx).value().trim() {
            "" => reset::SQLITE.into(),
            p => p.into(),
        }
    }

    pub fn docker_database(&self, cx: &App) -> String {
        crate::docker_pg::database(&self.workspace.read(cx).dir)
    }

    pub fn on_docker(&self) -> bool {
        self.on_docker && self.conn.is_some()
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

    /// Run a Docker step off the UI thread; connect to the URL it returns.
    fn docker_step(
        &mut self,
        label: String,
        work: impl FnOnce() -> anyhow::Result<Option<String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.message = Some(format!("{label}…").into());
        let job = cx.background_spawn(async move {
            work().and_then(|url| url.map(|u| db::connect_pg(&u)).transpose())
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match r {
                    Ok(Some(c)) => {
                        v.open(Ok(c), cx);
                        v.on_docker = true;
                        v.message = Some(format!("{label}: done").into());
                    }
                    Ok(None) => v.message = Some(format!("{label}: done").into()),
                    Err(e) => v.message = Some(format!("{label}: {e:#}").into()),
                }
                v.refresh_docker(cx);
            });
        }));
        cx.notify();
    }

    /// Start Studio's Postgres container (creating it the first time), make
    /// the project's database there, and connect to it.
    pub fn start_docker(&mut self, cx: &mut Context<Self>) {
        let db = self.docker_database(cx);
        self.docker_step(
            format!("Start Postgres in Docker, database {db}"),
            move || crate::docker_pg::start(&db).map(Some),
            cx,
        );
    }

    /// Remove the container and its volume.
    pub fn remove_docker(&mut self, cx: &mut Context<Self>) {
        if self.on_docker {
            self.conn = None;
            self.on_docker = false;
        }
        self.docker_step(
            "Delete the Postgres container and its data".into(),
            || crate::docker_pg::remove().map(|_| None),
            cx,
        );
    }

    pub fn connect_pg(&mut self, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_string();
        self.open(db::connect_pg(&url), cx);
    }

    fn folder(&self, kind: &str, cx: &App) -> Option<PathBuf> {
        Some(
            self.workspace
                .read(cx)
                .dir
                .join(kind)
                .join(db::dialect_dir(self.dialect()?)),
        )
    }

    /// Pending migrations, seed files and row counts, read off the UI thread.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(mig), Some(dialect)) = (
            self.conn.clone(),
            self.folder("migrations", cx),
            self.dialect(),
        ) else {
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
            let pending = db::sql_files(&mig)
                .into_iter()
                .map(|f| f.0)
                .filter(|n| !applied.contains(n))
                .collect();
            let seeds = seeds::list(&dir)
                .into_iter()
                .filter(|s| s.only.is_none_or(|d| d == dialect))
                .count();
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
            Some(State {
                pending,
                seeds,
                counts,
            })
        });
        cx.spawn(async move |this, cx| {
            if let Some(s) = job.await {
                let _ = this.update(cx, |v, cx| {
                    v.state = s;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder("migrations", cx) else {
            return;
        };
        let pending = self.state.pending.clone();
        self.run(
            "Apply migrations",
            move |c| {
                for (name, text) in db::sql_files(&dir)
                    .into_iter()
                    .filter(|f| pending.contains(&f.0))
                {
                    c.apply(&name, &text)?;
                }
                Ok(None)
            },
            cx,
        );
    }

    /// How many seed files are for the open database.
    pub fn seed_count(&self) -> usize {
        self.state.seeds
    }

    pub fn seed(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder("seeds", cx) else {
            return;
        };
        let project = self.workspace.read(cx).dir.clone();
        self.run(
            "Load seeds",
            move |c| {
                seeds::refresh(&project)?;
                for (name, text) in db::sql_files(&dir) {
                    c.batch(&text)
                        .map_err(|e| e.context(format!("in {name}")))?;
                }
                Ok(None)
            },
            cx,
        );
    }

    /// Start the project's database in the container over.
    pub fn reset_docker(&mut self, cx: &mut Context<Self>) {
        self.reset(Target::Docker, cx);
    }

    /// Start the SQLite file in the path box over.
    pub fn reset_sqlite(&mut self, cx: &mut Context<Self>) {
        self.reset(Target::Sqlite(self.sqlite_file(cx)), cx);
    }

    /// The open database as one to reset; a server of your own is not.
    fn open_target(&self) -> Option<Target> {
        match &*self.conn.as_ref()?.lock().ok()? {
            Conn::Sqlite(_, path) => Some(Target::Sqlite(path.clone())),
            Conn::Pg(..) => self.on_docker.then_some(Target::Docker),
        }
    }

    /// Wipe, migrate and seed off the UI thread, then use the new database.
    /// When a file fails, the old one stays in use.
    fn reset(&mut self, target: Target, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        let docker = matches!(target, Target::Docker);
        // Close the SQLite file before another takes its place.
        let reopen = match self.open_target() {
            Some(Target::Sqlite(p)) if !docker => {
                self.conn = None;
                Some(p)
            }
            _ => None,
        };
        self.busy = true;
        self.message = Some("Reset and reseed…".into());
        let job = cx.background_spawn(async move { reset::reset(&dir, &target) });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                let message = match r {
                    Ok((c, filled)) => {
                        v.open(Ok(c), cx);
                        v.on_docker = docker;
                        format!("Started over: {}", filled.summary())
                    }
                    Err(e) => {
                        if let Some(p) = reopen.filter(|p| p.exists()) {
                            v.open(db::open_sqlite(&p), cx);
                        }
                        format!("Not reset: {e:#}")
                    }
                };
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
                    .child(Button::new("setup").tooltip("Start Postgres in Docker, open a SQLite file or connect to a server; purge or delete it").small().map(|b| if connected { b.outline() } else { b.primary() }).label(if connected { "Database…" } else { "Set up a database…" }).on_click(cx.listener(|_, _, _, cx| cx.emit(DatabaseEvent::Setup)))),
            )
            .when(!connected, |d| {
                d.child(div().text_sm().text_color(theme.muted_foreground).child(
                    "No database yet. Set up one to apply the migrations, load seed data and try the row filters on \
                     real rows: Studio can run Postgres in Docker for you, or open a SQLite file.",
                ))
            })
            .when(connected, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(self.described.clone()))
                        .child(
                            Button::new("apply").tooltip("Run the migrations this database has not applied yet, each in a transaction").small().primary().disabled(self.busy || s.pending.is_empty())
                                .label(if s.pending.is_empty() { "Migrations applied".to_string() } else { format!("Apply {} migration(s)", s.pending.len()) })
                                .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                        )
                        .child(
                            Button::new("seed").tooltip("Load the seed files into this database as it is; Reset and reseed starts from an empty one").small().disabled(self.busy || s.seeds == 0)
                                .label(if s.seeds == 0 { "No seeds yet".to_string() } else { format!("Load {} seed file(s)", s.seeds) })
                                .on_click(cx.listener(|this, _, _, cx| this.seed(cx))),
                        )
                        .when_some(self.open_target(), |d, target| {
                            let asked = self.confirm_reset;
                            d.child(
                                Button::new("reset").tooltip("Wipe this database, apply every migration and load every seed file; if one fails, the old database stays").small().disabled(self.busy)
                                    .map(|b| if asked { b.danger() } else { b.outline() })
                                    .label(if asked { "Wipe every row? Click again" } else { "Reset and reseed" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm_reset = !this.confirm_reset;
                                        if !this.confirm_reset {
                                            this.reset(target.clone(), cx);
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
                        .when(!sqlite, |d| {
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

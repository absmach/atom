//! The Database panel of the SQL view: open or create a SQLite file or
//! connect to Postgres, apply the migrations, load seed data (written by
//! the agent on request) and query it.

use crate::db::{self, Conn, Rows};
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, Input, InputState},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_core::sql::{self, Dialect};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub enum DatabaseEvent {
    /// Hand the agent this task.
    Ask(String),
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
    seeds: Vec<String>,
    counts: Vec<(String, Option<i64>)>,
}

pub struct DatabaseView {
    workspace: Entity<Workspace>,
    path: Entity<InputState>,
    url: Entity<InputState>,
    query: Entity<EditorState>,
    conn: Option<Arc<Mutex<Conn>>>,
    described: String,
    state: State,
    result: Option<Result<Rows, String>>,
    plans: Option<Result<Vec<Plan>, String>>,
    message: Option<SharedString>,
    busy: bool,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DatabaseView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            s.set_value(".neutron/dev.sqlite", window, cx);
            s
        });
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("postgres://user:password@localhost/db"));
        let query = cx.new(|cx| EditorState::new(window, cx).soft_wrap(false));
        let subs = vec![cx.observe(&workspace, |this, _, cx| this.refresh(cx))];
        Self {
            workspace,
            path,
            url,
            query,
            conn: None,
            described: String::new(),
            state: State::default(),
            result: None,
            plans: None,
            message: None,
            busy: false,
            _task: None,
            _subs: subs,
        }
    }

    /// What the agent should know about the database, when one is open.
    pub fn described(&self) -> Option<String> {
        self.conn.as_ref().map(|_| self.described.clone())
    }

    fn materialized(&self, cx: &App) -> bool {
        self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.as_ref()).is_some_and(|s| s.models.values().any(|m| m.materialize))
    }

    pub fn dialect(&self) -> Option<Dialect> {
        self.conn.as_ref().map(|c| c.lock().map_or(Dialect::Sqlite, |c| c.dialect()))
    }

    /// Run `work` on the connection off the UI thread, then refresh.
    fn run(&mut self, label: &str, work: impl FnOnce(&mut Conn) -> anyhow::Result<Option<Rows>> + Send + 'static, cx: &mut Context<Self>) {
        let Some(conn) = self.conn.clone() else { return };
        self.busy = true;
        self.message = Some(format!("{label}…").into());
        let label = label.to_string();
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().map_err(|_| "the connection broke".to_string())?;
            work(&mut c).map_err(|e| format!("{e:#}"))
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match r {
                    Ok(Some(rows)) => {
                        v.result = Some(Ok(rows));
                        v.message = None;
                    }
                    Ok(None) => v.message = Some(format!("{label}: done").into()),
                    Err(e) => {
                        v.message = Some(format!("{label}: {e}").into());
                        if label == "Query" {
                            v.result = Some(Err(e));
                        }
                    }
                }
                v.refresh(cx);
            });
        }));
        cx.notify();
    }

    fn open(&mut self, opened: anyhow::Result<Conn>, cx: &mut Context<Self>) {
        match opened {
            Ok(c) => {
                // A file in the project reads best relative to it.
                let dir = self.workspace.read(cx).dir.display().to_string();
                self.described = c.describe().replace(&format!("{dir}/"), "");
                self.conn = Some(Arc::new(Mutex::new(c)));
                self.message = None;
                self.result = None;
                self.refresh(cx);
            }
            Err(e) => self.message = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn open_sqlite(&mut self, cx: &mut Context<Self>) {
        let p = self.path.read(cx).value().trim().to_string();
        let path = self.workspace.read(cx).dir.join(if p.is_empty() { ".neutron/dev.sqlite" } else { &p });
        self.open(db::open_sqlite(&path), cx);
    }

    fn connect_pg(&mut self, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_string();
        self.open(db::connect_pg(&url), cx);
    }

    fn folder(&self, kind: &str, cx: &App) -> Option<PathBuf> {
        Some(self.workspace.read(cx).dir.join(kind).join(db::dialect_dir(self.dialect()?)))
    }

    /// Pending migrations, seed files and row counts, read off the UI thread.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(mig), Some(seeds)) = (self.conn.clone(), self.folder("migrations", cx), self.folder("seeds", cx)) else {
            return;
        };
        let tables: Vec<String> = match (self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.as_ref()), self.dialect()) {
            (Some(s), Some(d)) => sql::tables(s, d).into_iter().map(|t| t.name).collect(),
            _ => Vec::new(),
        };
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().ok()?;
            let applied = c.applied().unwrap_or_default();
            let pending = db::sql_files(&mig).into_iter().map(|f| f.0).filter(|n| !applied.contains(n)).collect();
            let seeds = db::sql_files(&seeds).into_iter().map(|f| f.0).collect();
            let counts = tables
                .into_iter()
                .map(|t| {
                    let n = c.query(&format!("SELECT count(*) FROM \"{t}\"")).ok().and_then(|r| r.1.first()?.first()?.parse().ok());
                    (t, n)
                })
                .collect();
            Some(State { pending, seeds, counts })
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

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder("migrations", cx) else { return };
        let pending = self.state.pending.clone();
        self.run("Apply migrations", move |c| {
            for (name, text) in db::sql_files(&dir).into_iter().filter(|f| pending.contains(&f.0)) {
                c.apply(&name, &text)?;
            }
            Ok(None)
        }, cx);
    }

    fn seed(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder("seeds", cx) else { return };
        self.run("Load seeds", move |c| {
            for (name, text) in db::sql_files(&dir) {
                c.batch(&text).map_err(|e| e.context(format!("in {name}")))?;
            }
            Ok(None)
        }, cx);
    }

    /// SQLite only: delete the file and start over from an empty one.
    fn reset(&mut self, cx: &mut Context<Self>) {
        let path = {
            let Some(c) = &self.conn else { return };
            let guard = c.lock().ok();
            match guard.as_deref() {
                Some(Conn::Sqlite(_, p)) => p.clone(),
                _ => return,
            }
        };
        self.conn = None;
        let _ = std::fs::remove_file(&path);
        self.open(db::open_sqlite(&path), cx);
        self.message = Some("reset: an empty database; apply the migrations".into());
    }

    /// Put a statement in the query editor, without running it.
    pub fn set_query(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |e, cx| e.set_value(sql, window, cx));
        cx.notify();
    }

    pub fn run_query(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |e, cx| e.set_value(sql.clone(), window, cx));
        self.run("Query", move |c| c.query(&sql).map(Some), cx);
    }

    /// Run every model's list query through the database's planner, with
    /// sample caller values and no roles, so the relationship paths are the
    /// ones planned; flag whole-table scans.
    fn explain(&mut self, cx: &mut Context<Self>) {
        use neutron_core::list::{self, ListQuery, Value};
        let (Some(conn), Some(d)) = (self.conn.clone(), self.dialect()) else { return };
        let Some(schema) = self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.clone()) else { return };
        let none = std::collections::BTreeSet::new();
        let queries: Vec<(String, String)> = schema
            .models
            .values()
            .filter(|m| !m.join && m.access.action(neutron_core::policy::Action::Read).is_some())
            .filter_map(|m| {
                let l = list::list(&schema, &ListQuery { model: m.name.clone(), ..Default::default() }, Some(&none), d).ok()?;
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
            let mut c = conn.lock().map_err(|_| "the connection broke".to_string())?;
            queries
                .into_iter()
                .map(|(model, sql)| {
                    let (prefix, col, scan) = match d {
                        Dialect::Sqlite => ("EXPLAIN QUERY PLAN ", 3, "SCAN "),
                        Dialect::Postgres => ("EXPLAIN ", 0, "Seq Scan"),
                    };
                    let rows = c.query(&format!("{prefix}{sql}")).map_err(|e| format!("{model}: {e:#}"))?;
                    let lines: Vec<String> = rows.1.into_iter().filter_map(|r| r.get(col).cloned()).collect();
                    let scans = lines.iter().filter(|l| l.contains(scan)).cloned().collect();
                    Ok(Plan { model, lines, scans })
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
        let (Some(schema), Some(d)) = (self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.clone()), self.dialect()) else { return };
        let script = neutron_core::materialize::script(&schema, d);
        self.run("Build access tables", move |c| c.batch(&script).map(|_| None), cx);
    }

    /// Postgres only: apply the row-level security script.
    fn apply_rls(&mut self, cx: &mut Context<Self>) {
        let Some(schema) = self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.clone()) else { return };
        let script = neutron_core::rls::script(&schema);
        self.run("Apply row-level security", move |c| c.batch(&script).map(|_| None), cx);
    }

    fn ask_indexes(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(plans)) = &self.plans else { return };
        let scans: Vec<String> = plans
            .iter()
            .filter(|p| !p.scans.is_empty())
            .map(|p| format!("{}: {}", p.model, p.scans.join(" | ")))
            .collect();
        let task = format!(
            "The list queries scan whole tables on {} ({}). Find why with the neutron list and advise tools, add \
             @indexes to the entities in the .cedarschema files where an index serves the access rules or the lists \
             (field names, the tenant field first for tenant models), then write the migration with the migrate \
             tool. Do not change the policies. Small tables are scanned anyway: say so if that is all it is.",
            self.described,
            scans.join("; ")
        );
        cx.emit(DatabaseEvent::Ask(task));
    }

    fn ask_seed(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.dialect() else { return };
        let dir = db::dialect_dir(d);
        let task = format!(
            "Write seed data to exercise this project's access rules on the {dir} database ({}). Put it in \
             seeds/{dir}/0001_seed.sql (or the next numbered file there), for the tables the migrations in \
             migrations/{dir}/ create: read them first and use only their tables and columns. Cover at least two \
             tenants; in each, users holding every role through the membership table, one member with no role, \
             and a user from the other tenant; records of every model, owned by and shared with different users, \
             including the cases the policies single out (statuses, owners, members, optional fields set and \
             unset). Respect NOT NULL, CHECK, UNIQUE and foreign keys; give explicit ids and insert parents before \
             children. Make the file re-runnable: delete the rows of these tables first, children before parents. \
             Do not change the schema, policies, properties or migrations. When it is written, say so: it is \
             loaded from Studio's SQL view with Load seeds, and the row filters can then be tried against it.",
            self.described
        );
        cx.emit(DatabaseEvent::Ask(task));
    }
}

/// Rows as a table of fixed-width cells.
pub fn rows_table(rows: &Rows, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let cell = |s: &String| div().w(px(150.)).flex_shrink_0().px_2().py_0p5().overflow_hidden().whitespace_nowrap().child(s.clone());
    div()
        .id("rows")
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .child(div().flex().bg(theme.secondary).font_weight(FontWeight::BOLD).children(rows.0.iter().map(cell)))
        .children(rows.1.iter().map(|r| div().flex().border_t_1().border_color(theme.border).children(r.iter().map(cell))))
        .when(rows.1.is_empty(), |d| d.child(div().p_2().text_color(theme.muted_foreground).child("no rows")))
        .into_any_element()
}

impl Render for DatabaseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let connected = self.conn.is_some();
        let sqlite = self.dialect() == Some(Dialect::Sqlite);
        let s = self.state.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(220.)).child(Input::new(&self.path).small()))
                    .child(Button::new("open-sqlite").small().label("Open SQLite").on_click(cx.listener(|this, _, _, cx| this.open_sqlite(cx))))
                    .child(div().ml_2().flex_1().child(Input::new(&self.url).small()))
                    .child(Button::new("connect-pg").small().label("Connect Postgres").on_click(cx.listener(|this, _, _, cx| this.connect_pg(cx)))),
            )
            .when(!connected, |d| {
                d.child(div().text_sm().text_color(theme.muted_foreground).child(
                    "Open (or create) a SQLite file in the project, or connect to a Postgres database, to apply the \
                     migrations, load seed data and try the row filters on real rows.",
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
                            Button::new("apply").small().primary().disabled(self.busy || s.pending.is_empty())
                                .label(if s.pending.is_empty() { "Migrations applied".to_string() } else { format!("Apply {} migration(s)", s.pending.len()) })
                                .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                        )
                        .child(
                            Button::new("seed").small().disabled(self.busy || s.seeds.is_empty())
                                .label(if s.seeds.is_empty() { "No seeds yet".to_string() } else { format!("Load {} seed file(s)", s.seeds.len()) })
                                .on_click(cx.listener(|this, _, _, cx| this.seed(cx))),
                        )
                        .child(Button::new("ask-seed").small().label("Ask the agent for seed data").on_click(cx.listener(|this, _, _, cx| this.ask_seed(cx))))
                        .child(Button::new("explain").small().label("Explain lists").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.explain(cx))))
                        .when(self.materialized(cx), |d| {
                            d.child(Button::new("build-access").small().label("Build access tables").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.build_access(cx))))
                        })
                        .when(!sqlite, |d| {
                            d.child(Button::new("apply-rls").small().label("Apply row-level security").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.apply_rls(cx))))
                        })
                        .when(sqlite, |d| {
                            d.child(Button::new("reset").small().ghost().label("Reset (delete the file)").disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.reset(cx))))
                        }),
                )
                .child(div().flex().flex_wrap().gap_x_3().text_xs().text_color(theme.muted_foreground).children(s.counts.iter().map(|(t, n)| {
                    div().child(match n {
                        Some(n) => format!("{t} {n}"),
                        None => format!("{t} –"),
                    })
                })))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_start()
                        .child(div().flex_1().h(px(80.)).child(Editor::new(&self.query).h_full()))
                        .child(Button::new("run-db").small().primary().label("Run").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| {
                            let q = this.query.read(cx).value().to_string();
                            this.run_query(q, window, cx);
                        }))),
                )
            })
            .when_some(self.message.clone(), |d, m| d.child(div().text_xs().text_color(theme.warning).child(m)))
            .map(|d| match &self.plans {
                None => d,
                Some(Err(e)) => d.child(div().text_xs().text_color(theme.danger).child(e.clone())),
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
                                d.child(Button::new("ask-indexes").xsmall().label("Ask the agent to fix the scans").on_click(cx.listener(|this, _, _, cx| this.ask_indexes(cx))))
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
            .map(|d| match &self.result {
                Some(Ok(rows)) => d.child(rows_table(rows, cx)),
                Some(Err(e)) => d.child(div().text_sm().text_color(theme.danger).child(e.clone())),
                None => d,
            })
    }
}

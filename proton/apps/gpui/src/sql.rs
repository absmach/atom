//! SQL: the schema (generated, after each migration, in the database), the
//! migration and seed files (opened in your editor), the database, a query
//! box, and the generated row filters and scripts, which stay as proved.

use crate::database::DatabaseView;
use crate::db;
use crate::query::QueryView;
use crate::sandbox;
use crate::schema_view::SchemaView;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    select::{Select, SelectEvent, SelectState},
    theme::ActiveTheme as _,
    Disableable as _, IndexPath, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::migrations::{self, Migrations};
use proton_cli::seeds::{self, Seed};
use proton_core::migrate::Change;
use proton_core::policy::{Action, Target};
use proton_core::sql::{self, Dialect};
use std::collections::HashSet;
use std::path::PathBuf;

const NO_ROLE: &str = "none";

struct Filter {
    model: String,
    target: String,
    sql: String,
}

struct Data {
    /// Postgres row-level security, for the Postgres dialect.
    rls: Option<String>,
    /// The access tables of the `@materialize` models, when there are any.
    materialize: Option<String>,
    advice: Vec<proton_core::advise::Advice>,
    filters: Vec<Filter>,
    migrations: Migrations,
    seeds: Vec<Seed>,
    /// What is wrong with the seeds in the fixture format.
    seed_errors: Vec<String>,
}

fn compute(ws: &Workspace, d: Dialect, role: Option<&str>) -> Result<Data, String> {
    let p = ws.project.as_ref().ok_or("the project could not be read")?;
    let s = p
        .schema
        .as_ref()
        .ok_or("the sources do not compile; see Design")?;
    let roles = role.map(|r| s.role_closure(&[r.to_string()]));
    let mut filters = Vec::new();
    for m in s.models.values().filter(|m| !m.access.is_empty()) {
        let mut targets: Vec<Target> = Action::ALL.into_iter().map(Target::Action).collect();
        for (f, rules) in &m.access.fields {
            targets.extend(rules.keys().map(|fa| Target::Field(f.clone(), *fa)));
        }
        for t in targets {
            filters.push(Filter {
                model: m.name.clone(),
                target: proton_core::smt::target_label(&t),
                sql: sql::select(s, &m.name, &t, roles.as_ref(), d),
            });
        }
        // The list query: readable records, hidden fields NULL.
        let q = proton_core::list::ListQuery {
            model: m.name.clone(),
            ..Default::default()
        };
        if let Ok(l) = proton_core::list::list(s, &q, roles.as_ref(), d) {
            filters.push(Filter {
                model: m.name.clone(),
                target: "list".into(),
                sql: l.sql,
            });
        }
    }
    let migrations = migrations::load(&ws.dir, s, d).map_err(|e| format!("{e:#}"))?;
    Ok(Data {
        // Atom applies the rules in the SQL it runs; Postgres's row-level
        // security is for Proton's own runtime.
        rls: (d == Dialect::Postgres && s.runtime == proton_core::Runtime::Proton)
            .then(|| proton_core::rls::script(s)),
        materialize: Some(proton_core::materialize::script(s, d)).filter(|m| !m.is_empty()),
        advice: proton_core::advise::advise(s),
        filters,
        migrations,
        seeds: seeds::list(&ws.dir),
        seed_errors: seeds::read(&ws.dir, s).err().unwrap_or_default(),
    })
}

/// What a change does, for its card: a short verb and what it acts on.
fn describe(c: &Change) -> (&'static str, String) {
    let first = c
        .sql
        .lines()
        .find(|l| !l.trim_start().starts_with("--"))
        .unwrap_or("")
        .trim();
    let quoted: Vec<&str> = first.split('"').skip(1).step_by(2).collect();
    let on = match quoted.as_slice() {
        [t, col, ..] if first.contains("COLUMN") => format!("{t}.{col}"),
        [t, ..] => t.to_string(),
        [] => first.chars().take(60).collect(),
    };
    let verb = match first
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
    {
        v if v.starts_with("CREATE TABLE") => "new table",
        v if v.starts_with("CREATE UNIQUE INDEX") || v.starts_with("CREATE INDEX") => "new index",
        v if v.starts_with("DROP TABLE") => "drop table",
        v if v.starts_with("DROP INDEX") => "drop index",
        _ if first.to_ascii_uppercase().contains("ADD COLUMN") => "new column",
        _ if first.to_ascii_uppercase().contains("DROP COLUMN") => "drop column",
        v if v.starts_with("ALTER TABLE") => "change table",
        _ => "change",
    };
    (verb, on)
}

/// A pending change as it would read in the migration file.
fn change_text(c: &Change) -> String {
    let body = if c.commented {
        c.sql
            .lines()
            .map(|l| {
                if l.starts_with("--") {
                    l.to_string()
                } else {
                    format!("-- {l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        c.sql.clone()
    };
    match &c.note {
        Some(n) => format!("-- review: {n}\n{body}"),
        None => body,
    }
}

pub enum SqlEvent {
    /// Hand the agent this task.
    Ask(String),
}

impl EventEmitter<SqlEvent> for SqlView {}

pub struct SqlView {
    workspace: Entity<Workspace>,
    dialect: Dialect,
    role: Option<String>,
    roles: Entity<SelectState<Vec<SharedString>>>,
    data: Result<Data, String>,
    name: Entity<InputState>,
    note: SharedString,
    schema: Entity<SchemaView>,
    show_schema: bool,
    scroll: ScrollHandle,
    query: Entity<QueryView>,
    pub database: Entity<DatabaseView>,
    /// The folding sections that are open.
    open: HashSet<&'static str>,
    /// Squash was clicked once: the next click squashes.
    squash_asked: bool,
    _subs: Vec<Subscription>,
}

impl SqlView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let roles = cx.new(|cx| {
            SelectState::new(
                vec![SharedString::from(NO_ROLE)],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("what it does"));
        let database = cx.new(|cx| DatabaseView::new(workspace.clone(), window, cx));
        let schema = cx.new(|cx| SchemaView::new(workspace.clone(), cx));
        let query = cx.new(|cx| QueryView::new(workspace.clone(), database.clone(), window, cx));
        let subs = vec![
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                this.refresh(window, cx)
            }),
            cx.subscribe_in(
                &roles,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    let SelectEvent::Confirm(v) = ev;
                    this.role = v
                        .as_ref()
                        .filter(|r| r.as_ref() != NO_ROLE)
                        .map(|r| r.to_string());
                    this.refresh(window, cx);
                },
            ),
            // The schema sidebar shows the connected database too.
            cx.observe(&database, |this, db, cx| {
                let conn = db.read(cx).conn();
                this.schema.update(cx, |s, cx| s.set_database(conn, cx));
                cx.notify();
            }),
            // Completion follows the schema version in view.
            cx.observe(&schema, |this, s, cx| {
                let names = s.read(cx).names();
                this.query.update(cx, |q, _| q.set_names(names));
            }),
        ];
        // The dialect the project has migrations for; Postgres when both or none.
        let has = |d| {
            let dir = workspace.read(cx).dir.join("migrations");
            dir.join(db::dialect_dir(d)).is_dir()
        };
        let dialect = if has(Dialect::Sqlite) && !has(Dialect::Postgres) {
            Dialect::Sqlite
        } else {
            Dialect::Postgres
        };
        schema.update(cx, |s, cx| s.set_dialect(dialect, cx));
        let mut v = Self {
            workspace,
            dialect,
            role: None,
            roles,
            data: Err(String::new()),
            name,
            note: "".into(),
            squash_asked: false,
            schema,
            show_schema: false,
            scroll: ScrollHandle::new(),
            query,
            database,
            open: HashSet::new(),
            _subs: subs,
        };
        v.refresh(window, cx);
        v
    }

    /// Whether there are migrations, and whether the model is ahead of them.
    pub fn migrated(&self) -> (bool, bool) {
        self.data.as_ref().map_or((true, false), |d| {
            (!d.migrations.files.is_empty(), !d.migrations.up_to_date())
        })
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        self.data = compute(ws, self.dialect, self.role.as_deref());
        let roles: Vec<SharedString> = std::iter::once(NO_ROLE.to_string())
            .chain(
                ws.project
                    .iter()
                    .flat_map(|p| p.schema.iter())
                    .flat_map(|s| s.roles.clone()),
            )
            .map(SharedString::from)
            .collect();
        let at = self
            .role
            .as_ref()
            .and_then(|r| roles.iter().position(|x| x.as_ref() == r))
            .unwrap_or(0);
        self.roles.update(cx, |s, cx| {
            s.set_items(roles, window, cx);
            s.set_selected_index(Some(IndexPath::new(at)), window, cx);
        });
        cx.notify();
    }

    fn set_dialect(&mut self, d: Dialect, window: &mut Window, cx: &mut Context<Self>) {
        self.dialect = d;
        self.schema.update(cx, |s, cx| s.set_dialect(d, cx));
        self.refresh(window, cx);
    }

    /// Open a file or folder of the project with the system's default app.
    fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.exists() {
            cx.open_url(&format!("file://{}", path.display()));
        } else {
            self.note = format!("{} does not exist yet", path.display()).into();
            cx.notify();
        }
    }

    /// Declare an advised index in the schema, as `@indexes` on its model.
    fn add_index(&mut self, model: &str, fields: &[String], cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some((file, text)) = crate::model_edit::declaring(ws, model) else {
            self.note = format!("{model} is not declared in the sources").into();
            cx.notify();
            return;
        };
        self.note = match crate::schema_edit::add_index(&text, model, fields)
            .and_then(|t| ws.save(&file, &t).map_err(|e| e.to_string()))
        {
            Ok(()) => format!(
                "added @indexes(\"{}\") to {model}; generate a migration for it",
                fields.join(", ")
            )
            .into(),
            Err(e) => e.into(),
        };
        cx.notify();
    }

    fn generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().to_string();
        let ws = self.workspace.read(cx);
        let written = (|| {
            let s = ws
                .project
                .as_ref()
                .and_then(|p| p.schema.as_ref())
                .ok_or("no schema")?;
            migrations::load(&ws.dir, s, self.dialect)
                .and_then(|m| m.write(&ws.dir, s, &name))
                .map_err(|e| format!("{e:#}"))
        })();
        self.note = match written {
            Ok(Some(f)) => format!("wrote {f}").into(),
            Ok(None) => "up to date".into(),
            Err(e) => e.into(),
        };
        self.name.update(cx, |n, cx| n.set_value("", window, cx));
        self.refresh(window, cx);
    }

    /// The migration and seed files, with what the open database has applied.
    fn files(&self, d: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let dir = self.workspace.read(cx).dir.clone();
        let db = self.database.read(cx);
        let pending: Option<Vec<String>> = (db.dialect() == Some(self.dialect))
            .then(|| db.pending().map(|p| p.to_vec()))
            .flatten();
        let open_folder = |path: PathBuf, shown: String, cx: &mut Context<Self>| {
            let id = SharedString::from(format!("dir-{shown}"));
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(shown),
                )
                .child(
                    Button::new(id)
                        .tooltip("Open the folder in your file manager")
                        .small()
                        .ghost()
                        .label("Open folder")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_path(path.clone(), cx)),
                        ),
                )
        };
        // A file: its name, what to say of it, and a button to open it.
        let row = |path: PathBuf,
                   shown: String,
                   says: Option<(&'static str, Hsla)>,
                   cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.clone())
                        .child(shown),
                )
                .when_some(says, |el, (text, color)| {
                    el.child(div().text_color(color).child(text))
                })
                .child(
                    Button::new(SharedString::from(format!("open-{}", path.display())))
                        .tooltip("Open in your default editor")
                        .small()
                        .ghost()
                        .label("Open")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_path(path.clone(), cx)),
                        ),
                )
        };
        let none = || {
            div()
                .pl_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("none yet")
        };
        let kept = format!("migrations/{}", db::dialect_dir(self.dialect));
        let base = dir.join(&kept);
        let mut migrations = vec![open_folder(base.clone(), kept, cx)];
        for f in &d.migrations.files {
            let shown = match f.edited {
                true => format!("{} ✎", f.name),
                false => f.name.clone(),
            };
            let says = pending.as_ref().map(|p| match p.contains(&f.name) {
                true => ("pending", theme.warning),
                false => ("✓ applied", theme.success),
            });
            migrations.push(row(base.join(&f.name), shown, says, cx));
        }
        if d.migrations.files.is_empty() {
            migrations.push(none());
        }
        let mut seeds = vec![open_folder(dir.join("seeds"), "seeds".into(), cx)];
        for f in &d.seeds {
            // Fixtures load into any database, and need no word about it.
            let says = f.only.map(|d| match d {
                Dialect::Postgres => ("SQL, for Postgres only", theme.muted_foreground),
                Dialect::Sqlite => ("SQL, for SQLite only", theme.muted_foreground),
            });
            let shown = f.file.trim_start_matches("seeds/").to_string();
            seeds.push(row(dir.join(&f.file), shown, says, cx));
        }
        if d.seeds.is_empty() {
            seeds.push(none());
        }
        let wrong = d.seed_errors.iter().map(|e| {
            div()
                .pl_3()
                .text_sm()
                .text_color(theme.danger)
                .child(e.clone())
        });
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                section(
                    "Migrations",
                    "They make and change the tables. ✎ marks one changed by hand.",
                    cx,
                )
                .children(migrations)
                .when(d.migrations.files.len() > 1, |el| {
                    el.child(self.squash_row(d, cx))
                })
                .children(self.drift(cx))
                .child(self.pending(d, cx)),
            )
            .child(
                section(
                    "Seeds",
                    "Sample people and records, loaded on a reset. The same .toml files fill \
                     Postgres and SQLite.",
                    cx,
                )
                .children(seeds)
                .children(wrong),
            )
    }

    /// Replace the dialect's migration files with one, from the model.
    fn squash(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(schema) = ws.project.as_ref().and_then(|p| p.schema.clone()) else {
            return;
        };
        self.squash_asked = false;
        self.note = match migrations::squash(&ws.dir, &schema, self.dialect, false) {
            Ok(Some(file)) => format!("squashed into {file}: a database that applied the old files needs to start fresh (Purge in the Database dialog)").into(),
            Ok(None) => "nothing to squash".into(),
            Err(e) => format!("{e:#}").into(),
        };
        cx.notify();
    }

    /// Squash, or have the agent do it when files were changed by hand.
    fn squash_row(&self, d: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let files = &d.migrations.files;
        let edited: Vec<String> = files
            .iter()
            .filter(|f| f.edited)
            .map(|f| f.name.clone())
            .collect();
        let dir = format!("migrations/{}", db::dialect_dir(self.dialect));
        let task = format!(
            "Squash the migrations in {dir}/ into one file, now that the model has settled: call the proton migrate tool \
             with squash: true and force: true (dialect {}), which writes {dir}/0001_init.sql from the model. {}Then check \
             with the proton check tool (migrations: true) that the migrations match the schema. Do not change the Cedar \
             schema or policies.",
            db::dialect_dir(self.dialect),
            if edited.is_empty() {
                String::new()
            } else {
                format!(
                    "These files were changed by hand: {}. Before squashing, read them (git has them too) and afterwards add \
                     what their edits did that the new file lacks (indexes, extra statements, data fixes) to the end of \
                     0001_init.sql. ",
                    edited.join(", ")
                )
            }
        );
        let asked = self.squash_asked;
        div()
            .pl_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                Button::new("squash")
                    .small()
                    .map(|b| if asked { b.danger() } else { b.outline() })
                    .label(if asked { format!("Replace {} files with one? Click again", files.len()) } else { format!("Squash {} files into one", files.len()) })
                    .tooltip("Once the model has settled: one migration that creates the tables as they stand. A database that applied the old files needs to start fresh.")
                    .disabled(!edited.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.squash_asked {
                            this.squash(cx);
                        } else {
                            this.squash_asked = true;
                            cx.notify();
                        }
                    })),
            )
            .child(Button::new("ask-squash").small().ghost().label("Ask the agent to squash").tooltip("The agent squashes and carries hand edits over").on_click(cx.listener(move |_, _, _, cx| cx.emit(SqlEvent::Ask(task.clone())))))
            .when(!edited.is_empty(), |d| d.child(div().text_sm().text_color(theme.warning).child("✎ files changed by hand: the agent keeps their edits")))
    }

    /// Where the migrations no longer give the tables Cedar describes.
    fn drift(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let findings = self.schema.read(cx).drift()?;
        let dir = self
            .workspace
            .read(cx)
            .dir
            .join("migrations")
            .join(db::dialect_dir(self.dialect));
        let errors = findings.iter().filter(|f| f.error).count();
        let task = format!(
            "The {} migrations no longer give the tables the Cedar schema describes: {}. Fix it with a new migration in \
             migrations/{}/ (do not edit migrations that may have run): match the columns, types, NULL, defaults, \
             foreign keys, unique and check constraints Cedar gives; indexes and extra nullable columns may stay. Check \
             with the proton check tool (migrations: true). Do not change the Cedar schema to match the SQL unless I ask.",
            db::dialect_dir(self.dialect),
            findings.iter().map(|f| format!("{} {}{}", f.code, f.message, f.file.as_ref().map(|x| format!(" (from {x})")).unwrap_or_default())).collect::<Vec<_>>().join("; "),
            db::dialect_dir(self.dialect),
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_sm().text_color(if findings.is_empty() { theme.success } else if errors > 0 { theme.danger } else { theme.warning }).child(if findings.is_empty() {
                            "● They give the tables the model describes".to_string()
                        } else {
                            let count = |n: usize, one: &str| match n {
                                0 => None,
                                1 => Some(format!("1 {one}")),
                                n => Some(format!("{n} {one}s")),
                            };
                            let counts = [count(errors, "error"), count(findings.len() - errors, "warning")];
                            let counts: Vec<String> = counts.into_iter().flatten().collect();
                            format!("The migrations differ from Cedar: {}", counts.join(", "))
                        }))
                        .when(!findings.is_empty(), |d| {
                            d.child(Button::new("ask-drift").small().label("Ask the agent to fix the drift").tooltip("Hand these differences to the agent, to write a migration that fixes them").on_click(cx.listener(
                                move |_, _, _, cx| cx.emit(SqlEvent::Ask(task.clone())),
                            )))
                        }),
                )
                .children(findings.iter().enumerate().map(|(i, f)| {
                    let path = f.file.as_ref().map(|file| dir.join(file));
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .text_sm()
                        .child(div().text_color(if f.error { theme.danger } else { theme.warning }).child(f.code))
                        .child(
                            div().flex_1().min_w_0().child(f.message.clone()).child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(f.file.clone().unwrap_or_else(|| "not in a migration yet".into())),
                            ),
                        )
                        .when_some(path, |d, path| {
                            d.child(Button::new(("drift-open", i)).small().ghost().label("Open").tooltip("Open the migration that brought this in").on_click(cx.listener(move |this, _, _, cx| this.open_path(path.clone(), cx))))
                        })
                }))
                .into_any_element(),
        )
    }

    /// Table changes not in a migration yet, and the index advice.
    fn pending(&self, d: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let m = &d.migrations;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .map(|el| {
                if m.up_to_date() {
                    return el.child(div().text_sm().text_color(theme.success).child("● Nothing waits for a migration"));
                }
                let changes = m.pending.len() + usize::from(m.view_change().is_some());
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.warning)
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(format!("{changes} change(s) not in a migration yet")))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(px(120.)).child(Input::new(&self.name).small()))
                                .child(
                                    Button::new("generate").tooltip("Write these changes as the next migration file")
                                        .primary()
                                        .small()
                                        .label(if m.files.is_empty() { "Create first migration" } else { "Generate migration" })
                                        .on_click(cx.listener(|this, _, window, cx| this.generate(window, cx))),
                                ),
                        )
                        .children(m.pending.iter().map(|c| {
                            let (verb, on) = describe(c);
                            let color = if c.note.is_some() { theme.warning } else { theme.primary };
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().flex().items_center().gap_2().text_sm()
                                    .child(crate::ui::pill(if c.note.is_some() { "review" } else { verb }, color))
                                    .child(div().font_family(mono.clone()).child(on)))
                                .when_some(c.note.clone(), |d, n| d.child(div().text_xs().text_color(theme.warning).child(n)))
                                .when(c.commented, |d| d.child(div().text_xs().text_color(theme.muted_foreground).child("Left commented out: Proton will not run it; edit the file to decide.")))
                                .child(crate::ui::sql(&change_text(c), false, cx))
                        }))
                        .when_some(m.view_change(), |d, view| {
                            d.child(div().flex().flex_col().gap_1()
                                .child(div().flex().items_center().gap_2().text_sm()
                                    .child(crate::ui::pill("Atom", theme.link))
                                    .child(div().font_family(mono.clone()).child("principal_info")))
                                .child(div().text_xs().text_color(theme.muted_foreground).child("Atom's view of every caller, remade over the principal models' tables."))
                                .when_some(view, |d, v| d.child(crate::ui::sql(v, false, cx))))
                        }),
                )
            })
            .when(!d.advice.is_empty(), |el| {
                el.child(div().text_sm().font_weight(FontWeight::BOLD).child("Index advice"))
                    .children(d.advice.iter().enumerate().map(|(i, a)| {
                        let (model, fields) = (a.model.clone(), a.fields.clone());
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().font_family(mono.clone()).child(format!("{} ({})", a.model, a.fields.join(", "))))
                            .child(div().flex_1().min_w_0().text_color(theme.muted_foreground).child(a.reason.clone()))
                            .map(|el| {
                                if a.declarable {
                                    el.child(Button::new(("index", i)).tooltip("Add this index to the model's @indexes in the schema").small().label("Add to schema").on_click(cx.listener(move |this, _, _, cx| this.add_index(&model, &fields, cx))))
                                } else {
                                    el.child(div().text_color(theme.muted_foreground).child("generated: declare it with @through"))
                                }
                            })
                    }))
            })
    }

    /// A section that folds, open when its name is in `open`.
    fn fold(
        &self,
        key: &'static str,
        title: String,
        body: impl FnOnce() -> AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.open.contains(key);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(key)
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .font_weight(FontWeight::BOLD)
                    .hover(|s| s.text_color(theme.link))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(key) {
                            this.open.insert(key);
                        }
                        cx.notify();
                    }))
                    .child(if open { "▾" } else { "▸" })
                    .child(title),
            )
            .when(open, |el| el.child(body()))
            .into_any_element()
    }

    fn filters(&self, d: &Data, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let falsy = if self.dialect == Dialect::Sqlite {
            "0"
        } else {
            "FALSE"
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().text_color(theme.muted_foreground).child(
                "Generated from the policies, as proved. Click one to put it in the query box, with sample values and every role taken as not held; or pick a role to take as held.",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child("Role")
                    .child(div().w(px(180.)).child(Select::new(&self.roles).small())),
            )
            .children(d.filters.iter().enumerate().map(|(i, f)| {
                let pick = sandbox::sample_without_roles(&f.model, &f.target, &f.sql, falsy);
                div()
                    .id(("filter", i))
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme.primary))
                    .tooltip(crate::ui::tip("Put this in the query box, with sample values"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let q = pick.clone();
                        this.query.update(cx, |v, cx| v.set_query(q, window, cx));
                        // The query box is at the top.
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
                    .child(div().flex().gap_2().text_sm().child(div().font_weight(FontWeight::BOLD).child(f.model.clone())).child(div().font_family(mono.clone()).child(f.target.clone())))
                    .child(crate::ui::sql(&f.sql, true, cx))
            }))
            .into_any_element()
    }
}

/// A part of the view: its name, and what it is for.
fn section(name: &'static str, note: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().font_weight(FontWeight::BOLD).child(name))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(note),
        )
}

fn script(text: String, note: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(note),
        )
        .child(crate::ui::sql(&text, false, cx))
        .into_any_element()
}

impl Render for SqlView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dialect = self.dialect;
        let bar = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("schema-toggle")
                    .tooltip("Show or hide the tables, as the model, each migration and the database have them")
                    .small()
                    .label("Tables")
                    .map(|b| crate::ui::chosen(b, self.show_schema, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_schema = !this.show_schema;
                        cx.notify();
                    })),
            )
            .child(div().ml_2().text_sm().child("For"))
            .children(
                [(Dialect::Postgres, "Postgres"), (Dialect::Sqlite, "SQLite")].map(|(d, label)| {
                    Button::new(label)
                        .small()
                        .label(label)
                        .map(|b| crate::ui::chosen(b, dialect == d, cx))
                        .tooltip(format!("Show the SQL, migrations and schema for {label}"))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.set_dialect(d, window, cx)),
                        )
                }),
            )
            .child(
                div()
                    .ml_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.note.clone()),
            );
        let main = match &self.data {
            Err(e) => div()
                .p_4()
                .text_color(theme.danger)
                .child(e.clone())
                .into_any_element(),
            Ok(d) => {
                let filters = self.filters(d, cx);
                // Beside each other where there is room, else one below the other.
                let half = || div().flex_1().min_w(px(400.)).flex().flex_col().gap_5();
                let tables = half().child(self.database.clone()).child(self.files(d, cx));
                // Long, and wide as SQL is: below both, over the whole width.
                let mut below = div().flex().flex_col().gap_5().child(self.fold(
                    "filters",
                    format!("Row filters and list queries ({})", d.filters.len()),
                    || filters,
                    cx,
                ));
                if let Some(rls) = d.rls.clone() {
                    let body = script(rls, "The same rules enforced by Postgres on every query: the application sets proton.caller, proton.caller_kind and proton.tenant; membership and roles come from the membership table. Apply it as the tables' owner.", cx);
                    below = below.child(self.fold("rls", "Row-level security".into(), || body, cx));
                }
                if let Some(m) = d.materialize.clone() {
                    let body = script(m, "Who may read each record of the @materialize models, kept in access tables by triggers; their list queries look it up.", cx);
                    below = below.child(self.fold(
                        "materialize",
                        "Materialized access".into(),
                        || body,
                        cx,
                    ));
                }
                div()
                    .id("sql-main")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_start()
                            .gap_6()
                            .child(tables)
                            .child(half().child(self.query.clone())),
                    )
                    .child(below.flex_shrink_0())
                    .into_any_element()
            }
        };
        div().size_full().flex().flex_col().child(bar).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(self.show_schema, |el| {
                    el.child(
                        div()
                            .w(px(300.))
                            .flex_shrink_0()
                            .h_full()
                            .border_r_1()
                            .border_color(theme.border)
                            .child(self.schema.clone()),
                    )
                })
                .child(main),
        )
    }
}

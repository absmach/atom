//! The schema sidebar of the Data tab: the tables as Proton generates them
//! from the Cedar sources, as they stand after each migration in order, and
//! in the connected database, each marked against the one before it.
//!
//! Versions are rebuilt by running the SQL in a scratch database of the
//! dialect (SQLite in memory, Postgres in the local Docker container) and
//! reading its catalog, so hand-edited migrations show as they really are.

use crate::db::{self, Conn, Shape, TableShape};
use crate::workspace::Workspace;
use gpui_kit::component::theme::ActiveTheme as _;
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::sql::{self, Dialect};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

type SchemaInputs = (Dialect, String, Vec<(String, String)>);
type ShapeResult = Result<Shape, String>;

struct Version {
    label: String,
    shape: ShapeResult,
    /// What this version is compared with: the previous migration, or for
    /// the Cedar and database versions, the last migration.
    base: Option<usize>,
}

pub struct SchemaView {
    workspace: Entity<Workspace>,
    dialect: Dialect,
    versions: Vec<Version>,
    selected: usize,
    open: HashSet<String>,
    /// What the versions were built from, to rebuild only on change.
    built: Option<SchemaInputs>,
    loading: bool,
    database: Option<Arc<Mutex<Conn>>>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// Run `ddl` and each file in turn in a fresh scratch database, reading the
/// shape after each.
fn replay(
    d: Dialect,
    ddl: &str,
    files: &[(String, String)],
) -> (ShapeResult, Vec<(String, ShapeResult)>) {
    let scratch = || match d {
        Dialect::Sqlite => db::memory(),
        Dialect::Postgres => db::scratch_pg(),
    };
    let err = |e: anyhow::Error| format!("{e:#}");
    let cedar = scratch().and_then(|mut c| {
        let r = c.batch(ddl).and_then(|_| c.shape());
        c.drop_scratch();
        r
    });
    let mut steps = Vec::new();
    match scratch() {
        Err(e) => steps.extend(
            files
                .iter()
                .map(|(n, _)| (n.clone(), Err(err(anyhow::anyhow!("{e:#}"))))),
        ),
        Ok(mut c) => {
            for (name, text) in files {
                let r = c.batch(text).and_then(|_| c.shape()).map_err(err);
                let failed = r.is_err();
                steps.push((name.clone(), r));
                if failed {
                    break;
                }
            }
            c.drop_scratch();
        }
    }
    (cedar.map_err(err), steps)
}

/// How a table or column differs from the base version.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Same,
    Added,
    Changed,
    Removed,
}

impl SchemaView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&workspace, |this, _, cx| this.rebuild(cx))];
        let mut v = Self {
            workspace,
            dialect: Dialect::Postgres,
            versions: Vec::new(),
            selected: 0,
            open: HashSet::new(),
            built: None,
            loading: false,
            database: None,
            _task: None,
            _subs: subs,
        };
        v.rebuild(cx);
        v
    }

    pub fn set_dialect(&mut self, d: Dialect, cx: &mut Context<Self>) {
        if self.dialect != d {
            self.dialect = d;
            self.rebuild(cx);
        }
    }

    /// The connected database, shown as the last version when its dialect
    /// is this one.
    pub fn set_database(&mut self, conn: Option<Arc<Mutex<Conn>>>, cx: &mut Context<Self>) {
        let same = match (&conn, &self.database) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.database = conn;
            self.built = None;
            self.rebuild(cx);
        }
    }

    /// Where the migrations differ from what Cedar describes, each with the
    /// migration that brought it in; none until the versions are built, or
    /// when there are no migrations or one of them fails to run.
    pub fn drift(&self) -> Option<Vec<proton_cli::drift::Finding>> {
        let cedar = self.versions.first()?.shape.as_ref().ok()?;
        let steps: Vec<(String, Shape)> = self
            .versions
            .iter()
            .skip(1)
            .filter(|v| !v.label.starts_with("Database: "))
            .map(|v| Some((v.label.clone(), v.shape.clone().ok()?)))
            .collect::<Option<_>>()?;
        (!steps.is_empty()).then(|| proton_cli::drift::findings(cedar, &steps))
    }

    /// Table and column names of the selected version, for completion.
    pub fn names(&self) -> Vec<String> {
        let Some(Ok(shape)) = self.versions.get(self.selected).map(|v| &v.shape) else {
            return Vec::new();
        };
        let mut out: Vec<String> = shape
            .iter()
            .flat_map(|t| {
                std::iter::once(t.name.clone()).chain(t.columns.iter().map(|c| c.name.clone()))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(schema) = ws.project.as_ref().and_then(|p| p.schema.as_ref()) else {
            return;
        };
        let d = self.dialect;
        let atom = schema.runtime == proton_core::Runtime::Atom;
        let ddl = sql::ddl(schema, d);
        let files = db::sql_files(&ws.dir.join("migrations").join(db::dialect_dir(d)));
        let key = (d, ddl.clone(), files.clone());
        if self.built.as_ref() == Some(&key) {
            return;
        }
        self.built = Some(key);
        self.loading = true;
        let database = self.database.clone();
        let job = cx.background_spawn(async move {
            let (cedar, steps) = replay(d, &ddl, &files);
            let live = database.and_then(|c| {
                let mut c = c.lock().ok()?;
                (c.dialect() == d).then(|| (c.describe(), c.shape().map_err(|e| format!("{e:#}"))))
            });
            // Once the app ran, Atom keeps tables of its own there.
            let live = live.map(|(name, shape)| {
                let ours = |t: &TableShape| {
                    let mut known = std::iter::once(&cedar).chain(steps.iter().map(|s| &s.1));
                    known.any(|v| v.as_ref().is_ok_and(|v| v.iter().any(|k| k.name == t.name)))
                };
                let shape = match atom {
                    true => shape.map(|s: Shape| s.into_iter().filter(ours).collect()),
                    false => shape,
                };
                (name, shape)
            });
            (cedar, steps, live)
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (cedar, steps, live) = job.await;
            let _ = this.update(cx, |v, cx| {
                let last = (!steps.is_empty()).then_some(steps.len());
                let mut versions = vec![Version {
                    label: "Generated from Cedar".into(),
                    shape: cedar,
                    base: last,
                }];
                for (i, (name, shape)) in steps.into_iter().enumerate() {
                    versions.push(Version {
                        label: name,
                        shape,
                        base: (i > 0).then_some(i),
                    });
                }
                if let Some((name, shape)) = live {
                    versions.push(Version {
                        label: format!("Database: {name}"),
                        shape,
                        base: last,
                    });
                }
                // Keep the selection on the same step when it still exists.
                v.selected = v.selected.min(versions.len().saturating_sub(1));
                v.versions = versions;
                v.loading = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn table_mark(t: &TableShape, base: Option<&Shape>) -> Mark {
        match base.map(|b| b.iter().find(|x| x.name == t.name)) {
            None => Mark::Same,
            Some(None) => Mark::Added,
            Some(Some(b)) if b == t => Mark::Same,
            Some(Some(_)) => Mark::Changed,
        }
    }
}

impl Render for SchemaView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let color = |m: Mark| match m {
            Mark::Same => theme.foreground,
            Mark::Added => theme.success,
            Mark::Changed => theme.warning,
            Mark::Removed => theme.danger,
        };
        let versions = div()
            .flex()
            .flex_col()
            .children(self.versions.iter().enumerate().map(|(i, v)| {
                let on = i == self.selected;
                div()
                    .id(("version", i))
                    .tooltip(crate::ui::tip("Show the tables at this step"))
                    .flex()
                    .gap_2()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .when(on, |d| d.bg(theme.secondary))
                    .hover(|s| s.bg(theme.secondary.opacity(0.6)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = i;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(theme.link)
                            .child(if on { "●" } else { "○" }),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(v.shape.is_err(), |d| d.text_color(theme.danger))
                            .child(v.label.clone()),
                    )
            }));
        let mut tables = div().flex().flex_col().gap_0p5();
        if let Some(v) = self.versions.get(self.selected) {
            let base = v
                .base
                .and_then(|b| self.versions.get(b))
                .and_then(|b| b.shape.as_ref().ok());
            match &v.shape {
                Err(e) => {
                    tables = tables.child(
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(theme.danger)
                            .child(e.clone()),
                    )
                }
                Ok(shape) => {
                    for t in shape {
                        let mark = Self::table_mark(t, base);
                        let open = self.open.contains(&t.name)
                            || mark != Mark::Same && !self.open.contains(&format!("-{}", t.name));
                        let name = t.name.clone();
                        let bt = base.and_then(|b| b.iter().find(|x| x.name == t.name));
                        tables = tables.child(
                            div()
                                .id(SharedString::from(format!("t-{}", t.name)))
                                .tooltip(crate::ui::tip(
                                    "Show or hide its columns, keys and indexes",
                                ))
                                .flex()
                                .gap_1()
                                .px_2()
                                .cursor_pointer()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(color(mark))
                                .hover(|s| s.bg(theme.secondary.opacity(0.6)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    // Tables with changes start open: remember a close as "-name".
                                    let shut = format!("-{name}");
                                    if this.open.remove(&name) {
                                    } else if this.open.remove(&shut) {
                                        this.open.insert(name.clone());
                                    } else if open {
                                        this.open.insert(shut);
                                    } else {
                                        this.open.insert(name.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(if open { "▾" } else { "▸" })
                                .child(t.name.clone()),
                        );
                        if !open {
                            continue;
                        }
                        let col_mark = |c: &db::Column| match bt
                            .map(|b| b.columns.iter().find(|x| x.name == c.name))
                        {
                            None => Mark::Same,
                            Some(None) => Mark::Added,
                            Some(Some(x)) if x == c => Mark::Same,
                            Some(Some(_)) => Mark::Changed,
                        };
                        let row = |text: String, m: Mark| {
                            div()
                                .pl_6()
                                .pr_2()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(color(m))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(text)
                        };
                        for c in &t.columns {
                            let mut text = format!(
                                "{} {}{}",
                                c.name,
                                c.ty,
                                if c.nullable { " null" } else { "" }
                            );
                            if let Some(d) = &c.default {
                                text.push_str(&format!(" = {d}"));
                            }
                            tables = tables.child(row(text, col_mark(c)));
                        }
                        for c in bt
                            .into_iter()
                            .flat_map(|b| &b.columns)
                            .filter(|c| !t.columns.iter().any(|x| x.name == c.name))
                        {
                            tables = tables.child(row(format!("− {}", c.name), Mark::Removed));
                        }
                        let listed =
                            |items: &Vec<String>, old: Option<&Vec<String>>, prefix: &str| {
                                items
                                    .iter()
                                    .map(|k| {
                                        let m = if old.is_some_and(|o| !o.contains(k)) {
                                            Mark::Added
                                        } else {
                                            Mark::Same
                                        };
                                        (format!("{prefix}{k}"), m)
                                    })
                                    .collect::<Vec<_>>()
                            };
                        for (text, m) in listed(&t.keys, bt.map(|b| &b.keys), "key ")
                            .into_iter()
                            .chain(listed(&t.indexes, bt.map(|b| &b.indexes), "index "))
                        {
                            tables = tables.child(row(text, m));
                        }
                    }
                    for t in base
                        .into_iter()
                        .flatten()
                        .filter(|b| !shape.iter().any(|t| t.name == b.name))
                    {
                        tables = tables.child(
                            div()
                                .px_2()
                                .text_sm()
                                .text_color(theme.danger)
                                .child(format!("− {}", t.name)),
                        );
                    }
                }
            }
        }
        div()
            .id("schema")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(div().flex().items_baseline().gap_2().child(div().font_weight(FontWeight::BOLD).child("Schema")).when(self.loading, |d| {
                d.child(div().text_sm().text_color(theme.muted_foreground).child("rebuilding…"))
            }))
            .child(versions)
            .child(div().text_sm().text_color(theme.muted_foreground).child(
                "Green: new against the step before (Cedar and the database are compared with the last migration); amber: changed; red: gone.",
            ))
            .child(tables)
    }
}

#[cfg(test)]
mod tests {
    use super::replay;
    use proton_core::sql::{self, Dialect};

    fn check(d: Dialect) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let ddl = sql::ddl(&schema, d);
        let files = vec![
            ("0001_init.sql".to_string(), ddl.clone()),
            (
                "0002_notes.sql".to_string(),
                "ALTER TABLE task ADD COLUMN notes TEXT;".to_string(),
            ),
            (
                "0003_bad.sql".to_string(),
                "ALTER TABLE nowhere ADD COLUMN x TEXT;".to_string(),
            ),
        ];
        let (cedar, steps) = replay(d, &ddl, &files);
        let cedar = cedar.unwrap();
        assert!(cedar.iter().any(|t| t.name == "project_member"));
        assert_eq!(steps.len(), 3);
        let task = |i: usize| {
            steps[i]
                .1
                .as_ref()
                .unwrap()
                .iter()
                .find(|t| t.name == "task")
                .unwrap()
                .clone()
        };
        assert!(!task(0).columns.iter().any(|c| c.name == "notes"));
        assert!(task(1)
            .columns
            .iter()
            .any(|c| c.name == "notes" && c.nullable));
        assert_eq!(
            cedar.iter().find(|t| t.name == "task"),
            Some(&task(0)),
            "init is the generated tables"
        );
        assert!(
            steps[2].1.is_err(),
            "a failing migration stops the replay with its error"
        );
    }

    #[test]
    fn replays_sqlite_migrations_in_order() {
        check(Dialect::Sqlite);
    }

    /// Needs Docker: `cargo test -p proton-gpui -- --ignored`.
    #[test]
    #[ignore]
    fn replays_postgres_migrations_in_order() {
        check(Dialect::Postgres);
    }
}

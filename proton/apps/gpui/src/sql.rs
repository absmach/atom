//! The pages of the Data tab beside its tables: migrations, seeds, the
//! indexes of a table or of all, and the filters the policies become.

use crate::database::DatabaseView;
use crate::drift::DriftView;
use crate::samples;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::draft;
use proton_cli::indexes;
use proton_cli::migrations::{self, tables_in};
use proton_cli::seeds::Seed;
use proton_core::migrate::Change;
use proton_core::schema::Schema;
use proton_core::sql::{Dialect, Origin};
use proton_studio::data::{self, Data, Filter};
use proton_studio::{asks, model};
use std::path::{Path, PathBuf};

pub enum SqlEvent {
    /// Hand the agent this task.
    Ask(String),
    /// Run this query with a table in view.
    Query(String, String),
    /// Show the rows of a table.
    Explore(String),
    /// Show the migrations, with one picked.
    Migrations,
}

impl EventEmitter<SqlEvent> for SqlView {}

/// What the Migrations page has under its list.
#[derive(Clone, PartialEq)]
pub enum Pick {
    /// The changes of the model that no migration has.
    Model,
    File(String),
}

pub struct SqlView {
    workspace: Entity<Workspace>,
    dialect: Dialect,
    role: Option<String>,
    data: Result<Data, String>,
    /// An index to add to the table in view.
    index: Entity<InputState>,
    note: SharedString,
    drift: Entity<DriftView>,
    pub database: Entity<DatabaseView>,
    pick: Option<Pick>,
    seed: Option<String>,
    /// The table and target the filters dialog is on.
    filter: (String, String),
    /// Squash was clicked once: the next click squashes.
    squash_asked: bool,
    /// So was Discard, of the draft.
    discard_asked: bool,
    _subs: Vec<Subscription>,
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl SqlView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let index = cx.new(|cx| InputState::new(window, cx).placeholder("field, field"));
        let database = cx.new(|cx| DatabaseView::new(workspace.clone(), window, cx));
        let drift = cx.new(|cx| DriftView::new(workspace.clone(), cx));
        let subs = vec![
            cx.observe(&workspace, |this, _, cx| this.refresh(cx)),
            cx.observe(&database, |_, _, cx| cx.notify()),
            cx.observe(&drift, |_, _, cx| cx.notify()),
            cx.subscribe(&index, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let mut v = Self {
            dialect: workspace.read(cx).database(),
            workspace,
            role: None,
            data: Err(String::new()),
            index,
            note: "".into(),
            drift,
            database,
            pick: None,
            seed: None,
            filter: Default::default(),
            squash_asked: false,
            discard_asked: false,
            _subs: subs,
        };
        v.refresh(cx);
        v
    }

    /// Whether there are migrations, and whether the model is ahead of them.
    pub fn migrated(&self) -> (bool, bool) {
        self.data.as_ref().map_or((true, false), |d| {
            (!d.migrations.files.is_empty(), !d.migrations.up_to_date())
        })
    }

    /// What waits for a person about the migrations, in a few words.
    pub fn waits(&self, cx: &App) -> Option<String> {
        let db = self.database.read(cx);
        let changes = self.changes();
        match db.pending().map_or(0, <[_]>::len) {
            _ if db.stuck() => Some("needs a look".into()),
            n if n > 0 => Some(format!("{n} to apply")),
            _ if changes > 0 => Some(count(changes, "model change", "model changes")),
            _ => None,
        }
    }

    /// How many changes of the model no migration has.
    fn changes(&self) -> usize {
        self.data.as_ref().map_or(0, |d| {
            let m = &d.migrations;
            m.pending.len() + usize::from(m.view_change().is_some())
        })
    }

    /// Indexes that the rules would use and `table`, or any, does not have.
    pub fn tips(&self, table: Option<&str>) -> usize {
        self.data.as_ref().map_or(0, |d| {
            let on = |m: &String| table.is_none_or(|t| d.tables.get(m).is_some_and(|x| x == t));
            d.advice.iter().filter(|a| on(&a.model)).count()
        })
    }

    pub fn pick(&mut self, pick: Option<Pick>, cx: &mut Context<Self>) {
        self.pick = pick;
        self.squash_asked = false;
        self.discard_asked = false;
        self.note = "".into();
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        self.dialect = ws.database();
        self.data = data::load(ws, self.role.as_deref());
        cx.notify();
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

    /// Declare an index of a model in its source, or no longer.
    fn set_index(&mut self, model: &str, fields: &[String], on: bool, cx: &mut Context<Self>) {
        let done = if on { "added" } else { "removed" };
        self.note = match model::set_index(self.workspace.read(cx), model, fields, on) {
            Ok(()) => format!(
                "{done} the index on {model} ({}); generate a migration for it",
                fields.join(", ")
            )
            .into(),
            Err(e) => e.into(),
        };
        cx.notify();
    }

    /// Declare the index in the box, written as the list shows one.
    fn add_typed_index(&mut self, model: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = format!("{model} ({})", self.index.read(cx).value());
        let p = self.workspace.read(cx).project.as_ref();
        let wanted = match p.and_then(|p| p.schema.as_ref()) {
            Some(s) => model::typed_index(&text, s),
            None => Err("the sources do not compile; see Design".into()),
        };
        match wanted {
            Ok((model, fields)) => {
                self.set_index(&model, &fields, true, cx);
                self.index.update(cx, |n, cx| n.set_value("", window, cx));
            }
            Err(e) => self.note = e.into(),
        }
        cx.notify();
    }

    /// Do `what` to the migrations, and say what came of it.
    fn change_migrations(
        &mut self,
        what: impl FnOnce(&Path, &Schema, Dialect) -> anyhow::Result<String>,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace.read(cx);
        let schema = ws.project.as_ref().and_then(|p| p.schema.as_ref());
        self.note = match schema.map(|s| what(&ws.dir, s, self.dialect)) {
            Some(Ok(done)) => done.into(),
            Some(Err(e)) => format!("{e:#}").into(),
            None => "the sources do not compile; see Design".into(),
        };
        self.discard_asked = false;
        self.refresh(cx);
    }

    /// Write the pending changes, as a draft that follows the model.
    fn generate(&mut self, cx: &mut Context<Self>) {
        let write = |dir: &Path, s: &Schema, d| {
            let written = data::generate(dir, s, d)?;
            Ok(written.map_or("up to date".into(), |f| format!("wrote {f}")))
        };
        self.change_migrations(write, cx);
        // The file it became is the one to look at.
        self.pick = None;
    }

    /// Replace the dialect's migration files with one, from the model.
    fn squash(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(schema) = ws.project.as_ref().and_then(|p| p.schema.clone()) else {
            return;
        };
        self.squash_asked = false;
        self.note = match migrations::squash(&ws.dir, &schema, self.dialect, false) {
            Ok(Some(file)) => format!("squashed into {file}: a database that applied the old files needs to start fresh (Reset and reseed, under Seeds)").into(),
            Ok(None) => "nothing to squash".into(),
            Err(e) => format!("{e:#}").into(),
        };
        cx.notify();
    }

    /// What came of the last thing done here.
    fn noted(&self, cx: &App) -> Option<Div> {
        let muted = cx.theme().muted_foreground;
        let note = self.note.clone();
        (!note.is_empty()).then(|| div().text_sm().text_color(muted).child(note))
    }

    fn broken(&self, cx: &App) -> AnyElement {
        let e = self.data.as_ref().err().cloned().unwrap_or_default();
        let theme = cx.theme();
        div().text_color(theme.danger).child(e).into_any_element()
    }

    /// The changes to the tables, or to one, the newest first.
    pub fn timeline(&self, table: Option<&str>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Ok(d) = &self.data else {
            return vec![self.broken(cx)];
        };
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let pending: Option<Vec<String>> = (db.dialect() == Some(self.dialect))
            .then(|| db.pending().map(|p| p.to_vec()))
            .flatten();
        let stuck = db.stuck();
        let draft = d.migrations.draft.as_ref().map(|f| f.file.as_str());
        let on = self.picked(d);
        let mut out = Vec::new();
        let mut entry = |pick: Pick, title: String, tables: Vec<String>, says: (String, Hsla)| {
            if table.is_some_and(|t| !tables.iter().any(|x| x == t)) {
                return;
            }
            let on = table.is_none() && on.as_ref() == Some(&pick);
            let mut names = tables
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ");
            if tables.len() > 6 {
                names.push_str(&format!(" · {} more", tables.len() - 6));
            }
            out.push(
                div()
                    .id(("change", out.len()))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .map(|d| match on {
                        true => d.bg(theme.accent),
                        false => d.hover(|s| s.bg(theme.muted)),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(on, |d| d.text_color(theme.link))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(names),
                            ),
                    )
                    .child(div().text_sm().text_color(says.1).child(says.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick(Some(pick.clone()), cx);
                        cx.emit(SqlEvent::Migrations);
                    }))
                    .into_any_element(),
            );
        };
        if self.changes() > 0 {
            let sql: Vec<&str> = d
                .migrations
                .pending
                .iter()
                .map(|c| c.sql.as_str())
                .collect();
            let title = match sql.is_empty() {
                true => "Atom's view of callers".into(),
                false => data::sentence(&data::describe(&d.migrations.pending[0])),
            };
            let title = match sql.len() {
                0 | 1 => title,
                n => format!("{title}, and {} more", n - 1),
            };
            let says = ("Model change".into(), theme.warning);
            entry(Pick::Model, title, tables_in(&sql.join("\n")), says);
        }
        for f in d.migrations.files.iter().rev() {
            let is_draft = draft == Some(f.name.as_str());
            let says = match &pending {
                None => (String::new(), theme.muted_foreground),
                Some(_) if is_draft && stuck => ("Older version applied".into(), theme.warning),
                Some(p) if p.contains(&f.name) => ("Pending".into(), theme.warning),
                Some(_) if is_draft => ("✓ Applied · draft".into(), theme.success),
                Some(_) => ("✓ Applied".into(), theme.success),
            };
            entry(
                Pick::File(f.name.clone()),
                f.name.clone(),
                tables_in(&f.text),
                says,
            );
        }
        if out.is_empty() {
            let text = match table {
                Some(t) => format!("No migration names {t}."),
                None => "No migrations yet.".into(),
            };
            let muted = theme.muted_foreground;
            out.push(div().text_color(muted).child(text).into_any_element());
        }
        out
    }

    /// What is under the list: what was picked, or what is newest.
    fn picked(&self, d: &Data) -> Option<Pick> {
        let there = |p: &Pick| match p {
            Pick::Model => self.changes() > 0,
            Pick::File(f) => d.migrations.files.iter().any(|x| x.name == *f),
        };
        self.pick.clone().filter(there).or_else(|| {
            let last = d.migrations.files.last();
            match self.changes() {
                0 => last.map(|f| Pick::File(f.name.clone())),
                _ => Some(Pick::Model),
            }
        })
    }

    pub fn migrations(&self, cx: &mut Context<Self>) -> AnyElement {
        let Ok(d) = &self.data else {
            return self.broken(cx);
        };
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let files = d.migrations.files.len();
        let pending = db.pending().map(<[_]>::len);
        let drift = self.drift.read(cx).found().map(<[_]>::len);
        let facts = [
            pending.map(|p| format!("{} applied", files.saturating_sub(p))),
            Some(self.waits(cx).unwrap_or("✓ Schema matches".into())),
            drift.map(|n| match n {
                0 => "No drift".to_string(),
                n => count(n, "difference", "differences"),
            }),
        ];
        let stuck = db.why_stuck();
        let asked = self.squash_asked;
        let edited = d.migrations.files.iter().any(|f| f.edited);
        let entries = self.timeline(None, cx);
        let card = self.picked(d).map(|p| self.change(d, &p, cx));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .children(facts.into_iter().flatten().map(ui::badge))
                    .child(div().flex_1())
                    .when(files > 1, |el| {
                        el.child(
                            Button::new("squash")
                                .small()
                                .map(|b| if asked { b.danger() } else { b.outline() })
                                .label(match asked {
                                    true => format!("Replace {files} files with one? Click again"),
                                    false => "Squash…".into(),
                                })
                                .tooltip("Once the model has settled: one migration that creates the tables as they stand. A database that applied the old files needs to start fresh")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if edited {
                                        // Hand edits are not Proton's to drop.
                                        cx.emit(SqlEvent::Ask(this.squash_task()));
                                    } else if this.squash_asked {
                                        this.squash(cx);
                                    } else {
                                        this.squash_asked = true;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(stuck.map(|why| div().text_sm().text_color(theme.warning).child(why)))
            .children(self.noted(cx))
            .child(div().flex().flex_col().children(entries))
            .children(card)
            .children(self.differences(cx))
            .into_any_element()
    }

    /// One change: what it does, its SQL, and what to do about it.
    fn change(&self, d: &Data, pick: &Pick, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let m = &d.migrations;
        let db = self.database.read(cx);
        let dialect = match self.dialect {
            Dialect::Postgres => "Postgres",
            Dialect::Sqlite => "SQLite",
        };
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let file = match pick {
            Pick::Model => None,
            Pick::File(name) => m.files.iter().find(|f| f.name == *name),
        };
        let draft = (m.draft.as_ref()).filter(|x| file.is_some_and(|f| f.name == x.file));
        let changes: Vec<Change> = match (file, draft) {
            (None, _) => m.pending.clone(),
            (_, Some(x)) if !x.by_hand => x.changes.clone(),
            (Some(f), _) => data::statements(&f.text),
        };
        let view = m.view_change().filter(|_| file.is_none());
        let mut text = match file {
            Some(f) => f.text.clone(),
            None => changes
                .iter()
                .map(data::change_text)
                .collect::<Vec<_>>()
                .join("\n"),
        };
        if let Some(Some(v)) = view {
            text.push_str(&format!("\n-- Atom's view of every caller\n{v}"));
        }
        let waits = file.is_some_and(|f| db.pending().is_some_and(|p| p.contains(&f.name)));
        let first = file.and_then(|f| tables_in(&f.text).into_iter().next());
        let (title, about) = match (file, draft) {
            (None, _) => ("Not in a migration yet".to_string(), "Proposed from the model".to_string()),
            (Some(f), Some(x)) if x.by_hand => (f.name.clone(), "Draft, changed by hand: it no longer follows the model. Finish it, and later changes go in the next one".into()),
            (Some(f), Some(_)) => (f.name.clone(), "Draft: it follows the model as you change it. Finish it before you deploy".into()),
            (Some(f), None) if f.edited => (f.name.clone(), "Changed by hand".into()),
            (Some(f), None) => (f.name.clone(), "Written by Proton".into()),
        };
        let asked = self.discard_asked;
        let head = row()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(file.is_none(), |el| {
                el.child(
                    Button::new("generate")
                        .primary()
                        .small()
                        // Changed by hand, the draft is to be finished first.
                        .disabled(m.draft.is_some())
                        .label("Generate migration")
                        .tooltip("Write these changes as a draft that follows the model until you finish it")
                        .on_click(cx.listener(|this, _, _, cx| this.generate(cx))),
                )
            })
            .when(draft.is_some(), |el| {
                el.child(
                    Button::new("draft-discard")
                        .small()
                        .map(|b| if asked { b.danger() } else { b.ghost() })
                        .label(if asked { "Delete the file? Click again" } else { "Discard" })
                        .tooltip("Delete this file, with any SQL you added to it. The model keeps its changes, which wait for a migration again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.discard_asked {
                                this.discard_asked = true;
                                return cx.notify();
                            }
                            let discard = |dir: &Path, s: &Schema, d| {
                                Ok(format!("discarded {}", draft::discard(dir, s, d, true)?))
                            };
                            this.change_migrations(discard, cx)
                        })),
                )
                .child(
                    Button::new("draft-finish")
                        .small()
                        .outline()
                        .label("Finish")
                        .tooltip("Keep it as it is: later changes go in the next migration")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let finish = |dir: &Path, s: &Schema, d| {
                                Ok(format!("finished {}", draft::finish(dir, s, d)?))
                            };
                            this.change_migrations(finish, cx)
                        })),
                )
            })
            .when(waits, |el| {
                el.child(
                    Button::new("apply")
                        .small()
                        .primary()
                        .label("Apply")
                        .disabled(db.busy() || db.running() || db.stuck())
                        .tooltip(match db.running() {
                            true => "The running app applies it itself",
                            false => "Run the migrations this database does not have, each in a transaction",
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.database.update(cx, |d, cx| d.apply(cx))
                        })),
                )
            })
            .when_some(first.filter(|_| !waits), |el, table| {
                el.child(
                    Button::new("explore")
                        .small()
                        .outline()
                        .label(format!("Explore {table} →"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SqlEvent::Explore(table.clone()))
                        })),
                )
            });
        let mut lines: Vec<(String, Hsla)> = changes
            .iter()
            .map(|c| {
                let (verb, on) = data::describe(c);
                let (sign, color) = match verb.split(' ').next() {
                    _ if c.note.is_some() => ("!", theme.warning),
                    Some("new") => ("+", theme.success),
                    Some("drop") => ("−", theme.danger),
                    _ => ("~", theme.warning),
                };
                let note = c.note.as_ref().map(|n| format!(" · {n}"));
                (
                    format!("{sign}  {verb}  {on}{}", note.unwrap_or_default()),
                    color,
                )
            })
            .collect();
        // A first migration makes everything: its tables say enough.
        if lines.len() > 12 {
            let all = lines.len();
            lines.retain(|l| l.0.contains("  new table  "));
            let rest = all - lines.len();
            lines.push((
                format!("+  {rest} indexes and other changes"),
                theme.muted_foreground,
            ));
        }
        let path = file.map(|f| self.workspace.read(cx).dir.join(&m.dir).join(&f.name));
        let what = match file {
            Some(f) => format!("the migration {}/{}", m.dir, f.name),
            None => format!("the changes of the model that no {dialect} migration has yet (see the migrate tool, without writing)"),
        };
        let task = asks::review(&what);
        ui::card(cx)
            .child(head)
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{about} · {dialect}")),
            )
            .child(ui::label("Schema diff", cx).mt_2())
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.success.opacity(0.08))
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .line_height(px(22.))
                    .children(
                        lines
                            .into_iter()
                            .map(|(l, color)| div().text_color(color).child(l)),
                    ),
            )
            .child(
                row()
                    .mt_2()
                    .child(ui::label("SQL", cx).flex_1())
                    .children(path.map(|path| {
                        ui::link("open-file", "Open file ↗", cx).text_sm().on_click(
                            cx.listener(move |this, _, _, cx| this.open_path(path.clone(), cx)),
                        )
                    })),
            )
            .child(
                div()
                    .id("change-sql")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .rounded_md()
                    .child(ui::sql(&text, false, cx).bg(theme.background).p_3()),
            )
            .child(
                div().flex().child(
                    Button::new("review")
                        .small()
                        .outline()
                        .label("Ask agent to review")
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(SqlEvent::Ask(task.clone()))),
                        ),
                ),
            )
            .into_any_element()
    }

    /// Have the agent squash, as files were changed by hand.
    fn squash_task(&self) -> String {
        let files = (self.data.iter()).flat_map(|d| &d.migrations.files);
        let edited: Vec<&str> = (files.filter(|f| f.edited))
            .map(|f| f.name.as_str())
            .collect();
        asks::squash(self.dialect, &edited)
    }

    /// Where the migrations no longer give the tables Cedar describes.
    fn differences(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let found = (self.drift.read(cx).found())?;
        if found.is_empty() {
            return None;
        }
        let task = asks::drift(self.dialect, found);
        let lines = found.iter().map(|f| {
            let color = match f.error {
                true => theme.danger,
                false => theme.warning,
            };
            let file = f.file.clone().unwrap_or("not in a migration yet".into());
            div()
                .text_sm()
                .child(div().text_color(color).child(f.message.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} · {file}", f.code)),
                )
        });
        let lines: Vec<Div> = lines.collect();
        Some(
            ui::card(cx)
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("The migrations differ from the model"),
                )
                .children(lines)
                .child(
                    div().flex().child(
                        Button::new("ask-drift")
                            .small()
                            .outline()
                            .label("Ask agent to fix")
                            .on_click(
                                cx.listener(move |_, _, _, cx| {
                                    cx.emit(SqlEvent::Ask(task.clone()))
                                }),
                            ),
                    ),
                )
                .into_any_element(),
        )
    }

    pub fn seeds(&self, cx: &mut Context<Self>) -> AnyElement {
        let Ok(d) = &self.data else {
            return self.broken(cx);
        };
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let (open, busy) = (db.conn().is_some(), db.busy());
        let new = db.unseeded().to_vec();
        let old = db.old_seeds();
        let picked = (self.seed.as_ref())
            .and_then(|s| d.seeds.iter().find(|x| x.0.file == *s))
            .or(d.seeds.last());
        let name = |s: &Seed| s.file.trim_start_matches("seeds/").to_string();
        let entries: Vec<_> = (d.seeds.iter().enumerate())
            .map(|(i, (s, _))| {
                let on = picked.is_some_and(|p| p.0.file == s.file);
                let says = match (open, new.contains(&name(s)), s.only) {
                    (_, _, Some(of)) if of != self.dialect => {
                        ("For another database", theme.muted_foreground)
                    }
                    (false, ..) => ("", theme.muted_foreground),
                    (_, true, _) => ("Not loaded", theme.warning),
                    _ => ("✓ Loaded", theme.success),
                };
                let file = s.file.clone();
                div()
                    .id(("seed", i))
                    .flex()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .map(|d| match on {
                        true => d.bg(theme.accent).text_color(theme.link),
                        false => d.hover(|s| s.bg(theme.muted)),
                    })
                    .child(div().flex_1().min_w_0().truncate().child(name(s)))
                    .child(div().text_sm().text_color(says.1).child(says.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.seed = Some(file.clone());
                        cx.notify();
                    }))
            })
            .collect();
        let card = picked.map(|(s, text)| {
            let path = self.workspace.read(cx).dir.join(&s.file);
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(ui::label(name(s), cx).flex_1())
                        .child(ui::link("open-seed", "Open file ↗", cx).text_sm().on_click(
                            cx.listener(move |this, _, _, cx| this.open_path(path.clone(), cx)),
                        )),
                )
                .child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(text.clone()),
                )
        });
        let reset = db
            .own()
            .then(|| self.database.update(cx, |d, cx| d.reset_button(cx)));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Sample records for a new database. Add rows on a table writes one too."),
                    )
                    .child(
                        Button::new("ask-seed")
                            .small()
                            .ghost()
                            .label("Ask agent for more")
                            .tooltip("Have the agent write seed data that exercises the access rules")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.database.update(cx, |d, cx| d.ask_seed(cx))
                            })),
                    )
                    .children(reset)
                    .when(!new.is_empty(), |el| {
                        el.child(
                            Button::new("load-seeds")
                                .small()
                                .primary()
                                .label(format!("Load {}", count(new.len(), "file", "files")))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.database.update(cx, |d, cx| d.seed(cx))
                                })),
                        )
                    }),
            )
            .when(old, |el| {
                el.child(div().text_sm().text_color(theme.warning).child(
                    "Files changed since they were loaded: Reset and reseed loads them as they are now.",
                ))
            })
            .children(d.seed_errors.iter().map(|e| {
                div().text_sm().text_color(theme.danger).child(e.clone())
            }))
            .children(self.noted(cx))
            .child(match entries.is_empty() {
                true => div().text_color(theme.muted_foreground).child("No seeds yet."),
                false => div().flex().flex_col().children(entries),
            })
            .children(card)
            .into_any_element()
    }

    /// The indexes of `table`: those there are, and those the rules lack.
    pub fn indexes(&self, table: &str, cx: &mut Context<Self>) -> AnyElement {
        let Ok(d) = &self.data else {
            return self.broken(cx);
        };
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mut rows = d.indexes.clone();
        if let Some(found) = self.database.read(cx).indexes() {
            indexes::compare(&mut rows, found);
        }
        rows.retain(|r| r.table == table);
        let model = d.tables.iter().find(|t| t.1 == table).map(|t| t.0.clone());
        let title = |text: String| {
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let cards: Vec<Div> = (rows.iter().enumerate())
            .map(|(i, r)| {
                let why = match &r.origin {
                    Some(Origin::Declared(_)) if r.used.is_empty() => {
                        "Declared; the access rules do without it".to_string()
                    }
                    Some(Origin::Declared(_)) => r.used.join("; "),
                    Some(Origin::Unique(f)) => format!("No two share {}", f.join(", ")),
                    Some(Origin::Search(f)) => format!("Searches {f}"),
                    Some(Origin::Automatic(what)) => what.to_string(),
                    None if r.leaves => "Removed: the next migration drops it".into(),
                    None => "Added by hand, not from the model".into(),
                };
                // Only what is out of the ordinary.
                let odd = match (&r.file, r.found) {
                    (None, _) if r.origin.is_some() => Some("in the next migration"),
                    (_, Some(false)) => Some("not in the database"),
                    _ => None,
                };
                let declared = match (&r.origin, &r.model) {
                    (Some(Origin::Declared(f)), Some(m)) => Some((m.clone(), f.clone())),
                    _ => None,
                };
                let on = match r.unique {
                    true => format!("unique {}", r.on),
                    false => r.on.clone(),
                };
                ui::card(cx)
                    .py_3()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_sm()
                                    .text_color(theme.link)
                                    .child(on),
                            )
                            .children(odd.map(|o| div().text_sm().text_color(theme.warning).child(o)))
                            .children(declared.map(|(model, fields)| {
                                Button::new(("index-remove", i))
                                    .small()
                                    .ghost()
                                    .label("Remove")
                                    .tooltip("Take it out of the model's @indexes; the next migration drops it")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_index(&model, &fields, false, cx)
                                    }))
                            })),
                    )
                    .child(div().text_sm().text_color(muted).child(data::plain(&why)))
            })
            .collect();
        let tips = self.suggested(d, Some(table), cx);
        let own = model.filter(|m| self.workspace.read(cx).declaring(m).is_some());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(self.noted(cx))
            .when(!tips.is_empty(), |el| {
                el.child(title(format!("Suggested · {}", tips.len())).text_color(theme.warning))
                    .children(tips)
            })
            .child(title(format!("Installed · {}", rows.len())))
            .children(cards)
            .when_some(own, |el, model| {
                let model = model.clone();
                el.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().w(px(240.)).child(Input::new(&self.index).small()))
                        .child(
                            Button::new("index-new")
                                .small()
                                .outline()
                                .label("Add index")
                                .tooltip("Its fields, in the order to search by. This edits @indexes in the schema")
                                .disabled(self.index.read(cx).value().trim().is_empty())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_typed_index(&model, window, cx)
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    /// The indexes the rules would use and the model lacks.
    fn suggested(&self, d: &Data, table: Option<&str>, cx: &mut Context<Self>) -> Vec<Div> {
        let muted = cx.theme().muted_foreground;
        let on = |m: &String| table.is_none_or(|t| d.tables.get(m).is_some_and(|x| x == t));
        let advice = d.advice.iter().filter(|a| on(&a.model)).enumerate();
        advice
            .map(|(i, a)| {
                let (model, fields) = (a.model.clone(), a.fields.clone());
                let mono = cx.theme().mono_font_family.clone();
                let of = match table {
                    Some(_) => format!("({})", a.fields.join(", ")),
                    None => format!("{} ({})", a.model, a.fields.join(", ")),
                };
                ui::card(cx)
                    .py_3()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono)
                                    .text_sm()
                                    .child(of),
                            )
                            .map(|el| match a.declarable {
                                true => el.child(
                                    Button::new(("index", i))
                                        .small()
                                        .outline()
                                        .label("Add to model")
                                        .tooltip("Add it to the model's @indexes in the schema")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_index(&model, &fields, true, cx)
                                        })),
                                ),
                                false => el.child(
                                    div()
                                        .text_sm()
                                        .text_color(muted)
                                        .child("declare it with @through"),
                                ),
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(data::plain(&a.reason)),
                    )
            })
            .collect()
    }

    /// Every suggested index, and how the database runs the list queries.
    pub fn advice(&self, cx: &mut Context<Self>) -> AnyElement {
        let Ok(d) = &self.data else {
            return self.broken(cx);
        };
        let muted = cx.theme().muted_foreground;
        let tips = self.suggested(d, None, cx);
        let plans = self.database.update(cx, |d, cx| d.plans(cx));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_color(muted).child(match tips.is_empty() {
                true => "The access rules have every index they would use.",
                false => "Indexes the access rules would use. Each one takes space and slows writes a little, so small tables do without.",
            }))
            .children(self.noted(cx))
            .children(tips)
            .children(plans)
            .into_any_element()
    }

    /// Show the filters of a table's rules in a dialog.
    pub fn open_filters(this: Entity<Self>, table: String, window: &mut Window, cx: &mut App) {
        this.update(cx, |v, _| {
            let target = std::mem::take(&mut v.filter).1;
            let target = Some(target).filter(|t| !t.is_empty());
            v.filter = (table, target.unwrap_or("list".into()));
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Row filters and list queries")
                .w(px(660.))
                .child(this.clone())
        });
    }
}

/// The filters of a table's rules, as its dialog shows them.
impl Render for SqlView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Ok(d) = &self.data else {
            return self.broken(cx);
        };
        let (table, target) = self.filter.clone();
        let filters: Vec<&Filter> = (d.filters.iter())
            .filter(|f| d.tables.get(&f.model) == Some(&table))
            .collect();
        let Some(f) = (filters.iter().find(|f| f.target == target)).or(filters.last()) else {
            let text = format!("No rules let anyone read or change {table} through the API.");
            return div()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element();
        };
        let roles = self.workspace.read(cx).project.as_ref();
        let roles = roles
            .and_then(|p| p.schema.as_ref())
            .map(|s| s.roles.clone());
        let row = |label: &'static str| {
            div().flex().flex_wrap().items_center().gap_1().child(
                div()
                    .w(px(60.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
        };
        let pick = |id: String, label: String, on: bool| {
            Button::new(SharedString::from(id))
                .small()
                .label(label)
                .map(|b| {
                    if on {
                        ui::chosen(b, true, cx)
                    } else {
                        b.ghost()
                    }
                })
        };
        let role = std::iter::once(None).chain(roles.into_iter().flatten().map(Some));
        let roles: Vec<Button> = role
            .map(|r| {
                let label = r.clone().unwrap_or("None".into());
                pick(format!("role-{label}"), label, self.role == r).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.role = r.clone();
                        this.refresh(cx);
                    },
                ))
            })
            .collect();
        let actions: Vec<Button> = (filters.iter())
            .map(|x| {
                let t = x.target.clone();
                pick(format!("action-{t}"), t.clone(), x.target == f.target).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.filter.1 = t.clone();
                        cx.notify();
                    },
                ))
            })
            .collect();
        let sample =
            samples::sample_without_roles(&f.model, &f.target, &f.sql, d.runtime, self.dialect);
        let shown = ui::sql(&f.sql, true, cx).p_3();
        let script = |id: &'static str, text: &'static str, tip: &'static str| {
            Button::new(id).small().outline().label(text).tooltip(tip)
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("What the policies let a caller reach in {table}.")),
            )
            .child(row("Role").children(roles))
            .child(row("Action").children(actions))
            .child(div().id("filter-sql").max_h(px(320.)).overflow_y_scroll().child(shown))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("load-filter")
                            .primary()
                            .label("Load SQL into editor")
                            .tooltip("With sample values for person #10 of tenant #1, to edit and run")
                            .on_click(cx.listener(move |_, _, window, cx| {
                                window.close_dialog(cx);
                                cx.emit(SqlEvent::Query(table.clone(), sample.clone()));
                            })),
                    )
                    .child(div().flex_1())
                    .when(d.materialize, |el| {
                        el.child(
                            script("build-access", "Build access tables", "Create the access tables of the @materialize models, with their triggers")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.database.update(cx, |d, cx| d.build_access(cx))
                                })),
                        )
                    })
                    .when(d.rls, |el| {
                        el.child(
                            script("apply-rls", "Apply row-level security", "Install the same rules in Postgres, which then enforces them on every query")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.database.update(cx, |d, cx| d.apply_rls(cx))
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}

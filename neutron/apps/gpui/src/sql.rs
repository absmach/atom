//! SQL: the migrations, which are yours to edit, and the row filters, which
//! stay generated from the policies as proved.

use crate::database::DatabaseView;
use crate::sandbox::{self, SandboxView};
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, Input, InputEvent, InputState},
    select::{Select, SelectEvent, SelectState},
    theme::ActiveTheme as _,
    Disableable as _, IndexPath, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_cli::migrations::{self, Migrations};
use neutron_core::migrate::Change;
use neutron_core::policy::{Action, Target};
use neutron_core::sql::{self, Dialect};

const NO_ROLE: &str = "(parameters)";

struct Filter {
    model: String,
    target: String,
    sql: String,
}

struct Data {
    ddl: String,
    /// Postgres row-level security, for the Postgres dialect.
    rls: Option<String>,
    /// The access tables of the `@materialize` models, when there are any.
    materialize: Option<String>,
    advice: Vec<neutron_core::advise::Advice>,
    filters: Vec<Filter>,
    migrations: Migrations,
}

fn compute(ws: &Workspace, d: Dialect, role: Option<&str>) -> Result<Data, String> {
    let p = ws.project.as_ref().ok_or("the project could not be read")?;
    let s = p.schema.as_ref().ok_or("the sources do not compile; see Source & model")?;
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
                target: neutron_core::smt::target_label(&t),
                sql: sql::select(s, &m.name, &t, roles.as_ref(), d),
            });
        }
        // The list query: readable records, hidden fields NULL.
        let q = neutron_core::list::ListQuery { model: m.name.clone(), ..Default::default() };
        if let Ok(l) = neutron_core::list::list(s, &q, roles.as_ref(), d) {
            filters.push(Filter { model: m.name.clone(), target: "list".into(), sql: l.sql });
        }
    }
    let migrations = migrations::load(&ws.dir, s, d).map_err(|e| format!("{e:#}"))?;
    Ok(Data {
        rls: (d == Dialect::Postgres).then(|| neutron_core::rls::script(s)),
        materialize: Some(neutron_core::materialize::script(s, d)).filter(|m| !m.is_empty()),
        advice: neutron_core::advise::advise(s),
        ddl: sql::ddl(s, d),
        filters,
        migrations,
    })
}

/// A pending change as it would read in the migration file.
fn change_text(c: &Change) -> String {
    let body = if c.commented {
        c.sql
            .lines()
            .map(|l| if l.starts_with("--") { l.to_string() } else { format!("-- {l}") })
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

pub struct SqlView {
    workspace: Entity<Workspace>,
    dialect: Dialect,
    role: Option<String>,
    roles: Entity<SelectState<Vec<SharedString>>>,
    data: Result<Data, String>,
    /// The migration file being edited, and its text as on disk.
    open: Option<(String, String)>,
    dirty: bool,
    editor: Entity<EditorState>,
    name: Entity<InputState>,
    note: SharedString,
    sandbox: Entity<SandboxView>,
    pub database: Entity<DatabaseView>,
    /// The bottom panel shows the database rather than the sandbox.
    on_database: bool,
    _subs: Vec<Subscription>,
}

impl SqlView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let roles = cx.new(|cx| SelectState::new(vec![SharedString::from(NO_ROLE)], Some(IndexPath::new(0)), window, cx));
        let editor = cx.new(|cx| EditorState::new(window, cx).soft_wrap(false));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("what it does"));
        let sandbox = cx.new(|cx| SandboxView::new(workspace.clone(), window, cx));
        let database = cx.new(|cx| DatabaseView::new(workspace.clone(), window, cx));
        let subs = vec![
            cx.observe_in(&workspace, window, |this, _, window, cx| this.refresh(window, cx)),
            cx.subscribe_in(&roles, window, |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(v) = ev;
                this.role = v.as_ref().filter(|r| r.as_ref() != NO_ROLE).map(|r| r.to_string());
                this.refresh(window, cx);
            }),
            cx.subscribe_in(&editor, window, |this, editor, ev: &InputEvent, _, cx| {
                if let (InputEvent::Change, Some((_, saved))) = (ev, &this.open) {
                    this.dirty = editor.read(cx).value().as_ref() != saved;
                    cx.notify();
                }
            }),
        ];
        let mut v = Self {
            workspace,
            dialect: Dialect::Postgres,
            role: None,
            roles,
            data: Err(String::new()),
            open: None,
            dirty: false,
            editor,
            name,
            note: "".into(),
            sandbox,
            database,
            on_database: false,
            _subs: subs,
        };
        v.refresh(window, cx);
        v
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        self.data = compute(ws, self.dialect, self.role.as_deref());
        let roles: Vec<SharedString> = std::iter::once(NO_ROLE.to_string())
            .chain(ws.project.iter().flat_map(|p| p.schema.iter()).flat_map(|s| s.roles.clone()))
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
        // The open file follows the disk unless it has unsaved edits.
        if let (Some((name, saved)), Ok(d), false) = (&self.open, &self.data, self.dirty) {
            match d.migrations.files.iter().find(|f| &f.name == name) {
                Some(f) if &f.text != saved => {
                    let (name, text) = (name.clone(), f.text.clone());
                    self.editor.update(cx, |e, cx| e.set_value(text.clone(), window, cx));
                    self.open = Some((name, text));
                }
                Some(_) => {}
                None => self.open = None,
            }
        }
        cx.notify();
    }

    fn set_dialect(&mut self, d: Dialect, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty {
            self.note = "save the open file first".into();
        } else {
            self.dialect = d;
            self.open = None;
            self.refresh(window, cx);
        }
        cx.notify();
    }

    fn edit(&mut self, name: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty {
            self.note = "save the open file first".into();
        } else {
            self.editor.update(cx, |e, cx| e.set_value(text.clone(), window, cx));
            self.open = Some((name, text));
            self.note = "".into();
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some((name, _)), Ok(d)) = (&self.open, &self.data) else { return };
        let name = name.clone();
        let text = self.editor.read(cx).value().to_string();
        let path = format!("{}/{name}", d.migrations.dir);
        self.note = match self.workspace.read(cx).save(&path, &text) {
            Ok(()) => {
                self.open = Some((name.clone(), text));
                self.dirty = false;
                format!("saved {name}").into()
            }
            Err(e) => format!("cannot save {name}: {e}").into(),
        };
        cx.notify();
    }

    /// Declare an advised index in the schema, as `@indexes` on its model.
    fn add_index(&mut self, model: &str, fields: &[String], cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some((file, text)) = crate::model_edit::declaring(ws, model) else {
            self.note = format!("{model} is not declared in the sources").into();
            cx.notify();
            return;
        };
        self.note = match crate::schema_edit::add_index(&text, model, fields).and_then(|t| ws.save(&file, &t).map_err(|e| e.to_string())) {
            Ok(()) => format!("added @indexes(\"{}\") to {model}; generate a migration for it", fields.join(", ")).into(),
            Err(e) => e.into(),
        };
        cx.notify();
    }

    fn generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().to_string();
        let ws = self.workspace.read(cx);
        let written = (|| {
            let s = ws.project.as_ref().and_then(|p| p.schema.as_ref()).ok_or("no schema")?;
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

    fn migrations_panel(&self, d: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let m = &d.migrations;
        let open = self.open.as_ref().map(|(n, _)| n.clone());
        let pre = |s: String| {
            div()
                .p_2()
                .rounded_md()
                .bg(theme.secondary)
                .font_family(mono.clone())
                .text_xs()
                .child(s)
        };
        div()
            .id("migrations")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().font_weight(FontWeight::BOLD).child("Migrations"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} · yours to edit", m.dir)))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(self.note.clone())),
            )
            .child(div().flex().flex_wrap().gap_1().children(m.files.iter().map(|f| {
                let (name, text) = (f.name.clone(), f.text.clone());
                Button::new(SharedString::from(format!("file-{}", f.name)))
                    .small()
                    .outline()
                    .label(if f.edited { format!("{} ✎", f.name) } else { f.name.clone() })
                    .selected(open.as_deref() == Some(&f.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit(name.clone(), text.clone(), window, cx)
                    }))
            })))
            .when(open.is_some(), |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().font_family(mono.clone()).text_sm().child(open.clone().unwrap_or_default()))
                        .when(self.dirty, |d| d.child(div().text_xs().text_color(theme.warning).child("unsaved")))
                        .child(div().flex_1())
                        .child(Button::new("save-sql").primary().small().label("Save").disabled(!self.dirty).on_click(
                            cx.listener(|this, _, _, cx| this.save(cx)),
                        ))
                        .child(Button::new("close-sql").ghost().small().label("Close").disabled(self.dirty).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(div().h(px(320.)).child(Editor::new(&self.editor).h_full()))
            })
            .map(|el| {
                if m.pending.is_empty() {
                    return el.child(div().text_sm().text_color(theme.success).child("● the migrations match the schema"));
                }
                let first = m.files.is_empty();
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.warning)
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(format!(
                            "{} change(s) not in a migration yet",
                            m.pending.len()
                        )))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(px(120.)).child(Input::new(&self.name).small()))
                                .child(
                                    Button::new("generate")
                                        .primary()
                                        .small()
                                        .label(if first { "Create first migration" } else { "Generate migration" })
                                        .on_click(cx.listener(|this, _, window, cx| this.generate(window, cx))),
                                ),
                        )
                        .child(pre(m.pending.iter().map(change_text).collect::<Vec<_>>().join("\n\n"))),
                )
            })
            .when(!d.advice.is_empty(), |el| {
                el.child(div().mt_2().text_sm().font_weight(FontWeight::BOLD).child("Index advice"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        "Indexes the row filters and lists lean on that the schema does not declare yet.",
                    ))
                    .children(d.advice.iter().enumerate().map(|(i, a)| {
                        let (model, fields) = (a.model.clone(), a.fields.clone());
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().font_family(mono.clone()).child(format!("{} ({})", a.model, a.fields.join(", "))))
                            .child(div().flex_1().text_color(theme.muted_foreground).child(a.reason.clone()))
                            .map(|el| {
                                if a.declarable {
                                    el.child(Button::new(("index", i)).xsmall().label("Add to schema").on_click(cx.listener(
                                        move |this, _, _, cx| this.add_index(&model, &fields, cx),
                                    )))
                                } else {
                                    el.child(div().text_color(theme.muted_foreground).child("generated: declare it with @through"))
                                }
                            })
                    }))
            })
            .child(div().mt_2().text_sm().text_color(theme.muted_foreground).child("Tables as Neutron generates them now"))
            .child(pre(d.ddl.clone()))
    }

    fn filters_panel(&self, d: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let tryable = self.dialect == Dialect::Sqlite && self.role.is_some();
        // The connected database takes filters of its own dialect.
        let on_db = self.role.is_some() && self.database.read(cx).dialect() == Some(self.dialect);
        div()
            .id("filters")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().font_weight(FontWeight::BOLD).child("Row filters"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("generated from the policies, as proved; not editable")),
            )
            .when_some(d.materialize.clone(), |el, script| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child("Materialized access"))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(
                            "Who may read each record of the @materialize models, kept in access tables by triggers; \
                             their list queries look it up.",
                        ))
                        .child(div().id("materialize").max_h(px(240.)).overflow_y_scroll().font_family(mono.clone()).text_xs().child(script)),
                )
            })
            .when_some(d.rls.clone(), |el, rls| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child("Row-level security"))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(
                            "The same rules enforced by Postgres on every query: the application sets neutron.caller, \
                             neutron.caller_kind and neutron.tenant; membership and roles come from the membership table. \
                             Apply it as the tables' owner and connect the application as another role.",
                        ))
                        .child(div().id("rls").max_h(px(240.)).overflow_y_scroll().font_family(mono.clone()).text_xs().child(rls)),
                )
            })
            .when(!tryable, |el| {
                el.child(div().text_xs().text_color(theme.muted_foreground).child(
                    "Click a filter to put it in the query below; pick a role to try it as that role.",
                ))
            })
            .children(d.filters.iter().enumerate().map(|(i, f)| {
                let sample = sandbox::sample(&f.model, &f.target, &f.sql);
                let sample_db = sample.clone();
                let falsy = if self.dialect == Dialect::Sqlite { "0" } else { "FALSE" };
                let pick = sandbox::sample_without_roles(&f.model, &f.target, &f.sql, falsy);
                div()
                    .id(("filter", i))
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme.primary))
                    // A click puts the statement in the query editor below.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let q = pick.clone();
                        if this.on_database {
                            this.database.update(cx, |d, cx| d.set_query(q, window, cx));
                        } else {
                            this.sandbox.update(cx, |s, cx| s.set_query(q, window, cx));
                        }
                    }))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_sm()
                            .child(div().font_weight(FontWeight::BOLD).child(f.model.clone()))
                            .child(div().font_family(mono.clone()).child(f.target.clone()))
                            .child(div().flex_1())
                            .when(tryable, |el| {
                                el.child(
                                    Button::new(("try", i)).ghost().xsmall().label("try in sandbox").on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            let q = sample.clone();
                                            this.on_database = false;
                                            this.sandbox.update(cx, |s, cx| s.set_query(q, window, cx));
                                        }),
                                    ),
                                )
                            })
                            .when(on_db, |el| {
                                el.child(
                                    Button::new(("try-db", i)).ghost().xsmall().label("try on database").on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            let q = sample_db.clone();
                                            this.on_database = true;
                                            this.database.update(cx, |d, cx| d.run_query(q, window, cx));
                                        }),
                                    ),
                                )
                            }),
                    )
                    .child(div().font_family(mono.clone()).text_xs().child(f.sql.clone()))
            }))
    }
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
            .child(div().text_sm().child("Dialect"))
            .children([(Dialect::Postgres, "Postgres"), (Dialect::Sqlite, "SQLite")].map(|(d, label)| {
                Button::new(label).small().outline().label(label).selected(dialect == d).on_click(
                    cx.listener(move |this, _, window, cx| this.set_dialect(d, window, cx)),
                )
            }))
            .child(div().ml_4().text_sm().child("Fold roles as"))
            .child(div().w(px(160.)).child(Select::new(&self.roles).small()));
        let body = match &self.data {
            Err(e) => div().p_4().text_color(theme.danger).child(e.clone()).into_any_element(),
            Ok(d) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(div().flex_1().min_w_0().border_r_1().border_color(theme.border).child(self.migrations_panel(d, cx)))
                .child(div().flex_1().min_w_0().child(self.filters_panel(d, cx)))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(body)
            .child(
                div()
                    .h(px(340.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .px_2()
                            .pt_1()
                            .children([(false, "Sandbox"), (true, "Database")].map(|(db, label)| {
                                Button::new(label).ghost().xsmall().label(label).selected(self.on_database == db).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.on_database = db;
                                        cx.notify();
                                    }),
                                )
                            })),
                    )
                    .child(div().flex_1().min_h_0().map(|d| {
                        if self.on_database {
                            d.child(self.database.clone())
                        } else {
                            d.child(self.sandbox.clone())
                        }
                    })),
            )
    }
}

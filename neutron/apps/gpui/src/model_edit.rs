//! Editing the data model from the graph: add, drop or make optional a
//! model's attributes, add or remove a model. Each edit rewrites the one
//! declaration in its `.cedarschema` file, read fresh from disk; the
//! project then reloads like after any other change.

use crate::layout;
use crate::schema_edit as edit;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    select::{Select, SelectState},
    theme::ActiveTheme as _,
    IndexPath, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_core::schema::{FieldType, Origin};

/// Scalar choices and the declaration each makes.
const SCALARS: [(&str, &str, &str); 8] = [
    ("String", "", "String"),
    ("Long", "", "Long"),
    ("Bool", "", "Bool"),
    ("timestamp", "@type(\"timestamp\") ", "Long"),
    ("date", "@type(\"date\") ", "Long"),
    ("money", "@type(\"money\") ", "Long"),
    ("uuid", "@type(\"uuid\") ", "String"),
    ("json", "@type(\"json\") ", "String"),
];

pub enum ModelEditEvent {
    Created(String),
    Deleted,
}

impl EventEmitter<ModelEditEvent> for ModelEditor {}

pub struct ModelEditor {
    workspace: Entity<Workspace>,
    model: Option<String>,
    name: Entity<InputState>,
    ty: Entity<SelectState<Vec<SharedString>>>,
    optional: bool,
    new_model: Entity<InputState>,
    message: Option<SharedString>,
}

/// The `.cedarschema` source declaring `entity <name>`, if one does.
fn declaring(ws: &Workspace, name: &str) -> Option<(String, String)> {
    let p = ws.project.as_ref()?;
    p.sources
        .iter()
        .filter(|s| s.name.ends_with(".cedarschema"))
        .find(|s| edit::find_entity(&s.text, name).is_some())
        .map(|s| (s.name.clone(), s.text.clone()))
}

fn first_schema_file(ws: &Workspace) -> Option<(String, String)> {
    let p = ws.project.as_ref()?;
    let s = p.sources.iter().find(|s| s.name.ends_with(".cedarschema"))?;
    Some((s.name.clone(), s.text.clone()))
}

impl ModelEditor {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("new field"));
        let ty = cx.new(|cx| SelectState::new(vec![SharedString::from("String")], Some(IndexPath::new(0)), window, cx));
        let new_model = cx.new(|cx| InputState::new(window, cx).placeholder("NewModel"));
        Self {
            workspace,
            model: None,
            name,
            ty,
            optional: false,
            new_model,
            message: None,
        }
    }

    /// Edit this model (or none: offer a new one), with the types it may use.
    pub fn show(&mut self, model: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.model != model {
            self.message = None;
        }
        self.model = model;
        let mut types: Vec<SharedString> = SCALARS.iter().map(|s| SharedString::from(s.0)).collect();
        if let Some(s) = self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.as_ref()) {
            let mut enums: Vec<String> = s
                .models
                .values()
                .flat_map(|m| m.fields.values())
                .filter_map(|f| match &f.ty {
                    FieldType::Enum { name: Some(n), .. } => Some(n.clone()),
                    _ => None,
                })
                .collect();
            enums.sort();
            enums.dedup();
            let models: Vec<&String> = s.models.values().filter(|m| !m.join && !m.membership).map(|m| &m.name).collect();
            types.extend(enums.into_iter().map(SharedString::from));
            types.extend(models.iter().map(|m| SharedString::from(m.to_string())));
            types.extend(models.iter().map(|m| SharedString::from(format!("Set<{m}>"))));
        }
        self.ty.update(cx, |s, cx| {
            let keep = s.selected_value().cloned();
            let at = keep.and_then(|k| types.iter().position(|t| *t == k)).unwrap_or(0);
            s.set_items(types, window, cx);
            s.set_selected_index(Some(IndexPath::new(at)), window, cx);
        });
        cx.notify();
    }

    /// Rewrite one file and report how it went.
    fn write(&mut self, file: &str, text: Result<String, String>, cx: &mut Context<Self>) -> bool {
        let r = text.and_then(|t| self.workspace.read(cx).save(file, &t).map_err(|e| e.to_string()));
        self.message = r.as_ref().err().map(|e| SharedString::from(e.clone()));
        cx.notify();
        r.is_ok()
    }

    fn add_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else { return };
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            self.message = Some("a field name is letters, digits and _".into());
            cx.notify();
            return;
        }
        let ty = self.ty.read(cx).selected_value().cloned().unwrap_or_else(|| "String".into());
        let (annotation, base) = SCALARS
            .iter()
            .find(|s| s.0 == ty.as_ref())
            .map_or(("", ty.to_string()), |s| (s.1, s.2.to_string()));
        let decl = format!("{annotation}{name}{}: {base}", if self.optional { "?" } else { "" });
        let ws = self.workspace.read(cx);
        let (file, text) = match declaring(ws, &model) {
            Some((f, t)) => (f, edit::add_attr(&t, &model, &decl)),
            // A built-in model the project does not declare yet.
            None => match first_schema_file(ws) {
                Some((f, t)) => (f, Ok(edit::add_entity(&t, &format!("entity {model} {{\n  {decl},\n}};")))),
                None => return,
            },
        };
        if self.write(&file, text, cx) {
            self.name.update(cx, |n, cx| n.set_value("", window, cx));
        }
    }

    fn field_edit(&mut self, field: &str, f: impl FnOnce(&str, &str, &str) -> Result<String, String>, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else { return };
        let Some((file, text)) = declaring(self.workspace.read(cx), &model) else { return };
        let out = f(&text, &model, field);
        self.write(&file, out, cx);
    }

    fn add_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_model.read(cx).value().trim().to_string();
        if !name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) || !name.chars().all(|c| c.is_alphanumeric()) {
            self.message = Some("a model name is a capitalised word, like Invoice".into());
            cx.notify();
            return;
        }
        let ws = self.workspace.read(cx);
        let tenant = ws.project.as_ref().and_then(|p| p.schema.as_ref()).and_then(|s| s.tenant.clone());
        let Some((file, text)) = first_schema_file(ws) else { return };
        let decl = match tenant {
            Some(t) => format!("entity {name} in [{t}] {{\n}};"),
            None => format!("entity {name} {{\n}};"),
        };
        if self.write(&file, Ok(edit::add_entity(&text, &decl)), cx) {
            self.new_model.update(cx, |n, cx| n.set_value("", window, cx));
            cx.emit(ModelEditEvent::Created(name));
        }
    }

    fn delete_model(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else { return };
        let Some((file, text)) = declaring(self.workspace.read(cx), &model) else { return };
        if self.write(&file, edit::remove_entity(&text, &model), cx) {
            cx.emit(ModelEditEvent::Deleted);
        }
    }
}

impl Render for ModelEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let message = self.message.clone().map(|m| div().text_xs().text_color(theme.danger).child(m));
        let Some(name) = self.model.clone() else {
            return div()
                .flex()
                .flex_col()
                .gap_1()
                .mt_2()
                .child(div().font_weight(FontWeight::BOLD).child("New model"))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(div().flex_1().child(Input::new(&self.new_model).small()))
                        .child(Button::new("add-model").small().primary().label("Add").on_click(
                            cx.listener(|this, _, window, cx| this.add_model(window, cx)),
                        )),
                )
                .children(message);
        };
        let ws = self.workspace.read(cx);
        let model = ws.project.as_ref().and_then(|p| p.schema.as_ref()).and_then(|s| s.models.get(&name)).cloned();
        let declared: Vec<edit::Attr> = declaring(ws, &name)
            .and_then(|(_, t)| {
                let e = edit::find_entity(&t, &name)?;
                Some(e.body.map(|b| edit::attributes(&t, &b)).unwrap_or_default())
            })
            .unwrap_or_default();
        let deletable = model.as_ref().is_some_and(|m| m.origin == Origin::Project) && declaring(ws, &name).is_some();
        let Some(m) = model else { return div() };
        let glyph = |id: SharedString, label: &'static str, active: bool| {
            Button::new(id).ghost().xsmall().label(label).selected(active)
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().mt_2().font_weight(FontWeight::BOLD).child("Fields"))
            .children(m.fields.values().map(|f| {
                let editable = declared.iter().any(|a| a.name == f.name);
                let field = f.name.clone();
                let (f1, f2) = (field.clone(), field.clone());
                let optional = f.optional;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .font_family(mono.clone())
                    .text_xs()
                    .when(f.implicit, |d| d.opacity(0.6))
                    .child(div().flex_1().child(f.name.clone()))
                    .child(div().text_color(theme.muted_foreground).child(format!(
                        "{}{}",
                        layout::type_text(&f.ty, f.optional),
                        if f.unique { " unique" } else { "" }
                    )))
                    .when(editable, |d| {
                        d.child(
                            glyph(format!("opt-{field}").into(), "?", optional).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.field_edit(&f1, |t, m, a| edit::set_optional(t, m, a, !optional), cx)
                                },
                            )),
                        )
                        .child(glyph(format!("del-{field}").into(), "✕", false).on_click(cx.listener(
                            move |this, _, _, cx| this.field_edit(&f2, edit::remove_attr, cx),
                        )))
                    })
            }))
            .child(
                div()
                    .mt_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().child(Input::new(&self.name).small()))
                    .child(div().w(px(120.)).child(Select::new(&self.ty).small()))
                    .child(Button::new("new-optional").small().ghost().label("?").selected(self.optional).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.optional = !this.optional;
                            cx.notify();
                        }),
                    ))
                    .child(Button::new("add-field").small().primary().label("Add").on_click(
                        cx.listener(|this, _, window, cx| this.add_field(window, cx)),
                    )),
            )
            .children(message)
            .when(deletable, |d| {
                d.child(
                    div().flex().justify_end().child(
                        Button::new("delete-model").small().danger().label(format!("Delete {name}")).on_click(
                            cx.listener(|this, _, _, cx| this.delete_model(cx)),
                        ),
                    ),
                )
            })
    }
}

//! Editing the data model from the graph: add, change, drop or make
//! optional a model's attributes, add or remove a model. Each edit rewrites the one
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
use proton_core::schema::{FieldType, Origin};
use proton_studio::model;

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
    /// The field the form is editing; none when it adds one.
    editing: Option<String>,
    new_model: Entity<InputState>,
    message: Option<SharedString>,
}

impl ModelEditor {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("new field"));
        let ty = cx.new(|cx| {
            SelectState::new(
                vec![SharedString::from("String")],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let new_model = cx.new(|cx| InputState::new(window, cx).placeholder("NewModel"));
        Self {
            workspace,
            model: None,
            name,
            ty,
            optional: false,
            editing: None,
            new_model,
            message: None,
        }
    }

    /// Edit this model (or none: offer a new one), with the types it may use.
    pub fn show(&mut self, model: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.model != model {
            self.message = None;
            self.editing = None;
        }
        self.model = model;
        let types = model::types(self.workspace.read(cx).schema());
        let types: Vec<SharedString> = types.into_iter().map(SharedString::from).collect();
        self.ty.update(cx, |s, cx| {
            let keep = s.selected_value().cloned();
            let at = keep
                .and_then(|k| types.iter().position(|t| *t == k))
                .unwrap_or(0);
            s.set_items(types, window, cx);
            s.set_selected_index(Some(IndexPath::new(at)), window, cx);
        });
        cx.notify();
    }

    /// Say what is wrong with a change; whether nothing is.
    fn told(&mut self, r: Result<(), String>, cx: &mut Context<Self>) -> bool {
        self.message = r.as_ref().err().map(|e| SharedString::from(e.clone()));
        cx.notify();
        r.is_ok()
    }

    /// Add the field in the form, or save the one being edited.
    fn save_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = self.model.clone() else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_string();
        let ty = self.ty.read(cx).selected_value().cloned();
        let ty = ty.unwrap_or_else(|| "String".into());
        let (ws, old) = (self.workspace.read(cx), self.editing.as_deref());
        let saved = model::save_field(ws, &of, old, &name, &ty, self.optional);
        if self.told(saved, cx) {
            self.cancel(window, cx);
        }
    }

    /// Load a field into the form, to change it.
    fn edit_field(
        &mut self,
        name: &str,
        ty: &FieldType,
        optional: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = SharedString::from(model::type_label(ty));
        self.name
            .update(cx, |n, cx| n.set_value(name.to_string(), window, cx));
        self.ty
            .update(cx, |s, cx| s.set_selected_value(&label, window, cx));
        self.optional = optional;
        self.editing = Some(name.to_string());
        self.message = None;
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.optional = false;
        self.name.update(cx, |n, cx| n.set_value("", window, cx));
        cx.notify();
    }

    fn field_edit(
        &mut self,
        field: &str,
        f: impl FnOnce(&str, &str, &str) -> Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let changed = model::change_field(self.workspace.read(cx), &model, field, f);
        self.told(changed, cx);
    }

    fn add_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_model.read(cx).value().trim().to_string();
        let added = model::add_model(self.workspace.read(cx), &name);
        if self.told(added, cx) {
            self.new_model
                .update(cx, |n, cx| n.set_value("", window, cx));
            cx.emit(ModelEditEvent::Created(name));
        }
    }

    fn delete_model(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let removed = model::remove_model(self.workspace.read(cx), &model);
        if self.told(removed, cx) {
            cx.emit(ModelEditEvent::Deleted);
        }
    }
}

impl Render for ModelEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let message = self
            .message
            .clone()
            .map(|m| div().text_sm().text_color(theme.danger).child(m));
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
                        .child(
                            Button::new("add-model")
                                .tooltip("Add a model inside the tenant to the schema")
                                .small()
                                .primary()
                                .label("Add")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.add_model(window, cx)),
                                ),
                        ),
                )
                .children(message);
        };
        let ws = self.workspace.read(cx);
        let model = ws
            .project
            .as_ref()
            .and_then(|p| p.schema.as_ref())
            .and_then(|s| s.models.get(&name))
            .cloned();
        let declared: Vec<edit::Attr> = ws
            .declaring(&name)
            .and_then(|(_, t)| {
                let e = edit::find_entity(&t, &name)?;
                Some(e.body.map(|b| edit::attributes(&t, &b)).unwrap_or_default())
            })
            .unwrap_or_default();
        let deletable = model.as_ref().is_some_and(|m| m.origin == Origin::Project)
            && ws.declaring(&name).is_some();
        let Some(m) = model else { return div() };
        let glyph = |id: SharedString, label: &'static str, active: bool, tip: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected(active)
                .tooltip(tip)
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
                let ty = f.ty.clone();
                let editing = self.editing.as_ref() == Some(&f.name);
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .font_family(mono.clone())
                    .text_xs()
                    .when(f.implicit, |d| d.opacity(0.6))
                    .child(
                        div()
                            .id(SharedString::from(format!("name-{field}")))
                            .when(editable, |d| d.tooltip(crate::ui::tip("Change this field")))
                            .flex_shrink_0()
                            .rounded_sm()
                            .px_0p5()
                            .when(editing, |d| d.bg(theme.secondary))
                            .when(editable, |d| {
                                let field = field.clone();
                                d.cursor_pointer()
                                    .hover(|s| s.bg(theme.secondary))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.edit_field(&field, &ty, optional, window, cx)
                                    }))
                            })
                            .child(f.name.clone()),
                    )
                    // Long types (enums) are cut short, so the buttons stay.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_right()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{}{}",
                                layout::type_text(&f.ty, f.optional),
                                if f.unique { " unique" } else { "" }
                            )),
                    )
                    .when(editable, |d| {
                        d.child(
                            glyph(
                                format!("opt-{field}").into(),
                                "?",
                                optional,
                                "Make this field optional or required",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.field_edit(
                                        &f1,
                                        |t, m, a| edit::set_optional(t, m, a, !optional),
                                        cx,
                                    )
                                },
                            )),
                        )
                        .child(
                            glyph(
                                format!("del-{field}").into(),
                                "✕",
                                false,
                                "Remove this field from the schema",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.field_edit(&f2, edit::remove_attr, cx),
                            )),
                        )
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
                    .child(
                        Button::new("new-optional")
                            .tooltip("Make the new field optional (it may be left unset)")
                            .small()
                            .ghost()
                            .label("?")
                            .selected(self.optional)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.optional = !this.optional;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("save-field")
                            .tooltip(if self.editing.is_some() {
                                "Save the changes to this field in the schema"
                            } else {
                                "Add this field to the model in the schema"
                            })
                            .small()
                            .primary()
                            .label(if self.editing.is_some() {
                                "Save"
                            } else {
                                "Add"
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_field(window, cx)),
                            ),
                    )
                    .when(self.editing.is_some(), |d| {
                        d.child(
                            Button::new("cancel-field")
                                .tooltip("Stop changing this field")
                                .small()
                                .ghost()
                                .label("Cancel")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.cancel(window, cx)),
                                ),
                        )
                    }),
            )
            .when(!declared.is_empty() && self.editing.is_none(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Click a field's name to change it."),
                )
            })
            .children(message)
            .when(deletable, |d| {
                d.child(
                    div().flex().justify_end().child(
                        Button::new("delete-model")
                            .tooltip("Remove this model's declaration from the schema")
                            .small()
                            .danger()
                            .label(format!("Delete {name}"))
                            .on_click(cx.listener(|this, _, _, cx| this.delete_model(cx))),
                    ),
                )
            })
    }
}

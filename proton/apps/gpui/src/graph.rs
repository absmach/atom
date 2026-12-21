//! The model graph: every model as a box with its fields, an edge for each
//! reference. Drag to pan, scroll to zoom, click a model for its card, or
//! find one by its name or a field's.

use crate::layout::{self, Layout, Made, Show, Tone, HEADER, ROW, WIDTH};
use crate::model_edit::{ModelEditEvent, ModelEditor};
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme as _,
    Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::schema::{FieldType, Model, Schema, Scope};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

type Links = Vec<(String, String)>;

/// How wide a model's card is.
const CARD: f32 = 380.;

/// Where the graph is drawn: shared with the canvas, which learns its bounds
/// while painting.
#[derive(Default)]
struct Viewport {
    origin: Point<Pixels>,
    size: Size<Pixels>,
    /// Screen offset of the graph's (0, 0), relative to `origin`.
    dx: f32,
    dy: f32,
    zoom: f32,
    /// Fit the whole graph on the next paint.
    fit: bool,
    /// Panned or zoomed by hand: a resize no longer refits.
    touched: bool,
}

impl Viewport {
    fn to_graph(&self, p: Point<Pixels>) -> (f32, f32) {
        let x = (f32::from(p.x) - f32::from(self.origin.x) - self.dx) / self.zoom;
        let y = (f32::from(p.y) - f32::from(self.origin.y) - self.dy) / self.zoom;
        (x, y)
    }

    fn fit(&mut self, l: &Layout) {
        let (w, h) = (f32::from(self.size.width), f32::from(self.size.height));
        if w <= 0. || l.nodes.is_empty() {
            return;
        }
        // The boxes' extent, wherever they were dragged.
        let x0 = l.nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
        let y0 = l.nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
        let x1 = l.nodes.iter().map(|n| n.x + WIDTH).fold(f32::MIN, f32::max);
        let y1 = l.nodes.iter().map(|n| n.y + n.h).fold(f32::MIN, f32::max);
        let (gw, gh) = (x1 - x0, y1 - y0);
        self.zoom = (w / (gw + 80.)).min(h / (gh + 80.)).clamp(0.3, 1.2);
        self.dx = (w - gw * self.zoom) / 2. - x0 * self.zoom;
        self.dy = (h - gh * self.zoom) / 2. - y0 * self.zoom;
        self.fit = false;
    }

    /// Zoom by `factor`, keeping the graph point under `at` in place.
    fn zoom_at(&mut self, at: Point<Pixels>, factor: f32) {
        let (gx, gy) = self.to_graph(at);
        self.zoom = (self.zoom * factor).clamp(0.15, 2.5);
        self.dx = f32::from(at.x) - f32::from(self.origin.x) - gx * self.zoom;
        self.dy = f32::from(at.y) - f32::from(self.origin.y) - gy * self.zoom;
    }
}

/// What a press of the left button started.
#[derive(Clone, Copy)]
enum Drag {
    /// Panning: the offset when it started.
    Pan { dx: f32, dy: f32 },
    /// Moving a model: its index and where it was.
    Node { index: usize, x: f32, y: f32 },
}

pub enum GraphEvent {
    /// A model was clicked: show it in the source.
    Select(String),
}

impl EventEmitter<GraphEvent> for GraphView {}

pub struct GraphView {
    workspace: Entity<Workspace>,
    layout: Rc<Layout>,
    show: Show,
    selected: Option<String>,
    focus: FocusHandle,
    summary: bool,
    view: Rc<RefCell<Viewport>>,
    /// The press in progress: where it started, what it drags, whether it moved.
    drag: Option<(Point<Pixels>, Drag, bool)>,
    /// Models dragged by hand keep their place across reloads.
    placed: HashMap<String, (f32, f32)>,
    edit: Entity<ModelEditor>,
    /// What to find, the models it names, and which of them is shown.
    search: Entity<InputState>,
    found: Vec<String>,
    at: usize,
    _subs: Vec<Subscription>,
}

impl GraphView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let edit = cx.new(|cx| ModelEditor::new(workspace.clone(), window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a model or field"));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => this.find(window, cx),
                    // Enter goes on to the next model found.
                    InputEvent::PressEnter { .. } if !this.found.is_empty() => {
                        this.at = (this.at + 1) % this.found.len();
                        this.show_found(window, cx);
                    }
                    _ => {}
                }
            }),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                this.relayout(cx);
                this.sync_editor(window, cx);
            }),
            cx.subscribe_in(&edit, window, |this, _, ev: &ModelEditEvent, window, cx| {
                this.selected = match ev {
                    ModelEditEvent::Created(name) => {
                        this.focus.focus(window, cx);
                        Some(name.clone())
                    }
                    ModelEditEvent::Deleted => None,
                };
                this.sync_editor(window, cx);
            }),
        ];
        let mut g = Self {
            workspace,
            layout: Rc::default(),
            show: Show {
                built_in: false,
                generated: true,
            },
            selected: None,
            focus: cx.focus_handle(),
            summary: true,
            view: Rc::new(RefCell::new(Viewport {
                zoom: 1.,
                fit: true,
                ..Default::default()
            })),
            drag: None,
            placed: HashMap::new(),
            edit,
            search,
            found: Vec::new(),
            at: 0,
            _subs: subs,
        };
        g.relayout(cx);
        g.sync_editor(window, cx);
        g
    }

    /// Point the editor at the selected model.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        self.edit.update(cx, |e, cx| e.show(selected, window, cx));
        cx.notify();
    }

    pub fn dismiss_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.selected.take().is_none() {
            return false;
        }
        if self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.sync_editor(window, cx);
        true
    }

    fn relayout(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let mut next = match ws.project.as_ref().and_then(|p| p.schema.as_ref()) {
            Some(s) => layout::layout(s, self.show),
            // Keep the last graph while the sources do not compile.
            None => return,
        };
        let names = |l: &Layout| l.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
        if names(&next) != names(&self.layout) {
            self.view.borrow_mut().fit = true;
        }
        for n in &mut next.nodes {
            if let Some(&(x, y)) = self.placed.get(&n.name) {
                (n.x, n.y) = (x, y);
            }
        }
        self.layout = Rc::new(next);
        cx.notify();
    }

    fn model<'a>(&self, cx: &'a App) -> Option<&'a Model> {
        let name = self.selected.as_ref()?;
        self.workspace
            .read(cx)
            .project
            .as_ref()?
            .schema
            .as_ref()?
            .models
            .get(name)
    }

    /// The model under the pointer; later boxes are drawn on top.
    fn hit(&self, at: Point<Pixels>) -> Option<usize> {
        let (x, y) = self.view.borrow().to_graph(at);
        self.layout.nodes.iter().rposition(|n| n.contains(x, y))
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        let drag = match self.hit(ev.position) {
            Some(index) => {
                let n = &self.layout.nodes[index];
                Drag::Node {
                    index,
                    x: n.x,
                    y: n.y,
                }
            }
            None => {
                let v = self.view.borrow();
                Drag::Pan { dx: v.dx, dy: v.dy }
            }
        };
        self.drag = Some((ev.position, drag, false));
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((start, drag, moved)) = self.drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let (mx, my) = (
            f32::from(ev.position.x - start.x),
            f32::from(ev.position.y - start.y),
        );
        if !moved && mx.abs() + my.abs() <= 3. {
            return;
        }
        self.drag = Some((start, drag, true));
        match drag {
            Drag::Pan { dx, dy } => {
                let mut v = self.view.borrow_mut();
                v.dx = dx + mx;
                v.dy = dy + my;
                v.touched = true;
            }
            Drag::Node { index, x, y } => {
                let zoom = self.view.borrow().zoom;
                let layout = Rc::make_mut(&mut self.layout);
                let n = &mut layout.nodes[index];
                (n.x, n.y) = (x + mx / zoom, y + my / zoom);
                self.placed.insert(n.name.clone(), (n.x, n.y));
                self.view.borrow_mut().touched = true;
            }
        }
        cx.notify();
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let moved = self.drag.take().is_some_and(|d| d.2);
        if moved {
            cx.notify();
            return;
        }
        let hit = self
            .hit(ev.position)
            .map(|i| self.layout.nodes[i].name.clone());
        if let Some(name) = &hit {
            self.focus.focus(window, cx);
            cx.emit(GraphEvent::Select(name.clone()));
        }
        self.selected = hit;
        self.sync_editor(window, cx);
    }

    /// Select a model and bring it to the middle of the view.
    fn focus_model(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = self.layout.nodes.iter().find(|n| n.name == name) {
            let mut v = self.view.borrow_mut();
            let (w, h) = (f32::from(v.size.width), f32::from(v.size.height));
            // In the room the model's card leaves; where too little, at the
            // left edge, its names showing.
            let free = w - CARD - 24.;
            let left = match free >= WIDTH * v.zoom + 40. {
                true => (free - WIDTH * v.zoom) / 2.,
                false => 16.,
            };
            v.dx = left - n.x * v.zoom;
            v.dy = h / 2. - (n.y + n.h / 2.) * v.zoom;
            v.touched = true;
        }
        cx.emit(GraphEvent::Select(name.clone()));
        self.selected = Some(name);
        self.sync_editor(window, cx);
    }

    /// Find the models the search names, and show the first.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().to_string();
        let ws = self.workspace.read(cx);
        self.found = match ws.project.as_ref().and_then(|p| p.schema.as_ref()) {
            Some(s) => found(s, &text),
            None => Vec::new(),
        };
        self.at = 0;
        self.show_found(window, cx);
    }

    /// Bring the model found to the middle, readable, showing the kind of
    /// models it is among when they are hidden.
    fn show_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.found.get(self.at).cloned() else {
            cx.notify();
            return;
        };
        if !self.layout.nodes.iter().any(|n| n.name == name) {
            self.show = Show {
                built_in: true,
                generated: true,
            };
            self.relayout(cx);
        }
        {
            let mut v = self.view.borrow_mut();
            v.fit = false;
            v.zoom = v.zoom.max(1.);
        }
        self.focus_model(name, window, cx);
        // Showing it moves the source's cursor, and with it the keyboard:
        // typing goes on in the search.
        cx.defer_in(window, |this, window, cx| {
            this.search.update(cx, |s, cx| s.focus(window, cx));
        });
    }

    fn links(&self, m: &Model, cx: &App) -> (Links, Links) {
        match self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.as_ref())
        {
            Some(schema) => links(schema, m),
            None => (Vec::new(), Vec::new()),
        }
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let d = f32::from(ev.delta.pixel_delta(px(20.)).y);
        let mut v = self.view.borrow_mut();
        v.zoom_at(ev.position, (1. + d * 0.0015).clamp(0.5, 2.));
        v.touched = true;
        drop(v);
        cx.notify();
    }

    fn zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let mut v = self.view.borrow_mut();
        let center = point(
            v.origin.x + v.size.width / 2.,
            v.origin.y + v.size.height / 2.,
        );
        v.zoom_at(center, factor);
        v.touched = true;
        drop(v);
        cx.notify();
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .absolute()
            .top_2()
            .left_2()
            .flex()
            .gap_1()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .occlude()
            .items_center()
            .child(div().w(px(190.)).child(Input::new(&self.search).small()))
            .when(!self.search.read(cx).value().trim().is_empty(), |d| {
                d.child(div().text_xs().text_color(theme.muted_foreground).child(
                    match self.found.len() {
                        0 => "none".to_string(),
                        1 => "1".to_string(),
                        n => format!("{}/{n} ⏎", self.at + 1),
                    },
                ))
            })
            .child(
                Button::new("builtins")
                    .tooltip("Show or hide the models every app has: people, devices, memberships")
                    .map(|b| crate::ui::chosen(b, self.show.built_in, cx))
                    .small()
                    .label("Built-in")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show.built_in = !this.show.built_in;
                        this.relayout(cx);
                    })),
            )
            .child(
                Button::new("generated")
                    .tooltip("Show or hide the tables Proton derives: joins, grants, custom roles")
                    .map(|b| crate::ui::chosen(b, self.show.generated, cx))
                    .small()
                    .label("Generated")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show.generated = !this.show.generated;
                        this.relayout(cx);
                    })),
            )
            .child(
                Button::new("fit")
                    .tooltip("Fit the whole graph in view")
                    .ghost()
                    .small()
                    .label("Fit")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let mut v = this.view.borrow_mut();
                        v.fit = true;
                        v.touched = false;
                        drop(v);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("arrange")
                    .tooltip("Lay the models out again, forgetting where you dragged them")
                    .ghost()
                    .small()
                    .label("Arrange")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.placed.clear();
                        this.view.borrow_mut().fit = true;
                        this.relayout(cx);
                    })),
            )
            .child(
                Button::new("zoom-out")
                    .tooltip("Zoom out")
                    .ghost()
                    .small()
                    .label("−")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom(1. / 1.2, cx))),
            )
            .child(
                Button::new("zoom-in")
                    .tooltip("Zoom in")
                    .ghost()
                    .small()
                    .label("+")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom(1.2, cx))),
            )
    }

    /// A card over the graph: the selected model, or a short summary.
    fn card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let frame = |w: f32| {
            div()
                .id("card")
                .absolute()
                .top(px(52.))
                .right_2()
                .w(px(w))
                .max_h(relative(0.85))
                .overflow_y_scroll()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .occlude()
                .flex()
                .flex_col()
                .gap_1()
                .text_sm()
        };
        let close = |id: &'static str| Button::new(id).ghost().small().label("✕").tooltip("Close");
        let heading = |s: &'static str| div().mt_2().font_weight(FontWeight::BOLD).child(s);
        if let Some(m) = self.model(cx).cloned() {
            let scope = match &m.scope {
                Scope::Tenant { field } => format!("inside the tenant via .{field}"),
                Scope::TenantRoot => "the tenant".into(),
                Scope::Global => "global".into(),
            };
            let mut rules: Vec<(String, bool, String)> = Vec::new();
            for (a, r) in &m.access.actions {
                if let Some(s) = &r.allow_src {
                    rules.push((a.as_str().into(), true, s.clone()));
                }
                if let Some(s) = &r.deny_src {
                    rules.push((a.as_str().into(), false, s.clone()));
                }
            }
            for (f, rs) in &m.access.fields {
                for (fa, r) in rs {
                    if let Some(s) = &r.allow_src {
                        rules.push((format!("{} .{f}", fa.as_action().as_str()), true, s.clone()));
                    }
                }
            }
            let card = frame(CARD)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .child(m.name.clone()),
                        )
                        .child(close("close").on_click(cx.listener(|this, _, window, cx| {
                            this.dismiss_card(window, cx);
                        }))),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("table {} · {scope}", m.table)),
                )
                .child(self.edit.clone())
                .map(|card| {
                    let (out, incoming) = self.links(&m, cx);
                    let row = |i: usize,
                               dir: &str,
                               label: String,
                               target: String,
                               cx: &mut Context<Self>| {
                        div()
                            .id(SharedString::from(format!("link-{dir}-{i}")))
                            .px_1()
                            .rounded_sm()
                            .font_family(mono.clone())
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.secondary))
                            .tooltip(crate::ui::tip(format!("Go to {target}")))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus_model(target.clone(), window, cx)
                            }))
                            .child(label)
                    };
                    let mut card = card.child(heading("Links"));
                    if out.is_empty() && incoming.is_empty() {
                        card = card.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("No references to or from this model."),
                        );
                    }
                    if !out.is_empty() {
                        card = card.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("References"),
                        );
                        for (i, (label, target)) in out.into_iter().enumerate() {
                            card = card.child(row(i, "out", label, target, cx));
                        }
                    }
                    if !incoming.is_empty() {
                        card = card.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Referenced by"),
                        );
                        for (i, (label, target)) in incoming.into_iter().enumerate() {
                            card = card.child(row(i, "in", label, target, cx));
                        }
                    }
                    card
                })
                .child(heading("Access"))
                .when(rules.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("No rules: every action is denied."),
                    )
                })
                .children(rules.into_iter().map(|(what, allow, src)| {
                    div()
                        .flex()
                        .flex_col()
                        .py_1()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .text_xs()
                                .child(div().font_family(mono.clone()).child(what))
                                .child(
                                    div()
                                        .text_color(if allow {
                                            theme.success
                                        } else {
                                            theme.danger
                                        })
                                        .child(if allow { "allow" } else { "deny" }),
                                ),
                        )
                        .child(div().font_family(mono.clone()).text_xs().child(src))
                }))
                .when(!m.skip.is_empty(), |d| {
                    d.child(heading("Skipped properties")).children(
                        m.skip
                            .iter()
                            .map(|(p, why)| div().text_sm().child(format!("{p}: {why}"))),
                    )
                });
            return Some(card.into_any_element());
        }
        if !self.summary {
            return None;
        }
        let ws = self.workspace.read(cx);
        let s = ws.project.as_ref()?.schema.as_ref()?;
        let card = frame(270.)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{} models", self.layout.nodes.len())),
                    )
                    .child(close("hide").on_click(cx.listener(|this, _, _, cx| {
                        this.summary = false;
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Tenant {} · roles {}",
                        s.tenant.as_deref().unwrap_or("none"),
                        s.roles.join(", ")
                    )),
            )
            .when(!s.role_includes.is_empty(), |d| {
                d.child(heading("Role inheritance"))
                    .children(s.role_includes.iter().map(|(r, inc)| {
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .child(format!("{r} → {}", inc.join(", ")))
                    }))
            })
            .child(
                div()
                    .mt_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Click a model for its fields and access rules."),
            )
            .child(self.edit.clone());
        Some(card.into_any_element())
    }
}

/// A model's references and the references to it, as `(label, model)`.
/// The models `text` names, best first: by their own name (the same, then
/// starting with it, then holding it), then by the name of a field of theirs.
/// Case does not matter.
fn found(schema: &Schema, text: &str) -> Vec<String> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return Vec::new();
    }
    let rank = |m: &Model| {
        let name = m.name.to_lowercase();
        if name == text {
            Some(0)
        } else if name.starts_with(&text) {
            Some(1)
        } else if name.contains(&text) {
            Some(2)
        } else if m.fields.keys().any(|f| f.to_lowercase() == text) {
            Some(3)
        } else if m.fields.keys().any(|f| f.to_lowercase().contains(&text)) {
            Some(4)
        } else {
            None
        }
    };
    let mut all: Vec<(u8, &str)> = schema
        .models
        .values()
        .filter_map(|m| Some((rank(m)?, m.name.as_str())))
        .collect();
    all.sort();
    all.into_iter().map(|(_, n)| n.to_string()).collect()
}

fn links(schema: &proton_core::Schema, m: &Model) -> (Links, Links) {
    let tenant = |f: &proton_core::schema::Field| if f.implicit { " (tenant)" } else { "" };
    let out = m
        .fields
        .values()
        .filter_map(|f| match &f.ty {
            FieldType::Ref { target } => Some((
                format!(
                    "{} → {target}{}{}",
                    f.name,
                    if f.optional { "?" } else { "" },
                    tenant(f)
                ),
                target.clone(),
            )),
            FieldType::Many {
                target, through, ..
            } => Some((
                format!("{} → {target}[] via {through}", f.name),
                target.clone(),
            )),
            FieldType::PrincipalRef => {
                Some((format!("{} → a user or device", f.name), "User".to_string()))
            }
            _ => None,
        })
        .collect();
    let incoming = schema
        .models
        .values()
        .flat_map(|o| o.fields.values().map(move |f| (o, f)))
        .filter_map(|(o, f)| match &f.ty {
            FieldType::Ref { target } if *target == m.name => Some((
                format!("{}.{}{}", o.name, f.name, tenant(f)),
                o.name.clone(),
            )),
            FieldType::Many { target, .. } if *target == m.name => {
                Some((format!("{}.{}[]", o.name, f.name), o.name.clone()))
            }
            _ => None,
        })
        .collect();
    (out, incoming)
}

/// Colours the canvas needs, copied out of the theme.
/// What the colours of the boxes mean.
fn legend(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let swatch = |color: Hsla, label: &'static str| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .whitespace_nowrap()
            .child(div().w(px(10.)).h(px(10.)).rounded_sm().bg(color))
            .child(label)
    };
    div()
        .absolute()
        .bottom_2()
        .left_2()
        .flex()
        .gap_3()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_sm()
        .text_color(theme.muted_foreground)
        .occlude()
        .child(swatch(theme.cyan, "tenant"))
        .child(swatch(theme.primary, "in a tenant"))
        .child(swatch(theme.magenta, "built-in"))
        .child(swatch(theme.green, "generated"))
        .child(div().child("┄ compiler-added"))
}

#[derive(Clone)]
struct Palette {
    bg: Hsla,
    panel: Hsla,
    head: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    root: Hsla,
    builtin: Hsla,
    generated: Hsla,
    selected: Hsla,
    edge: Hsla,
    font: SharedString,
    mono: SharedString,
}

enum TextAnchor {
    Left(Point<Pixels>),
    Right(Point<Pixels>),
}

fn paint_text(
    s: &str,
    anchor: TextAnchor,
    size: Pixels,
    color: Hsla,
    font: Font,
    window: &mut Window,
    cx: &mut App,
) {
    if s.is_empty() {
        return;
    }
    let run = TextRun {
        len: s.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(s.to_string().into(), size, &[run], None);
    let at = match anchor {
        TextAnchor::Right(at) => point(at.x - line.width, at.y),
        TextAnchor::Left(at) => at,
    };
    let _ = line.paint(at, size * 1.25, TextAlign::Left, None, window, cx);
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

fn paint_graph(
    l: &Layout,
    v: &Viewport,
    selected: Option<&str>,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let z = v.zoom;
    let at = |x: f32, y: f32| point(v.origin.x + px(v.dx + x * z), v.origin.y + px(v.dy + y * z));
    let text = z > 0.3;

    // Edges first, so the boxes sit on top of them. With a model selected,
    // its own edges stand out, drawn last, and the rest fade.
    let involved = |e: &crate::layout::Edge| {
        selected.is_some_and(|s| l.nodes[e.from].name == s || l.nodes[e.to].name == s)
    };
    let mut edges: Vec<&crate::layout::Edge> = l.edges.iter().collect();
    edges.sort_by_key(|e| involved(e));
    for e in edges {
        let (a, b) = (&l.nodes[e.from], &l.nodes[e.to]);
        let y0 = a.y + HEADER + e.row as f32 * ROW + ROW / 2.;
        let (start, end) = (at(a.x + WIDTH, y0), at(b.x - 6., b.y + HEADER / 2.));
        let bend = px((f32::from(end.x - start.x).abs() / 2.).max(60. * z));
        let on = involved(e);
        let faded = selected.is_some() && !on;
        let base = if on { p.selected } else { p.edge };
        let mut color = if e.implicit { base.opacity(0.45) } else { base };
        if faded {
            color = color.opacity(0.2);
        }
        let mut path = PathBuilder::stroke(px(if on { 2.5 } else { 1.5 }));
        if e.implicit {
            path = path.dash_array(&[px(5. * z), px(4. * z)]);
        }
        path.move_to(start);
        path.cubic_bezier_to(
            end,
            point(start.x + bend, start.y),
            point(end.x - bend, end.y),
        );
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        // Arrowhead.
        let tip = at(b.x, b.y + HEADER / 2.);
        let mut head = PathBuilder::fill();
        head.move_to(tip);
        head.line_to(point(tip.x - px(8. * z), tip.y - px(4.5 * z)));
        head.line_to(point(tip.x - px(8. * z), tip.y + px(4.5 * z)));
        head.close();
        if let Ok(head) = head.build() {
            window.paint_path(head, color);
        }
        if text && z > 0.5 {
            let mid = point((start.x + end.x) / 2., (start.y + end.y) / 2. - px(14. * z));
            let label = if on {
                p.text
            } else if faded {
                p.muted.opacity(0.3)
            } else {
                p.muted
            };
            paint_text(
                &e.label,
                TextAnchor::Left(mid),
                px(11. * z),
                label,
                font(p.mono.clone()),
                window,
                cx,
            );
        }
    }

    for n in &l.nodes {
        let o = at(n.x, n.y);
        let bounds = Bounds::new(o, size(px(WIDTH * z), px(n.h * z)));
        let is_sel = selected == Some(n.name.as_str());
        // What the model is shows in its border and header: the tenant, a
        // model inside it, a built-in or a generated one; a selected one is outlined white.
        let tone = match (n.made, n.tone) {
            (Made::BuiltIn, _) => Some(p.builtin),
            (Made::Generated, _) => Some(p.generated),
            (Made::Project, Tone::Root) => Some(p.root),
            (Made::Project, Tone::Scoped) => Some(p.accent),
            (Made::Project, Tone::Global) => None,
        };
        let border = if is_sel {
            p.text
        } else {
            tone.map_or(p.border, |c| c.opacity(0.75))
        };
        let dim = if n.made != Made::Project { 0.75 } else { 1. };
        let r = px(8. * z);
        window.paint_quad(quad(
            bounds,
            r,
            p.panel,
            px(if is_sel { 2.5 } else { 1. }),
            border,
            if n.made == Made::Generated {
                BorderStyle::Dashed
            } else {
                BorderStyle::Solid
            },
        ));
        let head = Bounds::new(
            o + point(px(1.), px(1.)),
            size(px(WIDTH * z) - px(2.), px(HEADER * z)),
        );
        window.paint_quad(quad(
            head,
            Corners {
                top_left: r,
                top_right: r,
                bottom_left: px(0.),
                bottom_right: px(0.),
            },
            tone.map_or(p.head, |c| p.head.blend(c.opacity(0.2))),
            px(0.),
            p.border,
            BorderStyle::Solid,
        ));
        if !text {
            continue;
        }
        let bold = Font {
            weight: FontWeight::BOLD,
            ..font(p.font.clone())
        };
        let right = o.x + px((WIDTH - 10.) * z);
        paint_text(
            &n.name,
            TextAnchor::Left(o + point(px(10. * z), px(8. * z))),
            px(13. * z),
            p.text.opacity(dim),
            bold,
            window,
            cx,
        );
        let mut tags = Vec::new();
        if n.principal {
            tags.push("principal".to_string());
        }
        if n.rules > 0 {
            tags.push(format!("{} rules", n.rules));
        }
        tags.push(n.origin.to_string());
        paint_text(
            &tags.join(" · "),
            TextAnchor::Right(point(right, o.y + px(10. * z))),
            px(10.5 * z),
            p.muted,
            font(p.font.clone()),
            window,
            cx,
        );
        for (i, f) in n.fields.iter().enumerate() {
            let y = HEADER + 4. + i as f32 * ROW;
            let c = if f.implicit { 0.55 } else { dim };
            let row = o + point(px(10. * z), px(y * z));
            paint_text(
                &f.name,
                TextAnchor::Left(row),
                px(11.5 * z),
                p.text.opacity(c),
                font(p.mono.clone()),
                window,
                cx,
            );
            paint_text(
                &clip(&f.ty, 22),
                TextAnchor::Right(point(right, row.y)),
                px(11.5 * z),
                p.muted.opacity(c),
                font(p.mono.clone()),
                window,
                cx,
            );
        }
    }
    let _ = p.bg;
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let palette = Palette {
            bg: theme.background,
            panel: theme.sidebar,
            head: theme.secondary,
            border: theme.border,
            text: theme.foreground,
            muted: theme.muted_foreground,
            accent: theme.primary,
            root: theme.cyan,
            builtin: theme.magenta,
            generated: theme.green,
            selected: theme.primary,
            edge: theme.muted_foreground,
            font: theme.font_family.clone(),
            mono: theme.mono_font_family.clone(),
        };
        let compiles = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .is_some_and(|p| p.schema.is_some());
        let (layout, view, selected) = (
            self.layout.clone(),
            self.view.clone(),
            self.selected.clone(),
        );
        let layout2 = layout.clone();
        let surface = canvas(
            move |bounds, _, _| {
                let mut v = view.borrow_mut();
                if v.size != bounds.size && !v.touched {
                    v.fit = true;
                }
                v.origin = bounds.origin;
                v.size = bounds.size;
                if v.fit {
                    v.fit(&layout2);
                }
                view.clone()
            },
            move |_, view, window, cx| {
                let v = view.borrow();
                paint_graph(&layout, &v, selected.as_deref(), &palette, window, cx);
            },
        )
        .size_full();
        div()
            .id("graph")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .id("graph-surface")
                    .size_full()
                    .cursor(if self.drag.is_some_and(|d| d.2) {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::Arrow
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_scroll(cx.listener(Self::scroll))
                    .child(surface),
            )
            .child(self.controls(cx))
            .child(legend(cx))
            .when(!compiles, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .left_2()
                        .px_2()
                        .rounded_md()
                        .bg(cx.theme().danger)
                        .text_color(cx.theme().danger_foreground)
                        .text_sm()
                        .child("The sources do not compile; showing the last graph that did."),
                )
            })
            .when_some(self.card(cx), |d, c| d.child(c))
            .when(self.selected.is_none() && !self.summary, |d| {
                d.child(
                    div().absolute().top_2().right_2().occlude().child(
                        Button::new("show-summary")
                            .tooltip("Show the summary")
                            .ghost()
                            .small()
                            .label("ⓘ")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.summary = true;
                                cx.notify();
                            })),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_models_by_name_then_by_field() {
        let source = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[source(
            "a.cedarschema",
            "@tenant entity Shop { admin: Role }; entity Note in [Shop] { shop: Shop, title: String };
             entity Notebook in [Shop] { shop: Shop, name: String }; entity Tag in [Shop] { shop: Shop, note: Note };",
        )]);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        assert_eq!(super::found(&s, " note"), ["Note", "Notebook", "Tag"]);
        assert_eq!(super::found(&s, "TITLE"), ["Note"]);
        assert!(super::found(&s, "zzz").is_empty() && super::found(&s, " ").is_empty());
    }

    #[test]
    fn lists_links_both_ways() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let s = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let (out, incoming) = super::links(&s, &s.models["Project"]);
        let out: Vec<&str> = out.iter().map(|l| l.0.as_str()).collect();
        assert!(
            out.contains(&"members → User[] via ProjectMember"),
            "{out:?}"
        );
        assert!(out.contains(&"owner → User"), "{out:?}");
        let incoming: Vec<&str> = incoming.iter().map(|l| l.0.as_str()).collect();
        assert!(incoming.contains(&"Task.project"), "{incoming:?}");
        assert!(incoming.contains(&"ProjectMember.project"), "{incoming:?}");
    }
}

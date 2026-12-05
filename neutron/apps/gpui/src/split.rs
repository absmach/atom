//! A row of panels: drag a divider to resize its neighbours, ‹ › on it to
//! collapse one of them to a strip, ⇄ to swap them. A strip opens again
//! when clicked.

use gpui_kit::component::theme::ActiveTheme as _;
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneId {
    Source,
    Graph,
    /// The current view, on tabs other than Source & model.
    Main,
    Agent,
}

const STRIP: f32 = 30.;
const DIVIDER: f32 = 14.;
const MIN: f32 = 160.;

struct Pane {
    weight: f32,
    collapsed: bool,
}

#[derive(Clone, Copy)]
struct Drag {
    left: PaneId,
    right: PaneId,
    start: Pixels,
    weights: (f32, f32),
    /// Pixels per unit of weight when the drag started.
    scale: f32,
}

pub struct Split {
    order: Vec<PaneId>,
    panes: HashMap<PaneId, Pane>,
    drag: Option<Drag>,
    width: Rc<Cell<Pixels>>,
}

/// A view that holds a split.
pub trait HasSplit: 'static {
    fn split(&mut self) -> &mut Split;
}

impl Default for Split {
    fn default() -> Self {
        let weight = |id| match id {
            PaneId::Source => 1.,
            PaneId::Graph => 1.2,
            PaneId::Main => 2.,
            PaneId::Agent => 0.9,
        };
        let order = vec![PaneId::Source, PaneId::Graph, PaneId::Main, PaneId::Agent];
        let panes = order.iter().map(|&id| (id, Pane { weight: weight(id), collapsed: false })).collect();
        Self {
            order,
            panes,
            drag: None,
            width: Rc::new(Cell::new(px(0.))),
        }
    }
}

impl Split {
    fn collapsed(&self, id: PaneId) -> bool {
        self.panes[&id].collapsed
    }

    pub fn set_collapsed(&mut self, id: PaneId, collapsed: bool) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.collapsed = collapsed;
        }
    }

    fn swap(&mut self, a: PaneId, b: PaneId) {
        let (i, j) = (self.order.iter().position(|&x| x == a), self.order.iter().position(|&x| x == b));
        if let (Some(i), Some(j)) = (i, j) {
            self.order.swap(i, j);
        }
    }

    fn drag_to(&mut self, x: Pixels) {
        let Some(d) = self.drag else { return };
        let total = d.weights.0 + d.weights.1;
        let min = MIN / d.scale;
        let left = (d.weights.0 + f32::from(x - d.start) / d.scale).clamp(min.min(total / 2.), (total - min).max(total / 2.));
        self.panes.get_mut(&d.left).unwrap().weight = left;
        self.panes.get_mut(&d.right).unwrap().weight = total - left;
    }

    /// The panes of `children`, in the split's order, with dividers.
    pub fn render<V: HasSplit>(&self, mut children: Vec<(PaneId, &'static str, AnyElement)>, cx: &mut Context<V>) -> AnyElement {
        let theme = cx.theme().clone();
        children.sort_by_key(|(id, _, _)| self.order.iter().position(|x| x == id));
        let ids: Vec<PaneId> = children.iter().map(|c| c.0).collect();
        let open_weight: f32 = ids.iter().filter(|id| !self.collapsed(**id)).map(|id| self.panes[id].weight).sum();
        let strips = ids.iter().filter(|id| self.collapsed(**id)).count() as f32;
        let free = f32::from(self.width.get()) - strips * STRIP - (ids.len().saturating_sub(1)) as f32 * DIVIDER;
        let scale = (free / open_weight.max(0.01)).max(1.);

        let mut row = div().id("split").relative().size_full().flex();
        for (i, (id, title, el)) in children.into_iter().enumerate() {
            if i > 0 {
                row = row.child(self.divider(ids[i - 1], id, scale, &theme, cx));
            }
            row = row.child(if self.collapsed(id) {
                strip(id, title, &theme, cx).into_any_element()
            } else {
                let mut pane = div().h_full().min_w_0().overflow_hidden().child(el);
                let s = pane.style();
                s.flex_grow = Some(self.panes[&id].weight);
                s.flex_shrink = Some(1.);
                s.flex_basis = Some(px(0.).into());
                pane.into_any_element()
            });
        }
        // Learn the row's width, and follow the mouse anywhere while dragging.
        let width = self.width.clone();
        let dragging = self.drag.is_some();
        let view = cx.entity().downgrade();
        row.child(
            canvas(
                move |bounds, _, _| width.set(bounds.size.width),
                move |_, _, window, _| {
                    if !dragging {
                        return;
                    }
                    let v = view.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                        let _ = v.update(cx, |v, cx| {
                            v.split().drag_to(e.position.x);
                            cx.notify();
                        });
                    });
                    let v = view.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        let _ = v.update(cx, |v, cx| {
                            v.split().drag = None;
                            cx.notify();
                        });
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
    }

    fn divider<V: HasSplit>(&self, left: PaneId, right: PaneId, scale: f32, theme: &gpui_kit::component::theme::Theme, cx: &mut Context<V>) -> impl IntoElement {
        let resizable = !self.collapsed(left) && !self.collapsed(right);
        let key = format!("{left:?}-{right:?}");
        let (fg, hover) = (theme.muted_foreground, theme.secondary);
        let button = |id: &str, label: &'static str| {
            div()
                .id(SharedString::from(format!("{id}-{key}")))
                .w(px(DIVIDER))
                .h(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .text_sm()
                .text_color(fg)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(label)
        };
        div()
            .id(SharedString::from(format!("divider-{key}")))
            .relative()
            .w(px(DIVIDER))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .border_x_1()
            .border_color(theme.border)
            .when(resizable, |d| {
                d.cursor(CursorStyle::ResizeLeftRight)
                    .hover(|s| s.bg(theme.primary.opacity(0.5)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            let s = v.split();
                            s.drag = Some(Drag {
                                left,
                                right,
                                start: e.position.x,
                                weights: (s.panes[&left].weight, s.panes[&right].weight),
                                scale,
                            });
                            cx.notify();
                        }),
                    )
            })
            // Collapse either neighbour at the top, swap them at the bottom.
            .child(
                div()
                    .absolute()
                    .top_1()
                    .left(px(-1.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .occlude()
                    .when(!self.collapsed(left), |d| {
                        d.child(button("fold-left", "‹").on_click(cx.listener(move |v, _, _, cx| {
                            v.split().set_collapsed(left, true);
                            cx.notify();
                        })))
                    })
                    .when(!self.collapsed(right), |d| {
                        d.child(button("fold-right", "›").on_click(cx.listener(move |v, _, _, cx| {
                            v.split().set_collapsed(right, true);
                            cx.notify();
                        })))
                    }),
            )
            .child(
                div().absolute().bottom_2().left(px(-1.)).occlude().child(
                    button("swap", "⇄").on_click(cx.listener(move |v, _, _, cx| {
                        v.split().swap(left, right);
                        cx.notify();
                    })),
                ),
            )
    }
}

/// A collapsed pane: its name down a narrow strip; a click opens it.
fn strip<V: HasSplit>(id: PaneId, title: &'static str, theme: &gpui_kit::component::theme::Theme, cx: &mut Context<V>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("strip-{id:?}")))
        .w(px(STRIP))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_center()
        .pt_2()
        .gap_0p5()
        .bg(theme.sidebar)
        .text_xs()
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(|s| s.bg(theme.secondary))
        .on_click(cx.listener(move |v, _, _, cx| {
            v.split().set_collapsed(id, false);
            cx.notify();
        }))
        .child(div().text_color(theme.foreground).child("+"))
        .children(title.chars().map(|c| div().child(c.to_string())))
}

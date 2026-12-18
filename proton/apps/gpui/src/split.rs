//! A row of panels split by thin lines: drag a line to resize its
//! neighbours, the button across it to swap them. The outer panels fold to
//! a strip from the window's corners; a strip opens again when clicked. The
//! button in a panel's bottom corner fills the window with it, and again
//! brings the others back.

use gpui_kit::assets::IconName;
use gpui_kit::component::{theme::ActiveTheme as _, Icon, Sizable as _};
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
const DIVIDER: f32 = 1.;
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
    /// The panel filling the window, when one does.
    maximized: Option<PaneId>,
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
        let panes = order
            .iter()
            .map(|&id| {
                (
                    id,
                    Pane {
                        weight: weight(id),
                        collapsed: false,
                    },
                )
            })
            .collect();
        Self {
            order,
            panes,
            drag: None,
            width: Rc::new(Cell::new(px(0.))),
            maximized: None,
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
        let (i, j) = (
            self.order.iter().position(|&x| x == a),
            self.order.iter().position(|&x| x == b),
        );
        if let (Some(i), Some(j)) = (i, j) {
            self.order.swap(i, j);
        }
    }

    fn drag_to(&mut self, x: Pixels) {
        let Some(d) = self.drag else { return };
        let total = d.weights.0 + d.weights.1;
        let min = MIN / d.scale;
        let left = (d.weights.0 + f32::from(x - d.start) / d.scale)
            .clamp(min.min(total / 2.), (total - min).max(total / 2.));
        self.panes.get_mut(&d.left).unwrap().weight = left;
        self.panes.get_mut(&d.right).unwrap().weight = total - left;
    }

    /// The panes of `children`, in the split's order, with dividers.
    pub fn render<V: HasSplit>(
        &self,
        mut children: Vec<(PaneId, &'static str, AnyElement)>,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        children.sort_by_key(|(id, _, _)| self.order.iter().position(|x| x == id));
        let open = children.iter().filter(|c| !self.collapsed(c.0)).count();
        let max = self
            .maximized
            .filter(|m| children.iter().any(|c| c.0 == *m));
        if let Some(m) = max {
            children.retain(|c| c.0 == m);
        }
        let ids: Vec<PaneId> = children.iter().map(|c| c.0).collect();
        let open_weight: f32 = ids
            .iter()
            .filter(|id| !self.collapsed(**id))
            .map(|id| self.panes[id].weight)
            .sum();
        let strips = ids.iter().filter(|id| self.collapsed(**id)).count() as f32;
        let free = f32::from(self.width.get())
            - strips * STRIP
            - (ids.len().saturating_sub(1)) as f32 * DIVIDER;
        let scale = (free / open_weight.max(0.01)).max(1.);

        let mut row = div().id("split").relative().size_full().flex();
        for (i, (id, title, el)) in children.into_iter().enumerate() {
            if i > 0 {
                row = row.child(self.divider(ids[i - 1], id, scale, &theme, cx));
            }
            row = row.child(if self.collapsed(id) {
                strip(id, title, &theme, cx).into_any_element()
            } else {
                let mut pane = div()
                    .relative()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(el)
                    .when(max.is_some() || open > 1, |d| {
                        d.child(maximize(id, title, max.is_some(), &theme, cx))
                    });
                let s = pane.style();
                // Flexbox leaves room over when the weights sum to less than 1.
                s.flex_grow = Some(self.panes[&id].weight / open_weight.max(0.01));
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

    /// A one-pixel line between two panes: drag it to resize them; the
    /// button across it near the bottom swaps them.
    fn divider<V: HasSplit>(
        &self,
        left: PaneId,
        right: PaneId,
        scale: f32,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<V>,
    ) -> impl IntoElement {
        let resizable = !self.collapsed(left) && !self.collapsed(right);
        let key = format!("{left:?}-{right:?}");
        // Drawn above both panes, so the handle and the button reach over them.
        let handle = div()
            .id(SharedString::from(format!("handle-{key}")))
            .when(resizable, |d| d.tooltip(crate::ui::tip("Drag to resize")))
            .absolute()
            .top_0()
            .left(px(-3.))
            .w(px(7.))
            .h_full()
            .when(resizable, |d| {
                d.cursor(CursorStyle::ResizeLeftRight)
                    .hover(|s| s.bg(theme.primary.opacity(0.35)))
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
            });
        let swap = div()
            .id(SharedString::from(format!("swap-{key}")))
            .tooltip(crate::ui::tip("Swap these two panels"))
            .absolute()
            .bottom_3()
            .left(px(-10.))
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(|s| s.bg(theme.secondary).text_color(theme.foreground))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.split().swap(left, right);
                cx.notify();
            }))
            .child(Icon::new(IconName::ArrowLeftRight).xsmall());
        div()
            .relative()
            .w(px(DIVIDER))
            .h_full()
            .flex_shrink_0()
            .bg(theme.border)
            .child(
                deferred(div().absolute().size_full().child(handle).child(swap)).with_priority(1),
            )
    }

    /// The first and the last pane of `ids` in the split's order: the ones
    /// the corner buttons fold.
    pub fn edges(&self, ids: &[PaneId]) -> (Option<PaneId>, Option<PaneId>) {
        let mut ids = ids.to_vec();
        ids.sort_by_key(|id| self.order.iter().position(|x| x == id));
        (
            ids.first().copied(),
            ids.last().copied().filter(|_| ids.len() > 1),
        )
    }

    pub fn is_collapsed(&self, id: PaneId) -> bool {
        self.collapsed(id)
    }
}

/// The corner button that fills the window with a panel, or restores the
/// others when it already does.
fn maximize<V: HasSplit>(
    id: PaneId,
    title: &'static str,
    on: bool,
    theme: &gpui_kit::component::theme::Theme,
    cx: &mut Context<V>,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("max-{id:?}")))
        .tooltip(crate::ui::tip(if on {
            "Bring the other panels back".to_string()
        } else {
            format!("Fill the window with {title}")
        }))
        .absolute()
        .bottom_2()
        .right(px(18.))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background.opacity(0.85))
        .text_color(if on {
            theme.primary
        } else {
            theme.muted_foreground
        })
        .cursor_pointer()
        .occlude()
        .hover(|s| s.bg(theme.secondary).text_color(theme.primary))
        .on_click(cx.listener(move |v, _, _, cx| {
            let s = v.split();
            s.maximized = if on { None } else { Some(id) };
            if !on {
                s.set_collapsed(id, false);
            }
            cx.notify();
        }))
        .child(
            Icon::new(if on {
                IconName::Minimize2
            } else {
                IconName::Maximize2
            })
            .xsmall(),
        )
}

/// A collapsed pane: its name down a narrow strip; a click opens it.
fn strip<V: HasSplit>(
    id: PaneId,
    title: &'static str,
    theme: &gpui_kit::component::theme::Theme,
    cx: &mut Context<V>,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("strip-{id:?}")))
        .tooltip(crate::ui::tip(format!("Open {title}")))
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

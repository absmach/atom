//! The matrix: for each model, action and role, what the solver says a
//! caller holding exactly that role may do: always, never, or the
//! condition that decides it.

use crate::workspace::Workspace;
use gpui_kit::component::theme::ActiveTheme as _;
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_core::verify::{CellKind, Matrix, Verifier};
use neutron_z3::Z3;

pub struct MatrixView {
    workspace: Entity<Workspace>,
    matrix: Option<Matrix>,
    running: bool,
    error: Option<String>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl MatrixView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&workspace, |this, _, cx| this.run(cx))];
        let mut v = Self {
            workspace,
            matrix: None,
            running: false,
            error: None,
            _task: None,
            _subs: subs,
        };
        v.run(cx);
        v
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(schema) = self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.clone()) else {
            self.error = Some("The sources do not compile; see Source & model.".into());
            cx.notify();
            return;
        };
        self.running = true;
        let work = cx.background_spawn(async move { Verifier::new(&schema, &Z3::default()).matrix() });
        self._task = Some(cx.spawn(async move |this, cx| {
            let m = work.await;
            let _ = this.update(cx, |v, cx| {
                v.matrix = Some(m);
                v.running = false;
                v.error = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for MatrixView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let mut body = div()
            .id("matrix")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().text_color(theme.muted_foreground).child(
                "Each cell is decided by the solver over every possible record: always means a caller with exactly \
                 that role (and the roles it includes) is allowed on every record in their tenant, never on none; \
                 otherwise the condition that decides it.",
            ))
            .when(self.running, |d| d.child(div().text_sm().text_color(theme.warning).child("computing…")))
            .when_some(self.error.clone(), |d, e| d.child(div().text_color(theme.danger).child(e)));
        let Some(m) = &self.matrix else { return body };
        // Models in the order the solver listed them, then each target.
        let mut models: Vec<&str> = Vec::new();
        for c in &m.cells {
            if !models.contains(&c.model.as_str()) {
                models.push(&c.model);
            }
        }
        let col = px(150.);
        for model in models {
            let cells: Vec<_> = m.cells.iter().filter(|c| c.model == model).collect();
            let mut targets: Vec<&str> = Vec::new();
            for c in &cells {
                if !targets.contains(&c.target.as_str()) {
                    targets.push(&c.target);
                }
            }
            let header = div()
                .flex()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(div().w(px(140.)).flex_shrink_0())
                .children(m.roles.iter().map(|r| div().w(col).flex_shrink_0().px_2().child(r.clone())));
            let rows = targets.into_iter().map(|t| {
                div()
                    .flex()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(div().w(px(140.)).flex_shrink_0().py_1().font_family(mono.clone()).text_xs().child(t.to_string()))
                    .children(m.roles.iter().map(|r| {
                        let c = cells.iter().find(|c| c.target == t && &c.role == r);
                        let (text, color) = match c.map(|c| c.kind) {
                            Some(CellKind::Always) => ("always".to_string(), theme.success),
                            Some(CellKind::Never) => ("never".to_string(), theme.muted_foreground),
                            Some(CellKind::Conditional) => {
                                let raw = c.and_then(|c| c.condition.clone()).unwrap_or_default();
                                let ways = crate::condition::explain(&raw);
                                let said = ways.iter().map(|w| w.join(" and ")).collect::<Vec<_>>().join("; or ");
                                (format!("if {said}"), theme.warning)
                            }
                            Some(CellKind::Unknown) => ("unknown".to_string(), theme.danger),
                            None => (String::new(), theme.muted_foreground),
                        };
                        div()
                            .w(col)
                            .flex_shrink_0()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(color)
                            .when(c.is_some_and(|c| c.kind == CellKind::Conditional), |d| d.font_family(mono.clone()))
                            .child(text)
                    }))
            });
            body = body.child(
                div()
                    .id(SharedString::from(format!("m-{model}")))
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .overflow_x_scroll()
                    .child(div().mb_1().font_weight(FontWeight::BOLD).child(model.to_string()))
                    .child(header)
                    .children(rows),
            );
        }
        body
    }
}

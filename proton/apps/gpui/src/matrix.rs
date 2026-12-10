//! The matrix: for each model, action and role, what the solver says a
//! caller holding exactly that role may do: always, never, or only when a
//! condition holds. A cell shows the gist; clicked, the side panel says the
//! condition in words, as the ways that allow and what each needs.

use crate::condition;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    theme::{ActiveTheme as _, Theme},
    Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::verify::{Cell, CellKind, Matrix, Verifier};
use proton_z3::Z3;

/// A cell: its model, target and role.
type Key = (String, String, String);

pub struct MatrixView {
    workspace: Entity<Workspace>,
    matrix: Option<Matrix>,
    running: bool,
    error: Option<String>,
    selected: Option<Key>,
    /// Also list the field rows that only repeat their record's row.
    all_fields: bool,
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
            selected: None,
            all_fields: false,
            _task: None,
            _subs: subs,
        };
        v.run(cx);
        v
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(schema) = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.clone())
        else {
            self.error = Some("The sources do not compile; see Source & model.".into());
            cx.notify();
            return;
        };
        self.running = true;
        let work =
            cx.background_spawn(async move { Verifier::new(&schema, &Z3::default()).matrix() });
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

    fn cell(&self, model: &str, target: &str, role: &str) -> Option<&Cell> {
        self.matrix
            .as_ref()?
            .cells
            .iter()
            .find(|c| c.model == model && c.target == target && c.role == role)
    }

    /// A field row that says nothing its record's row does not: the same
    /// answer for every role.
    fn repeats_record(&self, m: &Matrix, model: &str, target: &str) -> bool {
        let Some((action, _)) = target.split_once(" .") else {
            return false;
        };
        m.roles.iter().all(|r| {
            let (a, b) = (self.cell(model, target, r), self.cell(model, action, r));
            a.map(|c| (c.kind, &c.condition)) == b.map(|c| (c.kind, &c.condition))
        })
    }

    fn table(&self, m: &Matrix, model: &str, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut targets: Vec<&str> = Vec::new();
        for c in m.cells.iter().filter(|c| c.model == model) {
            if !targets.contains(&c.target.as_str()) {
                targets.push(&c.target);
            }
        }
        let (records, fields): (Vec<&str>, Vec<&str>) =
            targets.into_iter().partition(|t| !t.contains(" ."));
        let shown: Vec<&str> = fields
            .iter()
            .copied()
            .filter(|t| self.all_fields || !self.repeats_record(m, model, t))
            .collect();
        let hidden = fields.len() - shown.len();
        let first = px(190.);
        let header = div()
            .flex()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().w(first).flex_shrink_0())
            .children(
                m.roles
                    .iter()
                    .map(|r| div().flex_1().min_w(px(110.)).px_2().child(r.clone())),
            );
        let row = |t: &str, this: &Self, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .w(first)
                        .flex_shrink_0()
                        .py_1()
                        .pr_2()
                        .text_sm()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(t.to_string()),
                )
                .children(m.roles.iter().map(|r| this.cell_view(model, t, r, cx)))
        };
        let mut d = div().flex().flex_col().child(header);
        for t in records {
            d = d.child(row(t, self, cx));
        }
        if !shown.is_empty() || hidden > 0 {
            d = d.child(
                div()
                    .mt_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if hidden > 0 {
                        format!("Fields ({hidden} more follow their record, not shown)")
                    } else {
                        "Fields".to_string()
                    }),
            );
        }
        for t in shown {
            d = d.child(row(t, self, cx));
        }
        d
    }

    fn cell_view(
        &self,
        model: &str,
        target: &str,
        role: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let c = self.cell(model, target, role);
        let key: Key = (model.to_string(), target.to_string(), role.to_string());
        let active = self.selected.as_ref() == Some(&key);
        let (text, color) = match c.map(|c| c.kind) {
            Some(CellKind::Always) => ("✓ yes".to_string(), theme.success),
            Some(CellKind::Never) => ("—".to_string(), theme.muted_foreground),
            Some(CellKind::Conditional) => (
                condition::summary(c.and_then(|c| c.condition.as_deref()).unwrap_or("")),
                theme.primary,
            ),
            Some(CellKind::Unknown) => ("? unknown".to_string(), theme.danger),
            None => (String::new(), theme.muted_foreground),
        };
        div()
            .id(SharedString::from(format!("{model}-{target}-{role}")))
            .flex_1()
            .min_w(px(110.))
            .px_2()
            .py_1()
            .text_xs()
            .text_color(color)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .rounded_sm()
            .cursor_pointer()
            .when(active, |d| d.bg(theme.secondary_active))
            .hover(|s| s.bg(theme.secondary))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(key.clone());
                cx.notify();
            }))
            .child(text)
    }

    /// The selected cell, said in words.
    fn detail(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let d = div().flex().flex_col().gap_2();
        let Some((model, target, role)) = &self.selected else {
            return d.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Click a cell to read who may do it, and when."),
            );
        };
        let Some(c) = self.cell(model, target, role) else {
            return d;
        };
        let what = match target.split_once(" .") {
            Some((a, f)) => format!("{a} the {f} of {} {model}", article(model)),
            None => format!("{target} {} {model}", article(model)),
        };
        let head = div()
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .child(format!("May {} {role} {what}?", article(role)));
        let d = d.child(head);
        match c.kind {
            CellKind::Always => d.child(answer(
                theme,
                theme.success,
                "Yes, always",
                format!("on every {model} of their tenant."),
            )),
            CellKind::Never => d.child(answer(
                theme,
                theme.muted_foreground,
                "No, never",
                "on no record: no rule allows it.".into(),
            )),
            CellKind::Unknown => d.child(answer(
                theme,
                theme.danger,
                "Unknown",
                "the solver could not decide.".into(),
            )),
            CellKind::Conditional => {
                let raw = c.condition.clone().unwrap_or_default();
                let ways = condition::explain(&raw);
                let intro = if ways.len() == 1 {
                    "Only when all of these hold:".to_string()
                } else {
                    format!("Only when one of these {} holds:", ways.len())
                };
                d.child(answer(theme, theme.primary, "Sometimes", intro))
                    .children(ways.into_iter().enumerate().map(|(i, clauses)| {
                        div()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_sm()
                            .when(
                                self.cell(model, target, role)
                                    .and_then(|c| c.condition.as_deref())
                                    .is_some_and(|r| condition::explain(r).len() > 1),
                                |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("way {}", i + 1)),
                                    )
                                },
                            )
                            .children(clauses.into_iter().map(|c| div().child(format!("• {c}"))))
                    }))
                    .child(
                        div()
                            .mt_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("As the solver wrote it"),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(theme.secondary)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(raw),
                    )
            }
        }
    }
}

fn article(word: &str) -> &'static str {
    if word.starts_with(|c: char| "aeiouAEIOU".contains(c)) {
        "an"
    } else {
        "a"
    }
}

fn answer(theme: &Theme, color: Hsla, verdict: &'static str, rest: String) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap_2()
        .child(
            div()
                .text_color(color)
                .font_weight(FontWeight::BOLD)
                .child(verdict),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(rest),
        )
}

impl Render for MatrixView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut body = div()
            .id("matrix")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().text_sm().text_color(theme.muted_foreground).child(
                        "What a caller holding exactly one role (and the roles it includes) may do in their tenant, \
                         decided by the solver over every possible record: ✓ yes on every record, — on none, \
                         or only when a condition holds. Click a cell to read it.",
                    ))
                    .child(
                        Button::new("all-fields")
                            .tooltip("Also list the fields whose answers are the same as their record's")
                            .ghost()
                            .small()
                            .label("All fields")
                            .selected(self.all_fields)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.all_fields = !this.all_fields;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.running, |d| d.child(div().text_sm().text_color(theme.warning).child("computing…")))
            .when_some(self.error.clone(), |d, e| d.child(div().text_color(theme.danger).child(e)));
        if let Some(m) = self.matrix.clone() {
            let mut models: Vec<&str> = Vec::new();
            for c in &m.cells {
                if !models.contains(&c.model.as_str()) {
                    models.push(&c.model);
                }
            }
            for model in models {
                body = body.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .mb_1()
                                .font_weight(FontWeight::BOLD)
                                .child(model.to_string()),
                        )
                        .child(self.table(&m, model, cx)),
                );
            }
        }
        let side = div()
            .id("matrix-detail")
            .w(relative(0.36))
            .min_w(px(360.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .border_l_1()
            .border_color(theme.border)
            .child(self.detail(cx));
        div().size_full().flex().child(body).child(side)
    }
}

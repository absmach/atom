//! Proofs: the built-in and declared properties, proved by Z3 on a
//! background thread whenever the project changes. A refuted check shows
//! its counterexample, replayed through the evaluator and Cedar.

use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme as _,
    Disableable as _, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::smt::Solver as _;
use proton_core::verify::{Finding, Status, Verifier};
use proton_z3::Z3;

pub enum ProofsEvent {
    /// Hand the agent a request to fix a check.
    Ask(String),
}

impl EventEmitter<ProofsEvent> for ProofsView {}

pub struct ProofsView {
    workspace: Entity<Workspace>,
    findings: Vec<Finding>,
    solver: String,
    error: Option<String>,
    running: bool,
    selected: Option<String>,
    filter: Option<Status>,
    /// Shows only the checks whose title, property or message holds this.
    search: Entity<InputState>,
    show_smt: bool,
    /// The project version the findings are for.
    proved: u64,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// Whether a check's title, id, property, group or message holds `query`.
fn found(query: &str, f: &Finding) -> bool {
    query.is_empty()
        || [&f.title, &f.id, &f.property, &f.group, &f.message]
            .iter()
            .any(|s| s.to_lowercase().contains(query))
}

fn rank(s: Status) -> u8 {
    match s {
        Status::Refuted => 0,
        Status::Unknown => 1,
        Status::Skipped => 2,
        Status::Proved => 3,
    }
}

fn label(s: Status) -> &'static str {
    match s {
        Status::Proved => "proved",
        Status::Refuted => "refuted",
        Status::Unknown => "unknown",
        Status::Skipped => "skipped",
    }
}

pub fn fix_request(f: &Finding) -> String {
    format!(
        "Proton {} \"{}\" ({}): {}. Call the proton `prove` tool to see the full counterexample, then fix the \
         Cedar policies in schema/ and prove again until it holds. Keep the properties in access.props.cedar as \
         they are; if the property itself is wrong, explain why instead of changing it.",
        if f.status == Status::Unknown { "could not decide" } else { "refuted" },
        f.title,
        f.id,
        f.message
    )
}

impl ProofsView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a check"));
        let subs = vec![
            cx.observe(&workspace, |this, _, cx| this.run(cx)),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let mut v = Self {
            workspace,
            findings: Vec::new(),
            solver: String::new(),
            error: None,
            running: false,
            selected: None,
            filter: None,
            search,
            show_smt: false,
            proved: 0,
            _task: None,
            _subs: subs,
        };
        v.run(cx);
        v
    }

    /// Whether it still proves, and the findings so far, refuted ones first.
    pub fn results(&self) -> (bool, &[Finding]) {
        (self.running, &self.findings)
    }

    /// Prove again, unless the findings are already for this version.
    fn run(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        if ws.version == self.proved && self.running {
            return;
        }
        let version = ws.version;
        let Some(p) = ws.project.as_ref() else { return };
        let Some(schema) = p.schema.clone() else {
            self.error = Some("The sources do not compile; see Design.".into());
            cx.notify();
            return;
        };
        let props = p.props.clone();
        self.running = true;
        self.proved = version;
        let work = cx.background_spawn(async move {
            let z3 = Z3::default();
            let v = Verifier::new(&schema, &z3);
            let mut f = v.builtins();
            f.extend(v.properties(&props));
            (z3.name(), f)
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (solver, findings) = work.await;
            let _ = this.update(cx, |v, cx| {
                v.running = false;
                v.error = None;
                v.solver = solver;
                v.findings = findings;
                v.findings.sort_by_key(|f| rank(f.status));
                if !v
                    .selected
                    .as_ref()
                    .is_some_and(|s| v.findings.iter().any(|f| &f.id == s))
                {
                    v.selected = v.findings.first().map(|f| f.id.clone());
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = |s: Status| self.findings.iter().filter(|f| f.status == s).count();
        let filters = [
            None,
            Some(Status::Refuted),
            Some(Status::Proved),
            Some(Status::Unknown),
            Some(Status::Skipped),
        ];
        let query = self.search.read(cx).value().trim().to_lowercase();
        div()
            .id("findings")
            .h_full()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().mb_2().child(ui::summary(
                "Proofs",
                "for every caller and record",
                &[
                    ("proved", count(Status::Proved), theme.success),
                    ("refuted", count(Status::Refuted), theme.danger),
                    ("unknown", count(Status::Unknown), theme.warning),
                ],
                cx,
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("prove")
                            .tooltip("Prove every property again now")
                            .outline()
                            .small()
                            .label(if self.running {
                                "Proving…"
                            } else {
                                "Prove again"
                            })
                            .disabled(self.running)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.proved = 0;
                                this.run(cx);
                            })),
                    )
                    .children(filters.map(|f| {
                        let text = match f {
                            None => format!("all {}", self.findings.len()),
                            Some(s) => format!("{} {}", label(s), count(s)),
                        };
                        Button::new(SharedString::from(text.clone()))
                            .tooltip("Show only the checks with this result")
                            .ghost()
                            .small()
                            .label(text)
                            .selected(self.filter == f)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter = f;
                                cx.notify();
                            }))
                    })),
            )
            .child(Input::new(&self.search).small())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.solver.clone()),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(theme.danger).child(e))
            })
            .children(
                self.findings
                    .iter()
                    .filter(|f| self.filter.is_none_or(|s| s == f.status) && found(&query, f))
                    .map(|f| {
                        let id = f.id.clone();
                        let color = status_color(f.status, &theme);
                        div()
                            .id(SharedString::from(format!("finding-{}", f.id)))
                            .p_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(self.selected.as_ref() == Some(&f.id), |d| {
                                d.bg(theme.secondary)
                            })
                            .hover(|s| s.bg(theme.secondary.opacity(0.6)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(id.clone());
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_start()
                                    .child(ui::pill(label(f.status), color).flex_shrink_0())
                                    .child(
                                        div().flex_1().min_w_0().text_sm().child(f.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{} · {} · {} ms",
                                        f.group, f.property, f.millis
                                    )),
                            )
                    }),
            )
    }

    fn detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(f) = self
            .findings
            .iter()
            .find(|f| Some(&f.id) == self.selected.as_ref())
        else {
            return div()
                .p_4()
                .text_color(theme.muted_foreground)
                .child(if self.running {
                    "Proving…"
                } else {
                    "Nothing to show."
                });
        };
        let failing = matches!(f.status, Status::Refuted | Status::Unknown);
        let request = fix_request(f);
        div()
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(ui::pill(label(f.status), status_color(f.status, &theme)))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child(f.title.clone()),
                    ),
            )
            .child(div().child(f.message.clone()))
            .child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(f.id.clone()),
            )
            .when(failing, |d| {
                d.child(
                    div().mt_2().flex().child(
                        Button::new("ask")
                            .tooltip("Hand this finding to the agent, with a brief on the project")
                            .primary()
                            .small()
                            .label("Ask the agent to fix this")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ProofsEvent::Ask(request.clone()))
                            })),
                    ),
                )
            })
            .when_some(f.counterexample.as_ref(), |d, c| {
                let r = &c.decoded.req;
                let roles = |rs: &std::collections::BTreeSet<String>| {
                    if rs.is_empty() {
                        "none".to_string()
                    } else {
                        rs.iter().cloned().collect::<Vec<_>>().join(", ")
                    }
                };
                let later = (c.decoded.req2.roles != r.roles)
                    .then(|| format!(" → later only {}", roles(&c.decoded.req2.roles)));
                d.child(ui::heading(if f.status == Status::Refuted {
                    "Counterexample"
                } else {
                    "Example"
                }))
                .child(div().text_sm().child(format!(
                    "Caller {} in tenant {} · {} · roles {}{}",
                    ui::ent(&r.caller),
                    r.tenant.map_or("none".into(), |t| t.to_string()),
                    if r.member { "member" } else { "not a member" },
                    roles(&r.roles),
                    later.unwrap_or_default()
                )))
                .child(ui::heading("Records"))
                .child(ui::world(&c.decoded.world, None, cx))
                .when_some(c.decoded.after.as_ref(), |d, after| {
                    d.child(ui::heading("After the write")).child(ui::world(
                        after,
                        Some(&c.decoded.world),
                        cx,
                    ))
                })
                .child(ui::heading("Replay"))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_sm()
                        .child(agree("evaluator", c.replay_agrees, &theme))
                        .child(agree("Cedar", c.cedar_agrees, &theme)),
                )
                .children(c.steps.iter().map(|s| {
                    div()
                        .mt_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .items_center()
                                .text_sm()
                                .child(div().child(s.label.clone()))
                                .child(div().text_sm().text_color(theme.muted_foreground).child(
                                    format!(
                                        "expected {}",
                                        if s.expected { "allow" } else { "deny" }
                                    ),
                                ))
                                .child(ui::yes_no(&theme, s.decision.allowed))
                                .when_some(s.cedar.as_ref(), |d, c| {
                                    d.child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child("Cedar"),
                                    )
                                    .child(ui::yes_no(&theme, c.allowed))
                                }),
                        )
                        .child(ui::trace(&s.decision.trace, cx))
                }))
            })
            .child(
                div().mt_3().child(
                    Button::new("smt")
                        .tooltip("The solver query behind this check")
                        .ghost()
                        .small()
                        .label(if self.show_smt {
                            "Hide SMT-LIB"
                        } else {
                            "Show SMT-LIB"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_smt = !this.show_smt;
                            cx.notify();
                        })),
                ),
            )
            .when(self.show_smt, |d| {
                d.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(theme.secondary)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(f.smt.clone()),
                )
            })
    }
}

fn agree(what: &str, ok: bool, theme: &gpui_kit::component::theme::Theme) -> Div {
    if ok {
        ui::pill(format!("{what} agrees with the solver"), theme.success)
    } else {
        ui::pill(format!("{what} disagrees: please report"), theme.danger)
    }
}

fn status_color(s: Status, theme: &gpui_kit::component::theme::Theme) -> Hsla {
    match s {
        Status::Proved => theme.success,
        Status::Refuted => theme.danger,
        Status::Unknown => theme.warning,
        Status::Skipped => theme.muted_foreground,
    }
}

impl Render for ProofsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .w(px(380.))
                    .flex_shrink_0()
                    .h_full()
                    .border_r_1()
                    .border_color(theme.border)
                    .child(self.list(cx)),
            )
            .child(
                div()
                    .id("finding")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .child(self.detail(cx)),
            )
    }
}

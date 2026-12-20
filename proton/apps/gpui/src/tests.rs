//! Tests: every case of access.tests.toml through Cedar, the evaluator and
//! the generated SQL on SQLite; each must agree with what it expects.

use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme as _,
    Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::sandbox::{ListCheck, Sandbox, SqlCase};
use proton_core::cases::{self, Case, CaseResult};
use proton_core::eval::World;
use proton_core::sql::Dialect;

pub enum TestsEvent {
    /// Open this request in Why?.
    Inspect(Case),
}

impl EventEmitter<TestsEvent> for TestsView {}

struct Run {
    results: Vec<CaseResult>,
    /// The `[[list]]` cases, by the evaluator.
    listed: Vec<cases::ListResult>,
    sql: Vec<SqlCase>,
    lists: Vec<ListCheck>,
    /// Why the SQL checks could not run; the cases still show.
    sql_error: Option<String>,
    world: World,
}

pub struct TestsView {
    workspace: Entity<Workspace>,
    run: Option<Result<Run, String>>,
    open: Option<usize>,
    /// Show only the cases that do not pass.
    failing_only: bool,
    /// Shows only the cases whose caller, model, action or reason holds this.
    search: Entity<InputState>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Run {
    /// Whether case `i` gives what it expects, in SQL too where that ran.
    fn ok(&self, i: usize) -> bool {
        let r = &self.results[i];
        r.passed
            && (self.sql_error.is_some()
                || self
                    .sql
                    .get(i)
                    .is_some_and(|s| s.sql_allowed == r.decision.allowed))
    }
}

impl TestsView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find a case: caller, model, action, field or why")
        });
        let subs = vec![
            cx.observe(&workspace, |this, _, cx| this.start(cx)),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let mut v = Self {
            workspace,
            run: None,
            open: None,
            failing_only: false,
            search,
            _task: None,
            _subs: subs,
        };
        v.start(cx);
        v
    }

    /// The cases and lists that do not give what they should.
    pub fn failing(&self) -> usize {
        let Some(Ok(run)) = &self.run else { return 0 };
        let cases = (0..run.results.len()).filter(|&i| !run.ok(i)).count();
        cases
            + run.listed.iter().filter(|l| !l.passed).count()
            + run.lists.iter().filter(|l| !l.passed).count()
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(p) = ws.project.as_ref() else { return };
        let (Some(schema), suite, root) = (p.schema.clone(), p.suite.clone(), ws.dir.clone())
        else {
            self.run = Some(Err("The sources do not compile; see Design.".into()));
            cx.notify();
            return;
        };
        let Some(suite) = suite else {
            // Problems in the file keep it from loading: show them.
            let problems: Vec<String> = p
                .diagnostics
                .iter()
                .filter(|d| d.file.as_deref() == Some("access.tests.toml"))
                .map(|d| {
                    format!(
                        "{} {}{}",
                        d.code,
                        d.message,
                        d.help
                            .as_ref()
                            .map(|h| format!(" ({h})"))
                            .unwrap_or_default()
                    )
                })
                .collect();
            self.run = Some(Err(if problems.is_empty() {
                "No access.tests.toml in this project.".into()
            } else {
                format!("access.tests.toml has problems:\n{}", problems.join("\n"))
            }));
            cx.notify();
            return;
        };
        let work = cx.background_spawn(async move {
            let results = cases::run(&schema, &suite);
            let listed = cases::run_lists(&schema, &suite);
            let checks = (|| {
                let (ddl, _) = proton_cli::migrations::tables_sql(&root, &schema, Dialect::Sqlite)?;
                let sb = Sandbox::with_tables(&ddl)?;
                sb.load(&schema, &suite)?;
                let mut lists = sb.lists(&schema, &suite)?;
                lists.extend(sb.list_cases(&schema, &suite)?);
                Ok::<_, anyhow::Error>((sb.run(&schema, &suite)?, lists))
            })()
            .map_err(|e| format!("{e:#}"));
            let (sql, lists, sql_error) = match checks {
                Ok((sql, lists)) => (sql, lists, None),
                Err(e) => (Vec::new(), Vec::new(), Some(e)),
            };
            Ok::<_, String>(Run {
                results,
                listed,
                sql,
                lists,
                sql_error,
                world: suite.world,
            })
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            let _ = this.update(cx, |v, cx| {
                v.run = Some(r);
                cx.notify();
            });
        }));
    }
}

impl Render for TestsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let body = div()
            .id("tests")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2();
        let run = match &self.run {
            None => return body.child(div().text_color(theme.muted_foreground).child("Running…")),
            Some(Err(e)) => return body.child(problem("The tests could not run", e, cx)),
            Some(Ok(r)) => r,
        };
        let ok_at = |i: usize| run.ok(i);
        let passed = (0..run.results.len()).filter(|&i| ok_at(i)).count();
        let lists_ok = run.lists.iter().filter(|l| l.passed).count();
        let col = |w: f32| div().w(px(w)).flex_shrink_0();
        // allow/deny, green where it is what it should be.
        let verdict = |allowed: bool, ok: bool| {
            col(64.).flex().child(ui::pill(
                if allowed { "allow" } else { "deny" },
                if ok { theme.success } else { theme.danger },
            ))
        };
        // Cases by model, in the order the file gives them.
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut order: Vec<usize> = (0..run.results.len())
            .filter(|&i| !self.failing_only || !ok_at(i))
            .filter(|&i| found(&query, &run.results[i].case))
            .collect();
        order.sort_by(|a, b| run.results[*a].case.model.cmp(&run.results[*b].case.model));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut model = String::new();
        for i in order {
            let r = &run.results[i];
            let c = &r.case;
            if c.model != model {
                model = c.model.clone();
                let (n, ok) = run
                    .results
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.case.model == model)
                    .fold((0, 0), |(n, ok), (j, _)| {
                        (n + 1, ok + usize::from(ok_at(j)))
                    });
                rows.push(
                    div()
                        .mt_3()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(div().font_weight(FontWeight::BOLD).child(model.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(if ok == n { theme.success } else { theme.danger })
                                .child(format!("{ok} of {n}")),
                        )
                        .into_any_element(),
                );
            }
            let s = run.sql.get(i);
            let ok = ok_at(i);
            let request = format!(
                "{}{}#{}",
                c.action.as_str(),
                c.field
                    .as_ref()
                    .map(|f| format!(" .{f}"))
                    .unwrap_or_default(),
                c.id
            );
            let case = c.clone();
            let open = self.open == Some(i);
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .when(!ok, |d| d.bg(theme.danger.opacity(0.08)))
                    .child(
                        div()
                            .id(("case", i))
                            .w_full()
                            .flex()
                            .items_center()
                            .px_1()
                            .py_1()
                            .text_sm()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.secondary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open = if this.open == Some(i) { None } else { Some(i) };
                                cx.notify();
                            }))
                            .child(
                                col(20.)
                                    .text_color(if ok { theme.success } else { theme.danger })
                                    .child(if ok { "✓" } else { "✗" }),
                            )
                            .child(
                                col(96.)
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(c.caller.clone()),
                            )
                            .child(col(200.).font_family(mono.clone()).text_xs().child(request))
                            .child(
                                col(64.)
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(if c.expect { "allow" } else { "deny" }),
                            )
                            .child(verdict(r.cedar.allowed, r.cedar.allowed == c.expect))
                            .child(verdict(r.decision.allowed, r.decision.allowed == c.expect))
                            .child(match s {
                                Some(s) => {
                                    verdict(s.sql_allowed, s.sql_allowed == r.decision.allowed)
                                }
                                None => col(64.).child("–"),
                            })
                            .child(
                                Button::new(("inspect", i))
                                    .tooltip("Open this request in Why?")
                                    .ghost()
                                    .small()
                                    .label("inspect")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(TestsEvent::Inspect(case.clone()))
                                    })),
                            ),
                    )
                    .when_some(c.why.clone(), |d, why| {
                        d.child(
                            div()
                                .pl(px(24.))
                                .pb_1()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(why),
                        )
                    })
                    .when(open, |d| {
                        d.child(
                            div()
                                .pl(px(20.))
                                .pr_2()
                                .pb_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(ui::trace(&r.decision.trace, cx))
                                .when(!r.cedar.reasons.is_empty(), |d| {
                                    d.child(div().text_sm().child(format!(
                                        "Cedar policies: {}",
                                        r.cedar.reasons.join(", ")
                                    )))
                                })
                                .when(!r.cedar.reached_cedar, |d| {
                                    d.child(
                                        div().text_sm().text_color(theme.muted_foreground).child(
                                            "the tenant or membership check denied before Cedar",
                                        ),
                                    )
                                })
                                .when_some(s, |d, s| d.child(ui::sql(&s.sql, true, cx))),
                        )
                    })
                    .into_any_element(),
            );
        }
        body.when_some(run.sql_error.as_ref(), |d, e| d.child(problem("The SQL checks could not run; the cases below are Cedar and the evaluator only", e, cx)))
            .child(ui::summary(
            "Tests",
            "each case through Cedar, the policy evaluator and the generated SQL on SQLite; each list as every caller",
            &[
                ("cases pass", passed, theme.success),
                ("fail", run.results.len() - passed, theme.danger),
                ("lists match", lists_ok, theme.success),
                ("differ", run.lists.len() - lists_ok, theme.danger),
            ],
            cx,
        ))
        .child(div().w(px(480.)).child(Input::new(&self.search).small()))
        .child(div().flex().items_center().px_1()
            .child(div().w(px(320.)).flex_shrink_0().flex().child(Button::new("failing-only").small().ghost().label("Failing only").selected(self.failing_only).tooltip("Show only the cases that do not pass").on_click(cx.listener(|this, _, _, cx| {
                this.failing_only = !this.failing_only;
                cx.notify();
            }))))
            .child(div().flex().text_sm().text_color(theme.muted_foreground)
                .child(col(64.).child("expected")).child(col(64.).child("Cedar")).child(col(64.).child("evaluator")).child(col(64.).child("SQL")).child(col(52.))))
        .children(rows)
        .when(self.failing_only && passed == run.results.len(), |d| d.child(div().text_sm().text_color(theme.success).child("Every case passes.")))
        .child(ui::heading("Lists"))
        .children(run.listed.iter().map(|r| {
            let c = &r.case;
            let mut expect = c.expect.clone();
            expect.sort();
            div()
                .flex()
                .flex_col()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .child(div().text_sm().text_color(if r.passed { theme.success } else { theme.danger }).child(format!(
                    "{} {} lists {}{} → {:?}{}",
                    if r.passed { "✓" } else { "✗" },
                    c.caller,
                    c.model,
                    c.search.as_ref().map_or(String::new(), |s| format!(" searching {s:?}")),
                    r.found,
                    if r.passed { String::new() } else { format!(", expected {expect:?}") }
                )))
                .when_some(c.why.clone(), |d, w| d.child(div().text_sm().text_color(theme.muted_foreground).child(w)))
        }))
        .child(div().text_sm().text_color(if lists_ok == run.lists.len() { theme.success } else { theme.danger }).child(format!(
            "{lists_ok} of {} lists match the evaluator: each caller lists exactly the records it may read, hidden fields NULL",
            run.lists.len()
        )))
        .children(run.lists.iter().filter(|l| !l.passed).map(|l| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .child(div().text_sm().text_color(theme.danger).child(format!(
                    "✗ {} as {} in tenant {}: expected {:?}, listed {:?}{}",
                    l.model,
                    l.caller,
                    l.tenant.map_or("none".into(), |t| t.to_string()),
                    l.expected,
                    l.listed,
                    if l.leaked.is_empty() { String::new() } else { format!("; hidden fields returned: {}", l.leaked.join(", ")) }
                )))
                .child(ui::sql(&l.sql, true, cx))
        }))
        .child(ui::heading("Fixtures"))
        .child(ui::world(&run.world, None, cx))
    }
}

/// Whether a case's caller, model, action, field, id or reason holds `query`.
fn found(query: &str, c: &Case) -> bool {
    let text = format!(
        "{} {} {} {} #{} {}",
        c.caller,
        c.model,
        c.action.as_str(),
        c.field.as_deref().unwrap_or(""),
        c.id,
        c.why.as_deref().unwrap_or("")
    );
    query.is_empty() || text.to_lowercase().contains(query)
}

/// A problem, said in its first line; what follows (SQL, causes) is detail.
fn problem(title: &str, e: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let (head, rest) = e.split_once('\n').unwrap_or((e, ""));
    div()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(theme.danger.opacity(0.5))
        .bg(theme.danger.opacity(0.08))
        .flex()
        .flex_col()
        .gap_2()
        .child(div().font_weight(FontWeight::BOLD).child(title.to_string()))
        .child(div().text_sm().child(head.to_string()))
        .when(!rest.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(rest.to_string()),
            )
        })
}

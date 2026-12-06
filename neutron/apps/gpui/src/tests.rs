//! Tests: every case of access.tests.toml through Cedar, the evaluator and
//! the generated SQL on SQLite; each must agree with what it expects.

use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    theme::ActiveTheme as _,
    Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_cli::sandbox::{ListCheck, Sandbox, SqlCase};
use neutron_core::cases::{self, Case, CaseResult};
use neutron_core::eval::World;
use neutron_core::sql::Dialect;

pub enum TestsEvent {
    /// Open this request in Inspect.
    Inspect(Case),
}

impl EventEmitter<TestsEvent> for TestsView {}

struct Run {
    results: Vec<CaseResult>,
    sql: Vec<SqlCase>,
    lists: Vec<ListCheck>,
    world: World,
}

pub struct TestsView {
    workspace: Entity<Workspace>,
    run: Option<Result<Run, String>>,
    open: Option<usize>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl TestsView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&workspace, |this, _, cx| this.start(cx))];
        let mut v = Self {
            workspace,
            run: None,
            open: None,
            _task: None,
            _subs: subs,
        };
        v.start(cx);
        v
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(p) = ws.project.as_ref() else { return };
        let (Some(schema), suite, root) = (p.schema.clone(), p.suite.clone(), ws.dir.clone()) else {
            self.run = Some(Err("The sources do not compile; see Source & model.".into()));
            cx.notify();
            return;
        };
        let Some(suite) = suite else {
            // Problems in the file keep it from loading: show them.
            let problems: Vec<String> = p
                .diagnostics
                .iter()
                .filter(|d| d.file.as_deref() == Some("access.tests.toml"))
                .map(|d| format!("{} {}{}", d.code, d.message, d.help.as_ref().map(|h| format!(" ({h})")).unwrap_or_default()))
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
            let (sql, lists) = (|| {
                let (ddl, _) = neutron_cli::migrations::tables_sql(&root, &schema, Dialect::Sqlite)?;
                let sb = Sandbox::with_tables(&ddl)?;
                sb.load(&schema, &suite)?;
                Ok::<_, anyhow::Error>((sb.run(&schema, &suite)?, sb.lists(&schema, &suite)?))
            })()
            .map_err(|e| format!("{e:#}"))?;
            Ok(Run { results, sql, lists, world: suite.world })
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
        let body = div().id("tests").size_full().overflow_y_scroll().p_3().flex().flex_col().gap_1();
        let run = match &self.run {
            None => return body.child(div().text_color(theme.muted_foreground).child("Running…")),
            Some(Err(e)) => return body.child(div().text_color(theme.danger).child(e.clone())),
            Some(Ok(r)) => r,
        };
        let passed = run
            .results
            .iter()
            .enumerate()
            .filter(|(i, r)| r.passed && run.sql.get(*i).is_some_and(|s| s.sql_allowed == r.decision.allowed))
            .count();
        let col = |w: f32| div().w(px(w)).flex_shrink_0();
        let verdict = |allowed: bool, ok: bool| {
            col(80.).text_color(if ok { theme.success } else { theme.danger }).child(if allowed { "allow" } else { "deny" })
        };
        body.child(div().flex().gap_3().items_baseline()
                .child(div().font_weight(FontWeight::BOLD).child("Cases"))
                .child(div().text_sm().text_color(if passed == run.results.len() { theme.success } else { theme.danger }).child(format!("{passed} of {} pass", run.results.len())))
                .child(div().text_xs().text_color(theme.muted_foreground).child("Cedar, the policy evaluator, and the generated SQL on SQLite")))
            .child(div().flex().text_xs().text_color(theme.muted_foreground)
                .child(col(24.)).child(col(110.).child("caller")).child(col(260.).child("request")).child(col(80.).child("expect"))
                .child(col(80.).child("Cedar")).child(col(80.).child("evaluator")).child(col(80.).child("SQL")))
            .children(run.results.iter().enumerate().map(|(i, r)| {
                let s = run.sql.get(i);
                let ok = r.passed && s.is_some_and(|s| s.sql_allowed == r.decision.allowed);
                let c = &r.case;
                let request = format!("{} {}{}#{}", c.action.as_str(), c.model, c.field.as_ref().map(|f| format!(".{f}")).unwrap_or_default(), c.id);
                let case = c.clone();
                let open = self.open == Some(i);
                div()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id(("case", i))
                            .flex()
                            .items_center()
                            .py_1()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.secondary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open = if this.open == Some(i) { None } else { Some(i) };
                                cx.notify();
                            }))
                            .child(col(24.).text_color(if ok { theme.success } else { theme.danger }).child(if ok { "✓" } else { "✗" }))
                            .child(col(110.).font_family(mono.clone()).text_xs().child(c.caller.clone()))
                            .child(col(260.).font_family(mono.clone()).text_xs().child(request))
                            .child(col(80.).child(if c.expect { "allow" } else { "deny" }))
                            .child(verdict(r.cedar.allowed, r.cedar.allowed == c.expect))
                            .child(verdict(r.decision.allowed, r.decision.allowed == c.expect))
                            .child(match s {
                                Some(s) => verdict(s.sql_allowed, s.sql_allowed == r.decision.allowed),
                                None => col(80.).child("–"),
                            })
                            .child(Button::new(("inspect", i)).tooltip("Open this request in Inspect").ghost().xsmall().label("inspect").on_click(cx.listener(
                                move |_, _, _, cx| cx.emit(TestsEvent::Inspect(case.clone())),
                            ))),
                    )
                    .when_some(c.why.clone(), |d, why| d.child(div().pl(px(24.)).text_xs().text_color(theme.muted_foreground).child(why)))
                    .when(open, |d| {
                        d.child(
                            div()
                                .pl(px(24.))
                                .pb_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(ui::trace(&r.decision.trace, cx))
                                .when(!r.cedar.reasons.is_empty(), |d| {
                                    d.child(div().text_xs().child(format!("Cedar policies: {}", r.cedar.reasons.join(", "))))
                                })
                                .when(!r.cedar.reached_cedar, |d| {
                                    d.child(div().text_xs().text_color(theme.muted_foreground).child("the tenant or membership check denied before Cedar"))
                                })
                                .when_some(s, |d, s| {
                                    d.child(div().p_2().rounded_md().bg(theme.secondary).font_family(mono.clone()).text_xs().child(s.sql.clone()))
                                }),
                        )
                    })
            }))
            .child(ui::heading("Lists"))
            .child(div().text_sm().text_color(if run.lists.iter().all(|l| l.passed) { theme.success } else { theme.danger }).child(format!(
                "{} of {} lists match the evaluator: each caller lists exactly the records it may read, hidden fields NULL",
                run.lists.iter().filter(|l| l.passed).count(),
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
                    .child(div().p_2().rounded_md().bg(theme.secondary).font_family(mono.clone()).text_xs().child(l.sql.clone()))
            }))
            .child(ui::heading("Fixtures"))
            .child(ui::world(&run.world, None, cx))
    }
}

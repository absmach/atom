//! The window: a header with the views, grouped as input (Source & model),
//! generated output (Cedar, SQL) and checks (proofs, matrix, tests).

use crate::agent::{AgentEvent, AgentPane};
use crate::agent_context;
use crate::database::DatabaseEvent;
use crate::db_dialog::DatabaseDialog;
use crate::graph::{GraphEvent, GraphView};
use crate::inspect::InspectView;
use crate::matrix::MatrixView;
use crate::proofs::{ProofsEvent, ProofsView};
use crate::run::RunView;
use crate::source::SourceView;
use crate::split::{HasSplit, PaneId, Split};
use crate::sql::{SqlEvent, SqlView};
use crate::tests::{TestsEvent, TestsView};
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState},
    theme::ActiveTheme as _,
    Icon, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Design,
    Cedar,
    Sql,
    Proofs,
    Matrix,
    Tests,
    Inspect,
    Run,
}

const GROUPS: [(&str, &[(Tab, &str)]); 4] = [
    ("", &[(Tab::Design, "Source & model")]),
    ("GENERATED", &[(Tab::Cedar, "Cedar"), (Tab::Sql, "SQL")]),
    (
        "CHECKS",
        &[
            (Tab::Proofs, "Proofs"),
            (Tab::Matrix, "Matrix"),
            (Tab::Tests, "Tests"),
            (Tab::Inspect, "Inspect"),
        ],
    ),
    ("APP", &[(Tab::Run, "Run")]),
];

pub struct Studio {
    workspace: Entity<Workspace>,
    tab: Tab,
    source: Entity<SourceView>,
    graph: Entity<GraphView>,
    cedar: Entity<EditorState>,
    sql: Entity<SqlView>,
    proofs: Entity<ProofsView>,
    matrix: Entity<MatrixView>,
    tests: Entity<TestsView>,
    inspect: Entity<InspectView>,
    run: Entity<RunView>,
    agent: Entity<AgentPane>,
    database: Entity<DatabaseDialog>,
    split: Split,
    _subs: Vec<Subscription>,
}

impl Studio {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = cx.new(|cx| SourceView::new(workspace.clone(), window, cx));
        let graph = cx.new(|cx| GraphView::new(workspace.clone(), window, cx));
        let cedar = cx.new(|cx| {
            let mut e = EditorState::new(window, cx).soft_wrap(false);
            crate::syntax::install(&mut e, "cedar", cx);
            e
        });
        let sql = cx.new(|cx| SqlView::new(workspace.clone(), window, cx));
        let proofs = cx.new(|cx| ProofsView::new(workspace.clone(), window, cx));
        let matrix = cx.new(|cx| MatrixView::new(workspace.clone(), cx));
        let tests = cx.new(|cx| TestsView::new(workspace.clone(), window, cx));
        let inspect = cx.new(|cx| InspectView::new(workspace.clone(), window, cx));
        let run = cx.new(|cx| RunView::new(workspace.clone(), cx));
        let agent = cx.new(|cx| AgentPane::new(workspace.clone(), window, cx));
        let subs = vec![
            cx.subscribe_in(&agent, window, |this, _, ev: &AgentEvent, window, cx| {
                match *ev {
                    AgentEvent::Fold => this.split.set_collapsed(PaneId::Agent, true),
                    AgentEvent::Running(on) => {
                        this.source.update(cx, |s, cx| s.set_locked(on, window, cx))
                    }
                }
                cx.notify();
            }),
            cx.subscribe_in(&tests, window, |this, _, ev: &TestsEvent, window, cx| {
                let TestsEvent::Inspect(case) = ev;
                this.tab = Tab::Inspect;
                this.inspect.update(cx, |v, cx| v.show(case, window, cx));
                cx.notify();
            }),
            cx.subscribe_in(&proofs, window, |this, _, ev: &ProofsEvent, window, cx| {
                let ProofsEvent::Ask(task) = ev;
                this.ask_agent(task, window, cx);
            }),
            cx.subscribe_in(&sql, window, |this, _, ev: &SqlEvent, window, cx| {
                let SqlEvent::Ask(task) = ev;
                this.ask_agent(task, window, cx);
            }),
            cx.subscribe_in(
                &sql.read(cx).database.clone(),
                window,
                |this, _, ev: &DatabaseEvent, window, cx| match ev {
                    DatabaseEvent::Ask(task) => this.ask_agent(task, window, cx),
                    DatabaseEvent::Setup => DatabaseDialog::open(this.database.clone(), window, cx),
                },
            ),
            cx.observe(&sql.read(cx).database.clone(), |_, _, cx| cx.notify()),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                this.update_cedar(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&graph, window, |this, _, ev: &GraphEvent, window, cx| {
                let GraphEvent::Select(name) = ev;
                this.source.update(cx, |s, cx| s.reveal(name, window, cx));
            }),
        ];
        let database = {
            let db = sql.read(cx).database.clone();
            cx.new(|cx| DatabaseDialog::new(db, window, cx))
        };
        let mut s = Self {
            database,
            workspace,
            tab: Tab::Design,
            source,
            graph,
            cedar,
            sql,
            proofs,
            matrix,
            tests,
            inspect,
            run,
            agent,
            split: Split::default(),
            _subs: subs,
        };
        s.update_cedar(window, cx);
        s
    }

    /// Hand the agent a task, after a brief on the project as it stands:
    /// its files, data model, access rules and the database in use.
    fn ask_agent(&mut self, task: &str, window: &mut Window, cx: &mut Context<Self>) {
        let database = self.sql.read(cx).database.read(cx).described();
        let ws = self.workspace.read(cx);
        let text = agent_context::request(
            &agent_context::brief(&ws.dir, ws.project.as_ref(), database.as_deref()),
            task,
        );
        self.split.set_collapsed(PaneId::Agent, false);
        self.agent.update(cx, |a, cx| a.ask(&text, window, cx));
        cx.notify();
    }

    /// The effective Cedar: the generated schema and the policy set.
    fn update_cedar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.as_ref()) {
            Some(s) => format!(
                "// Effective Cedar schema: the project's, with the generated actions,\n// roles and tenant references.\n\n{}\n\n// Policies\n\n{}",
                s.cedar.schema,
                s.cedar.policies
            ),
            None => "// The project does not compile; see Source & model.".into(),
        };
        self.cedar.update(cx, |e, cx| e.set_value(text, window, cx));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.tab == Tab::Design
            && !self.split.is_collapsed(PaneId::Graph)
            && key.key == "escape"
            && !key.modifiers.modified()
            && self
                .graph
                .update(cx, |graph, cx| graph.dismiss_card(window, cx))
        {
            cx.stop_propagation();
        }
    }

    /// A corner button folding or opening the outer pane on that side.
    fn corner(&self, id: Option<PaneId>, left: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div().w(px(26.)).flex_shrink_0().when_some(id, |d, id| {
            let folded = self.split.is_collapsed(id);
            let icon = match (left, folded) {
                (true, false) => IconName::PanelLeftClose,
                (true, true) => IconName::PanelLeftOpen,
                (false, false) => IconName::PanelRightClose,
                (false, true) => IconName::PanelRightOpen,
            };
            d.child(
                div()
                    .id(if left { "fold-left" } else { "fold-right" })
                    .tooltip(crate::ui::tip(match (left, folded) {
                        (true, false) => "Fold the left panel",
                        (true, true) => "Open the left panel",
                        (false, false) => "Fold the right panel",
                        (false, true) => "Open the right panel",
                    }))
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.secondary).text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.split.set_collapsed(id, !folded);
                        cx.notify();
                    }))
                    .child(Icon::new(icon).small()),
            )
        })
    }

    /// A view's tab: the open one in the accent colour, underlined.
    fn tab_button(
        &self,
        tab: Tab,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.tab == tab;
        div()
            .id(label)
            .px_3()
            .py_1()
            .rounded_t_md()
            .border_b_2()
            .text_sm()
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.border_color(theme.primary)
                        .bg(theme.secondary)
                        .text_color(theme.primary)
                        .font_weight(FontWeight::SEMIBOLD)
                } else {
                    d.border_color(theme.transparent)
                        .text_color(theme.muted_foreground)
                        .hover(|s| {
                            s.text_color(theme.foreground)
                                .bg(theme.secondary.opacity(0.5))
                        })
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
            .child(label)
    }

    /// The database in use, or none: a click opens the Database dialog.
    fn database_chip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let described = self.sql.read(cx).database.read(cx).described();
        let dialog = self.database.clone();
        div()
            .id("database-chip")
            .tooltip(crate::ui::tip("Set up, reset or change the database"))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .cursor_pointer()
            .hover(|s| s.border_color(theme.primary))
            .on_click(move |_, window, cx| DatabaseDialog::open(dialog.clone(), window, cx))
            .child(
                div()
                    .text_color(if described.is_some() {
                        theme.success
                    } else {
                        theme.muted_foreground
                    })
                    .child("●"),
            )
            .child(described.unwrap_or_else(|| "No database".into()))
    }

    fn header(
        &self,
        edges: (Option<PaneId>, Option<PaneId>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ws = self.workspace.read(cx);
        let status = match &ws.project {
            _ if ws.is_empty() => div().child("no app yet").into_any_element(),
            Some(p) if p.diagnostics.is_empty() => div()
                .text_color(theme.success)
                .child("● compiles")
                .into_any_element(),
            Some(p) => div()
                .text_color(theme.danger)
                .child(format!("{} problem(s)", p.diagnostics.len()))
                .into_any_element(),
            None => div().into_any_element(),
        };
        let root = ws.dir.display().to_string();
        let short: String = root
            .rsplit('/')
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("/");
        let mut nav = div().flex().items_center().gap_1();
        for (group, tabs) in GROUPS {
            if !group.is_empty() {
                nav = nav.child(
                    div()
                        .ml_3()
                        .pl_3()
                        .border_l_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(group),
                );
            }
            for (tab, label) in tabs.iter().copied() {
                nav = nav.child(self.tab_button(tab, label, cx));
            }
        }
        div()
            .flex()
            .items_center()
            .gap_4()
            .px_1()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(self.corner(edges.0, true, cx))
            .child(div().font_weight(FontWeight::BOLD).child("◉ Proton Studio"))
            .child(nav)
            .child(div().flex_1())
            .child(self.database_chip(cx))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .text_sm()
                    .child(status)
                    .child(div().text_color(theme.muted_foreground).child(short)),
            )
            .child(
                Button::new("theme")
                    .tooltip(if theme.is_dark() {
                        "Switch to the light theme"
                    } else {
                        "Switch to the dark theme"
                    })
                    .ghost()
                    .small()
                    .icon(if theme.is_dark() {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .on_click(|_, window, cx| crate::theme::toggle(window, cx)),
            )
            .child(self.corner(edges.1, false, cx))
    }
}

impl HasSplit for Studio {
    fn split(&mut self) -> &mut Split {
        &mut self.split
    }
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let main = |label: &'static str, el: AnyElement| (PaneId::Main, label, el);
        let mut panes = match self.tab {
            Tab::Design => vec![
                (
                    PaneId::Source,
                    "Source",
                    self.source.clone().into_any_element(),
                ),
                (
                    PaneId::Graph,
                    "Model",
                    self.graph.clone().into_any_element(),
                ),
            ],
            Tab::Cedar => vec![main(
                "Cedar",
                div()
                    .size_full()
                    .p_2()
                    .child(Editor::new(&self.cedar).h_full())
                    .into_any_element(),
            )],
            Tab::Sql => vec![main("SQL", self.sql.clone().into_any_element())],
            Tab::Proofs => vec![main("Proofs", self.proofs.clone().into_any_element())],
            Tab::Matrix => vec![main("Matrix", self.matrix.clone().into_any_element())],
            Tab::Tests => vec![main("Tests", self.tests.clone().into_any_element())],
            Tab::Inspect => vec![main("Inspect", self.inspect.clone().into_any_element())],
            Tab::Run => vec![main("Run", self.run.clone().into_any_element())],
        };
        // With no app there is nothing to show but the agent that starts one.
        if self.workspace.read(cx).is_empty() {
            panes.clear();
        }
        panes.push((
            PaneId::Agent,
            "Agent",
            self.agent.clone().into_any_element(),
        ));
        let ids: Vec<PaneId> = panes.iter().map(|p| p.0).collect();
        let edges = self.split.edges(&ids);
        div()
            // The source editor can hold focus after the graph reveals a declaration.
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.header(edges, cx))
            .child(div().flex_1().min_h_0().child(self.split.render(panes, cx)))
    }
}

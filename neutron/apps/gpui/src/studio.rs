//! The window: a header with the views, grouped as input (Source & model),
//! generated output (Cedar, SQL) and checks (proofs, matrix, tests).

use crate::agent::{AgentEvent, AgentPane};
use crate::graph::{GraphEvent, GraphView};
use crate::source::SourceView;
use crate::sql::SqlView;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState},
    resizable::{h_resizable, resizable_panel},
    theme::ActiveTheme as _,
    Selectable as _, Sizable as _,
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
}

const GROUPS: [(&str, &[(Tab, &str)]); 3] = [
    ("", &[(Tab::Design, "Source & model")]),
    ("GENERATED", &[(Tab::Cedar, "Cedar"), (Tab::Sql, "SQL")]),
    (
        "CHECKS",
        &[(Tab::Proofs, "Proofs"), (Tab::Matrix, "Matrix"), (Tab::Tests, "Tests & explain")],
    ),
];

/// How the agent pane shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AgentView {
    Hidden,
    Strip,
    Open,
}

pub struct Studio {
    workspace: Entity<Workspace>,
    tab: Tab,
    source: Entity<SourceView>,
    graph: Entity<GraphView>,
    cedar: Entity<EditorState>,
    sql: Entity<SqlView>,
    agent: Entity<AgentPane>,
    agent_view: AgentView,
    _subs: Vec<Subscription>,
}

impl Studio {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = cx.new(|cx| SourceView::new(workspace.clone(), window, cx));
        let graph = cx.new(|cx| GraphView::new(workspace.clone(), cx));
        let cedar = cx.new(|cx| EditorState::new(window, cx).soft_wrap(false));
        let sql = cx.new(|cx| SqlView::new(workspace.clone(), window, cx));
        let agent = cx.new(|cx| AgentPane::new(workspace.clone(), window, cx));
        let subs = vec![
            cx.subscribe(&agent, |this, _, ev: &AgentEvent, cx| {
                this.agent_view = match ev {
                    AgentEvent::Close => AgentView::Hidden,
                    AgentEvent::Collapse => AgentView::Strip,
                };
                cx.notify();
            }),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                this.update_cedar(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&graph, window, |this, _, ev: &GraphEvent, window, cx| {
                let GraphEvent::Select(name) = ev;
                this.source.update(cx, |s, cx| s.reveal(name, window, cx));
            }),
        ];
        let mut s = Self {
            workspace,
            tab: Tab::Design,
            source,
            graph,
            cedar,
            sql,
            agent,
            agent_view: AgentView::Open,
            _subs: subs,
        };
        s.update_cedar(window, cx);
        s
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

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ws = self.workspace.read(cx);
        let status = match &ws.project {
            Some(p) if p.diagnostics.is_empty() => {
                div().text_color(theme.success).child("● compiles").into_any_element()
            }
            Some(p) => div()
                .text_color(theme.danger)
                .child(format!("{} problem(s)", p.diagnostics.len()))
                .into_any_element(),
            None => div().into_any_element(),
        };
        let root = ws.dir.display().to_string();
        let short: String = root.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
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
                nav = nav.child(
                    Button::new(label)
                        .ghost()
                        .label(label)
                        .selected(self.tab == tab)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.tab = tab;
                            cx.notify();
                        })),
                );
            }
        }
        div()
            .flex()
            .items_center()
            .gap_4()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(div().font_weight(FontWeight::BOLD).child("◉ Neutron Studio"))
            .child(nav)
            .child(div().flex_1())
            .when(self.agent_view == AgentView::Hidden, |d| {
                d.child(Button::new("agent").ghost().small().label("Agent").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.agent_view = AgentView::Open;
                        cx.notify();
                    },
                )))
            })
            .child(div().flex().gap_3().text_sm().child(status).child(
                div().text_color(theme.muted_foreground).child(short),
            ))
    }
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = match self.tab {
            Tab::Design => h_resizable("design")
                .child(resizable_panel().size(px(620.)).child(self.source.clone()))
                .child(resizable_panel().child(self.graph.clone()))
                .into_any_element(),
            Tab::Cedar => div()
                .size_full()
                .p_2()
                .child(Editor::new(&self.cedar).h_full())
                .into_any_element(),
            Tab::Sql => self.sql.clone().into_any_element(),
            _ => div()
                .p_4()
                .text_color(theme.muted_foreground)
                .child("Not ported to the native app yet.")
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(match self.agent_view {
                AgentView::Open => h_resizable("main")
                    .child(resizable_panel().child(body))
                    .child(resizable_panel().size(px(520.)).child(self.agent.clone()))
                    .into_any_element(),
                AgentView::Strip => div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().min_w_0().child(body))
                    .child(
                        div()
                            .w(px(34.))
                            .h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .py_2()
                            .border_l_1()
                            .border_color(theme.border)
                            .bg(theme.sidebar)
                            .child(Button::new("expand").ghost().small().label("«").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.agent_view = AgentView::Open;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if self.agent.read(cx).running() { "●" } else { "○" }),
                            ),
                    )
                    .into_any_element(),
                AgentView::Hidden => body,
            }))
    }
}

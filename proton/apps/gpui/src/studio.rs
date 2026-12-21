//! The window: a header with the five tabs (Design, Data, Access, UI, Run),
//! the views inside Design and Access, and the agent beside them.

use crate::agent::{AgentEvent, AgentPane};
use crate::agent_context;
use crate::build::{BuildEvent, BuildView};
use crate::database::DatabaseEvent;
use crate::db_dialog::DatabaseDialog;
use crate::explorer::{ExplorerEvent, ExplorerView};
use crate::graph::{GraphEvent, GraphView};
use crate::inspect::InspectView;
use crate::matrix::MatrixView;
use crate::next::{Facts, Place, Tone};
use crate::proofs::{ProofsEvent, ProofsView};
use crate::run::{RunEvent, RunView};
use crate::screens::ScreensView;
use crate::source::SourceView;
use crate::split::{HasSplit, PaneId, Split};
use crate::sql::{SqlEvent, SqlView};
use crate::tests::{TestsEvent, TestsView};
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState},
    theme::{ActiveTheme as _, Theme},
    Icon, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::schema::Runtime;
use proton_core::sql::Dialect;
use proton_core::verify::Status;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Design,
    Data,
    Access,
    Ui,
    Run,
}

/// The steps to the app's own UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiView {
    Screens,
    Look,
    Build,
}

/// What Design shows beside the source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DesignView {
    Model,
    Cedar,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccessView {
    Who,
    Proofs,
    Tests,
    Why,
}

const TABS: [(Tab, &str, &str); 5] = [
    (
        Tab::Design,
        "Design",
        "What the app keeps: its schema and model",
    ),
    (
        Tab::Data,
        "Data",
        "Look around in the database, add rows, keep migrations and seeds",
    ),
    (
        Tab::Access,
        "Access",
        "Who may do what, and the checks on it",
    ),
    (Tab::Ui, "UI", "Plan the app's own UI, and have it built"),
    (Tab::Run, "Run", "Start the app and sign in to it"),
];

const DESIGN_VIEWS: [(DesignView, &str, &str); 2] = [
    (DesignView::Model, "Model", "The models and how they relate"),
    (
        DesignView::Cedar,
        "Generated Cedar",
        "The whole schema and policies, with what Proton adds to yours",
    ),
];

const ACCESS_VIEWS: [(AccessView, &str, &str); 4] = [
    (
        AccessView::Who,
        "Who may do what",
        "What each role may do, for every possible record",
    ),
    (
        AccessView::Proofs,
        "Proofs",
        "Properties checked for every caller and record",
    ),
    (AccessView::Tests, "Tests", "The cases of access.tests.toml"),
    (
        AccessView::Why,
        "Why?",
        "Pick a person and a record, and see which rules decide",
    ),
];

const UI_VIEWS: [(UiView, &str, &str); 3] = [
    (
        UiView::Screens,
        "1. Screens",
        "Which screens the app needs, and for whom",
    ),
    (
        UiView::Look,
        "2. Look",
        "How it should look, and what it is built with",
    ),
    (
        UiView::Build,
        "3. Build",
        "Have the agent build it, and check it in a browser",
    ),
];

/// There when the person skipped the app's own UI in this project.
const UI_SKIPPED: &str = ".proton/ui-skipped";

pub struct Studio {
    focus: FocusHandle,
    workspace: Entity<Workspace>,
    tab: Tab,
    design: DesignView,
    access: AccessView,
    ui: UiView,
    source: Entity<SourceView>,
    graph: Entity<GraphView>,
    cedar: Entity<EditorState>,
    sql: Entity<SqlView>,
    explorer: Entity<ExplorerView>,
    proofs: Entity<ProofsView>,
    matrix: Entity<MatrixView>,
    tests: Entity<TestsView>,
    inspect: Entity<InspectView>,
    run: Entity<RunView>,
    screens: Entity<ScreensView>,
    build: Entity<BuildView>,
    agent: Entity<AgentPane>,
    /// The window the agents are in, when they are not beside the project.
    popped: Option<AnyWindowHandle>,
    /// Studio's own window, where the agents go back to.
    home: AnyWindowHandle,
    database: Entity<DatabaseDialog>,
    split: Split,
    /// The project is among the recent ones.
    remembered: bool,
    /// What to do next leaves the UI out.
    skip_ui: bool,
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
        let explorer = cx.new(|cx| ExplorerView::new(workspace.clone(), sql.clone(), window, cx));
        let proofs = cx.new(|cx| ProofsView::new(workspace.clone(), window, cx));
        let matrix = cx.new(|cx| MatrixView::new(workspace.clone(), cx));
        let tests = cx.new(|cx| TestsView::new(workspace.clone(), window, cx));
        let inspect = cx.new(|cx| InspectView::new(workspace.clone(), window, cx));
        let run = cx.new(|cx| RunView::new(workspace.clone(), cx));
        let screens = cx.new(|cx| ScreensView::new(workspace.clone(), matrix.clone(), window, cx));
        let build = cx.new(|cx| BuildView::new(workspace.clone(), matrix.clone(), window, cx));
        let agent = cx.new(|cx| AgentPane::new(workspace.clone(), window, cx));
        let subs = vec![
            // The agents' own window goes with the project's.
            cx.on_release(|this, cx| {
                if let Some(w) = this.popped.take() {
                    let _ = w.update(cx, |_, w, _| w.remove_window());
                }
            }),
            cx.subscribe_in(&agent, window, |this, _, ev: &AgentEvent, window, cx| {
                match *ev {
                    AgentEvent::Fold => this.split.set_collapsed(PaneId::Agent, true),
                    AgentEvent::PopOut(out) => this.pop_out(out, window, cx),
                    AgentEvent::Working(on) => this.build.update(cx, |b, cx| b.set_busy(on, cx)),
                    AgentEvent::Running(on) => {
                        this.source.update(cx, |s, cx| s.set_locked(on, window, cx))
                    }
                }
                cx.notify();
            }),
            cx.subscribe_in(&tests, window, |this, _, ev: &TestsEvent, window, cx| {
                let TestsEvent::Inspect(case) = ev;
                this.tab = Tab::Access;
                this.access = AccessView::Why;
                this.inspect.update(cx, |v, cx| v.show(case, window, cx));
                cx.notify();
            }),
            cx.subscribe_in(&proofs, window, |this, _, ev: &ProofsEvent, window, cx| {
                let ProofsEvent::Ask(task) = ev;
                this.ask_agent(task, window, cx);
            }),
            cx.subscribe_in(&sql, window, |this, _, ev: &SqlEvent, window, cx| {
                if let SqlEvent::Ask(task) = ev {
                    this.ask_agent(task, window, cx);
                }
            }),
            cx.observe(&explorer, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &explorer,
                window,
                |this, _, ev: &ExplorerEvent, window, cx| match ev {
                    ExplorerEvent::Ask(task) => this.ask_agent(task, window, cx),
                    ExplorerEvent::Settings => {
                        DatabaseDialog::open(this.database.clone(), window, cx)
                    }
                },
            ),
            cx.subscribe_in(
                &sql.read(cx).database.clone(),
                window,
                |this, _, ev: &DatabaseEvent, window, cx| match ev {
                    DatabaseEvent::Ask(task) => this.ask_agent(task, window, cx),
                    DatabaseEvent::Reset => this.run.update(cx, |v, _| v.reset()),
                },
            ),
            cx.subscribe(&run, |this, _, ev: &RunEvent, cx| {
                let RunEvent::Up(up) = *ev;
                let db = this.sql.read(cx).database.clone();
                db.update(cx, |d, cx| d.set_running(up, cx));
            }),
            cx.observe(&sql, |_, _, cx| cx.notify()),
            cx.observe(&proofs, |_, _, cx| cx.notify()),
            cx.observe(&tests, |_, _, cx| cx.notify()),
            cx.observe(&run, |_, _, cx| cx.notify()),
            cx.observe(&screens, |_, _, cx| cx.notify()),
            cx.observe(&build, |_, _, cx| cx.notify()),
            cx.subscribe_in(&build, window, |this, _, ev: &BuildEvent, window, cx| {
                let BuildEvent::Ask(task) = ev;
                this.ask_agent(task, window, cx);
            }),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                this.update_cedar(window, cx);
                this.remember(cx);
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
        let skip_ui = workspace.read(cx).dir.join(UI_SKIPPED).exists();
        // Once there are tables, the data is where the time goes.
        let tab = match sql.read(cx).migrated().0 {
            true if !workspace.read(cx).is_empty() => Tab::Data,
            _ => Tab::Design,
        };
        let mut s = Self {
            focus: cx.focus_handle(),
            database,
            workspace,
            tab,
            design: DesignView::Model,
            access: AccessView::Who,
            ui: UiView::Screens,
            source,
            graph,
            cedar,
            sql,
            explorer,
            proofs,
            matrix,
            tests,
            inspect,
            run,
            screens,
            build,
            agent,
            popped: None,
            home: window.window_handle(),
            split: Split::default(),
            remembered: false,
            skip_ui,
            _subs: subs,
        };
        s.update_cedar(window, cx);
        s.remember(cx);
        if window.focused(cx).is_none() {
            s.focus.focus(window, cx);
        }
        s
    }

    /// Count the project as a recent one, once there is an app in it.
    fn remember(&mut self, cx: &App) {
        let ws = self.workspace.read(cx);
        if !self.remembered && !ws.is_empty() {
            crate::projects::remember(&ws.dir);
            self.remembered = true;
        }
    }

    /// Move the agents into a window of their own, or back beside the
    /// project. Closing that window brings them back too.
    fn pop_out(&mut self, out: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !out {
            if let Some(w) = self.popped.take() {
                let _ = w.update(cx, |_, w, _| w.remove_window());
            }
            self.agent.update(cx, |a, cx| {
                a.popped = false;
                a.move_to(window, cx);
            });
            self.split.set_collapsed(PaneId::Agent, false);
            window.activate_window();
            return;
        }
        if self.popped.is_some() {
            return;
        }
        let title = format!("Agent · {}", self.workspace.read(cx).dir.display());
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(820.)), cx)),
            app_id: Some("proton-studio".into()),
            ..Default::default()
        };
        let (agent, studio) = (self.agent.clone(), cx.entity().downgrade());
        let opened = gpui_kit::open_window(options, cx, |w, cx| {
            agent.update(cx, |a, cx| a.move_to(w, cx));
            cx.new(|cx| AgentWindow::new(agent, studio, cx))
        });
        match opened {
            Ok((w, _)) => {
                self.popped = Some(w);
                self.agent.update(cx, |a, _| a.popped = true);
            }
            Err(e) => {
                use gpui_kit::component::{notification::Notification, WindowExt as _};
                window.push_notification(Notification::error(format!("{e:#}")), cx)
            }
        }
    }

    /// The agents' window closed: show them beside the project again.
    fn popped_closed(&mut self, cx: &mut Context<Self>) {
        self.popped = None;
        let agent = self.agent.clone();
        let _ = self.home.update(cx, |_, w, cx| {
            agent.update(cx, |a, cx| {
                a.popped = false;
                a.move_to(w, cx);
            })
        });
        self.split.set_collapsed(PaneId::Agent, false);
        cx.notify();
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
        // In the window the agents are shown in, so a new terminal is
        // focused and followed there.
        let agent = self.agent.clone();
        let asked = self.popped.and_then(|w| {
            w.update(cx, |_, w, cx| {
                w.activate_window();
                agent.update(cx, |a, cx| a.ask(&text, w, cx));
            })
            .ok()
        });
        if asked.is_none() {
            self.split.set_collapsed(PaneId::Agent, false);
            self.agent.update(cx, |a, cx| a.ask(&text, window, cx));
        }
        cx.notify();
    }

    fn facts(&self, cx: &App) -> Facts {
        let ws = self.workspace.read(cx);
        let problems = ws.project.as_ref().map_or(&[][..], |p| &p.diagnostics);
        let (checking, findings) = self.proofs.read(cx).results();
        let of = |s| findings.iter().filter(move |f| f.status == s);
        let sql = self.sql.read(cx);
        let (migrations, changed) = sql.migrated();
        Facts {
            problems: problems.len() + usize::from(ws.error.is_some()),
            problem: ws.error.clone().unwrap_or_else(|| {
                problems
                    .first()
                    .map(|d| d.message.clone())
                    .unwrap_or_default()
            }),
            checking,
            refuted: of(Status::Refuted).count(),
            refuted_title: of(Status::Refuted)
                .next()
                .map(|f| f.title.clone())
                .unwrap_or_default(),
            undecided: of(Status::Unknown).count(),
            failing_tests: self.tests.read(cx).failing(),
            migrations,
            changed,
            to_apply: sql.database.read(cx).pending().map_or(0, <[_]>::len),
            runs: ws
                .project
                .as_ref()
                .is_some_and(|p| p.runtime == Runtime::Atom),
            running: self.run.read(cx).running(),
            screens: self.build.read(cx).state(self.screens.read(cx).state()),
            skip_ui: self.skip_ui,
        }
    }

    /// Leave the app's own UI out of what to do next, or take it in again.
    /// The project remembers it; a plan or a UI already there stays.
    fn set_skip_ui(&mut self, skip: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let saved = if skip {
            ws.save(UI_SKIPPED, "")
        } else {
            std::fs::remove_file(ws.dir.join(UI_SKIPPED))
        };
        match saved {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                use gpui_kit::component::{notification::Notification, WindowExt as _};
                let note = format!("cannot save {UI_SKIPPED}: {e}");
                window.push_notification(Notification::error(note), cx);
            }
            _ => self.skip_ui = skip,
        }
        cx.notify();
    }

    fn go(&mut self, to: Place) {
        self.tab = to.tab;
        if let Some(view) = to.access {
            self.access = view;
        }
        if let Some(view) = to.ui {
            self.ui = view;
        }
    }

    /// The line under the header: what to do next, and a button to get there.
    fn next_line(&self, facts: &Facts, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let step = facts.next();
        // Skip the UI where it is next; take it in again from its own tab.
        let skip = if step.skippable() {
            Some((
                "Skip the UI",
                "The app can run without a UI of its own",
                true,
            ))
        } else if self.skip_ui && self.tab == Tab::Ui {
            Some((
                "Stop skipping the UI",
                "Show the steps to the app's own UI in this line again",
                false,
            ))
        } else {
            None
        };
        // No button to where we are.
        let go = step.go.filter(|(_, p)| {
            self.tab != p.tab
                || p.access.is_some_and(|a| a != self.access)
                || p.ui.is_some_and(|u| u != self.ui)
        });
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .min_h(px(40.))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.secondary.opacity(0.5))
            .text_sm()
            .child(
                div()
                    .text_color(tone(step.tone, &theme))
                    .font_weight(FontWeight::BOLD)
                    .child("Next"),
            )
            .child(div().flex_1().min_w_0().truncate().child(step.text))
            .when_some(skip, |d, (label, tip, skip)| {
                d.child(
                    Button::new("skip-ui")
                        .ghost()
                        .small()
                        .label(label)
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_skip_ui(skip, window, cx)
                        })),
                )
            })
            .when_some(go, |d, (label, place)| {
                d.child(
                    Button::new("next")
                        .primary()
                        .small()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.go(place);
                            cx.notify();
                        })),
                )
            })
    }

    /// The effective Cedar: the generated schema and the policy set.
    fn update_cedar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match self.workspace.read(cx).project.as_ref().and_then(|p| p.schema.as_ref()) {
            Some(s) => format!(
                "// Effective Cedar schema: the project's, with the generated actions,\n// roles and tenant references.\n\n{}\n\n// Policies\n\n{}",
                s.cedar.schema,
                s.cedar.policies
            ),
            None => "// The project does not compile; see Design.".into(),
        };
        self.cedar.update(cx, |e, cx| e.set_value(text, window, cx));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.tab == Tab::Design
            && self.design == DesignView::Model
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
        tip: &'static str,
        dot: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.tab == tab;
        div()
            .id(label)
            .tooltip(crate::ui::tip(tip))
            .px_3()
            .py_1()
            .rounded_t_md()
            .border_b_2()
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.border_color(theme.primary)
                        .bg(theme.secondary)
                        .text_color(theme.link)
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
            .flex()
            .items_center()
            .gap_2()
            .child(label)
            .child(div().size(px(6.)).rounded_full().bg(dot))
    }

    /// A pane with a choice of views above it.
    fn with_views<V: Copy + PartialEq + 'static, const N: usize>(
        &self,
        views: [(V, &'static str, &'static str); N],
        now: V,
        pick: fn(&mut Self, V),
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .children(views.map(|(view, label, tip)| {
                        Button::new(label)
                            .small()
                            .label(label)
                            .tooltip(tip)
                            .map(|b| crate::ui::chosen(b, view == now, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                pick(this, view);
                                cx.notify();
                            }))
                    })),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// The agent, with what Data has to go with it: questions about the table
    /// in view, and the record picked there.
    fn with_aside(&mut self, agent: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let alone = self.popped.is_some() || self.split.is_collapsed(PaneId::Agent);
        let data = self.tab == Tab::Data && !self.workspace.read(cx).is_empty();
        let idle = self.agent.read(cx).idle();
        let aside = self.explorer.update(cx, |v, cx| {
            if v.alone != alone {
                v.alone = alone;
                cx.notify();
            }
            (data && !alone).then(|| v.aside(idle, cx)).flatten()
        });
        let Some(aside) = aside else {
            return agent;
        };
        let theme = cx.theme();
        let below = div().id("aside").overflow_y_scroll().bg(theme.sidebar);
        let whole = div().size_full().flex().flex_col();
        match idle {
            // With no agent there, its few words take little room.
            true => whole
                .child(div().h(px(140.)).flex_shrink_0().child(agent))
                .child(below.flex_1().min_h_0().child(aside)),
            false => whole.child(div().flex_1().min_h_0().child(agent)).child(
                below
                    .max_h(relative(0.45))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(aside),
            ),
        }
        .into_any_element()
    }

    fn header(
        &self,
        edges: (Option<PaneId>, Option<PaneId>),
        facts: Option<&Facts>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let nav = div()
            .flex()
            .items_center()
            .gap_1()
            .when_some(facts, |d, facts| {
                d.children(TABS.map(|(tab, label, tip)| {
                    let dot = tone(facts.tone(tab), &theme);
                    self.tab_button(tab, label, tip, dot, cx)
                }))
            });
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .font_weight(FontWeight::BOLD)
                    .child(img(logo()).size_5())
                    .child("Proton Studio"),
            )
            .child(nav)
            .child(div().flex_1())
            .child(
                Button::new("product-guide")
                    .ghost()
                    .small()
                    .label("Docs")
                    .tooltip("Search the product guide (F1)")
                    .on_click(|_, window, cx| crate::docs::open(window, cx)),
            )
            .child(
                Button::new("database")
                    .ghost()
                    .small()
                    .label(match self.workspace.read(cx).database() {
                        Dialect::Postgres => "Postgres",
                        Dialect::Sqlite => "SQLite",
                    })
                    .tooltip("The database the project runs on")
                    .on_click(cx.listener(|this, _, window, cx| {
                        DatabaseDialog::open(this.database.clone(), window, cx)
                    })),
            )
            .child(crate::projects::menu(&self.workspace.read(cx).dir))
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

fn tone(tone: Tone, theme: &Theme) -> Hsla {
    match tone {
        Tone::Good => theme.success,
        Tone::Wait => theme.warning,
        Tone::Bad => theme.danger,
        Tone::Quiet => theme.muted_foreground.opacity(0.5),
    }
}

impl HasSplit for Studio {
    fn split(&mut self) -> &mut Split {
        &mut self.split
    }
}

/// A pane's view, drawn again only when it changes: an agent's terminal
/// redraws many times a second, and would take every pane with it.
fn cached<V: Render>(view: &Entity<V>) -> AnyElement {
    view.clone()
        .cached(StyleRefinement::default().size_full())
        .into_any_element()
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut panes = match self.tab {
            Tab::Design => {
                let beside = match self.design {
                    DesignView::Model => cached(&self.graph),
                    DesignView::Cedar => div()
                        .size_full()
                        .p_2()
                        .child(Editor::new(&self.cedar).h_full())
                        .into_any_element(),
                };
                let pick = |this: &mut Self, v| this.design = v;
                let beside = self.with_views(DESIGN_VIEWS, self.design, pick, beside, cx);
                vec![
                    (PaneId::Source, "Source", cached(&self.source)),
                    (PaneId::Graph, "Model", beside),
                ]
            }
            Tab::Data => vec![(PaneId::Main, "Data", cached(&self.explorer))],
            Tab::Access => {
                let view = match self.access {
                    AccessView::Who => cached(&self.matrix),
                    AccessView::Proofs => cached(&self.proofs),
                    AccessView::Tests => cached(&self.tests),
                    AccessView::Why => cached(&self.inspect),
                };
                let pick = |this: &mut Self, v| this.access = v;
                let view = self.with_views(ACCESS_VIEWS, self.access, pick, view, cx);
                vec![(PaneId::Main, "Access", view)]
            }
            Tab::Run => vec![(PaneId::Main, "Run", cached(&self.run))],
            Tab::Ui => {
                let view = match self.ui {
                    UiView::Screens => cached(&self.screens),
                    UiView::Look => self.build.update(cx, |b, cx| b.look(cx)),
                    UiView::Build => {
                        let plan = self.screens.read(cx).state();
                        self.build.update(cx, |b, cx| b.building(&plan, cx))
                    }
                };
                let pick = |this: &mut Self, v| this.ui = v;
                let view = self.with_views(UI_VIEWS, self.ui, pick, view, cx);
                vec![(PaneId::Main, "UI", view)]
            }
        };
        // With no app there is nothing to show but the agent that starts one.
        if self.workspace.read(cx).is_empty() {
            panes.clear();
        }
        let agent = match self.popped {
            None => self.agent.clone().into_any_element(),
            Some(_) => div()
                .size_full()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .bg(theme.sidebar)
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("The agents are in a window of their own.")
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("agent-window")
                                .small()
                                .outline()
                                .label("Show it")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.popped {
                                        let _ = w.update(cx, |_, w, _| w.activate_window());
                                    }
                                })),
                        )
                        .child(
                            Button::new("agent-back")
                                .small()
                                .ghost()
                                .label("Back into Studio")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pop_out(false, window, cx)
                                })),
                        ),
                )
                .into_any_element(),
        };
        let agent = self.with_aside(agent, cx);
        panes.push((PaneId::Agent, "Agent", agent));
        let ids: Vec<PaneId> = panes.iter().map(|p| p.0).collect();
        let edges = self.split.edges(&ids);
        let facts = (!self.workspace.read(cx).is_empty()).then(|| self.facts(cx));
        div()
            .track_focus(&self.focus)
            .capture_key_down(|event, window, cx| {
                let key = &event.keystroke;
                if key.key == "f1" && !key.modifiers.modified() {
                    crate::docs::open(window, cx);
                    cx.stop_propagation();
                }
            })
            // The source editor can hold focus after the graph reveals a declaration.
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.header(edges, facts.as_ref(), cx))
            .when_some(facts.as_ref(), |d, f| d.child(self.next_line(f, cx)))
            .child(div().flex_1().min_h_0().child(self.split.render(panes, cx)))
    }
}

/// Proton's logo, drawn from the same file the desktop shows.
fn logo() -> Arc<Image> {
    static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
        let svg = include_bytes!("../../../proton.svg");
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.to_vec()))
    });
    LOGO.clone()
}

/// The agents in a window of their own: the same pane, so they run on
/// while they move.
struct AgentWindow {
    agent: Entity<AgentPane>,
    _closed: Subscription,
}

impl AgentWindow {
    fn new(agent: Entity<AgentPane>, studio: WeakEntity<Studio>, cx: &mut Context<Self>) -> Self {
        let closed = cx.on_release(move |_, cx| {
            let _ = studio.update(cx, |s, cx| s.popped_closed(cx));
        });
        Self {
            agent,
            _closed: closed,
        }
    }
}

impl Render for AgentWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.agent.clone())
    }
}

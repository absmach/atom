//! The last two steps of the UI tab. Look: how the app's UI should look and
//! what it is built with. Build: hand all of it to the agent, and check in a
//! browser what it made.

mod look;
mod steps;

use crate::matrix::MatrixView;
use crate::next::Screens as State;
use crate::workspace::{Workspace, WorkspaceEvent};
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::*;
use proton_cli::ui;
use proton_cli::ui::settings::Settings;
use proton_cli::ui::test::Report;

pub enum BuildEvent {
    /// A task for the agent.
    Ask(String),
}

impl EventEmitter<BuildEvent> for BuildView {}

pub struct BuildView {
    workspace: Entity<Workspace>,
    matrix: Entity<MatrixView>,
    settings: Settings,
    /// The planned screens, by id and title.
    screens: Vec<(String, String)>,
    report: Report,
    technology: Entity<InputState>,
    color: Entity<InputState>,
    notes: Entity<EditorState>,
    /// What the running check does now.
    checking: Option<String>,
    error: Option<String>,
    /// The agent is at work: it gets no second task meanwhile.
    busy: bool,
    _check: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl BuildView {
    pub fn new(
        workspace: Entity<Workspace>,
        matrix: Entity<MatrixView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let technology = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Something else: a framework, a language…")
        });
        let color = cx.new(|cx| InputState::new(window, cx).placeholder("#2563eb"));
        let notes = cx.new(|cx| {
            EditorState::new(window, cx)
                .soft_wrap(true)
                .placeholder("Anything else: a site to look like, words to use, a logo…")
        });
        let subs = vec![
            cx.observe(&matrix, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &workspace,
                window,
                |this, _, ev: &WorkspaceEvent, window, cx| {
                    if matches!(ev, WorkspaceEvent::Screens) {
                        this.refresh(window, cx);
                    }
                },
            ),
            cx.subscribe(&technology, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.set(cx, |s| s.technology = text);
                }
            }),
            cx.subscribe(&color, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.set(cx, |s| s.color = text);
                }
            }),
            cx.subscribe(&notes, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.set(cx, |s| s.notes = text);
                }
            }),
        ];
        let mut v = Self {
            workspace,
            matrix,
            settings: Settings::default(),
            screens: Vec::new(),
            report: Report::default(),
            technology,
            color,
            notes,
            checking: None,
            error: None,
            busy: false,
            _check: None,
            _subs: subs,
        };
        v.refresh(window, cx);
        v
    }

    /// Read the files again: the agent or another program may have changed
    /// them.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        match Settings::load(&dir) {
            Ok(s) => {
                self.settings = s;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        self.screens = ui::screens(&dir).map_or(Vec::new(), |p| {
            p.screens.into_iter().map(|s| (s.id, s.title)).collect()
        });
        self.report = Report::load(&dir);
        let s = self.settings.clone();
        for (input, text) in [(&self.technology, s.technology), (&self.color, s.color)] {
            input.update(cx, |i, cx| {
                if *i.value() != text {
                    i.set_value(text, window, cx);
                }
            });
        }
        self.notes.update(cx, |e, cx| {
            if *e.value() != s.notes {
                e.set_value(s.notes, window, cx);
            }
        });
        cx.notify();
    }

    /// Change the settings, and the file with them.
    fn set(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let mut s = self.settings.clone();
        f(&mut s);
        // Broken settings are someone's to mend, not ours to replace.
        if s == self.settings || self.error.is_some() {
            return;
        }
        if let Err(e) = s.save(&self.workspace.read(cx).dir) {
            self.error = Some(format!("{e:#}"));
        }
        self.settings = s;
        cx.notify();
    }

    /// How far the UI is, where the plan of its screens is good.
    pub fn state(&self, plan: State) -> State {
        if plan != State::Planned || self.settings.dev.trim().is_empty() {
            return plan;
        }
        match self.report.visits.iter().map(|v| v.problems.len()).sum() {
            0 => State::Built,
            n => State::Wrong(n),
        }
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    fn page(&self) -> Div {
        div()
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .p_6()
            .flex()
            .flex_col()
            .gap_5()
    }
}

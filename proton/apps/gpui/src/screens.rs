//! The UI tab: which screens the app needs, for whom, and what each shows
//! and offers. Starts from what the models and rules call for, offers only
//! what the rules allow, and keeps every change in `ui/screens.toml`.

use crate::matrix::MatrixView;
use crate::next::Screens as State;
use crate::workspace::{Workspace, WorkspaceEvent};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_core::screens::{
    check, choices, suggest, Choices, Finding, Kind, Level, Rules, Screen, Screens, FILE,
};
use std::io::ErrorKind;

pub struct ScreensView {
    workspace: Entity<Workspace>,
    matrix: Entity<MatrixView>,
    /// The file's screens; none when there is no file.
    plan: Option<Screens>,
    suggested: Screens,
    people: Vec<String>,
    found: Vec<Finding>,
    /// The open screen's id, and what it could have.
    open: Option<String>,
    choices: Choices,
    title: Entity<InputState>,
    /// The solver still works on the last change of the rules.
    waiting: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl ScreensView {
    pub fn new(
        workspace: Entity<Workspace>,
        matrix: Entity<MatrixView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let subs = vec![
            cx.observe_in(&matrix, window, |this, _, window, cx| {
                this.refresh(window, cx)
            }),
            cx.subscribe_in(
                &workspace,
                window,
                |this, _, ev: &WorkspaceEvent, window, cx| {
                    if matches!(ev, WorkspaceEvent::Screens) {
                        this.refresh(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &title,
                window,
                |this, input, ev: &InputEvent, window, cx| {
                    let text = input.read(cx).value().to_string();
                    let now = this.opened().map(|s| s.title.as_str());
                    if matches!(ev, InputEvent::Change) && now.is_some_and(|t| t != text) {
                        this.edit(window, cx, |s, _| s.title = text);
                    }
                },
            ),
        ];
        let mut v = Self {
            workspace,
            matrix,
            plan: None,
            suggested: Screens::default(),
            people: Vec::new(),
            found: Vec::new(),
            open: None,
            choices: Choices::default(),
            title,
            waiting: true,
            error: None,
            _subs: subs,
        };
        v.refresh(window, cx);
        v
    }

    /// How the screens stand, for the line that says what to do next.
    pub fn state(&self) -> State {
        match &self.plan {
            _ if self.error.is_some() => State::Broken(1),
            None => State::None,
            Some(_) => match self.problems().count() {
                0 => State::Good,
                n => State::Broken(n),
            },
        }
    }

    fn problems(&self) -> impl Iterator<Item = &Finding> {
        self.found.iter().filter(|f| f.level == Level::Problem)
    }

    fn opened(&self) -> Option<&Screen> {
        let id = self.open.as_ref()?;
        self.plan.as_ref()?.screens.iter().find(|s| s.id == *id)
    }

    /// Read the file, and compare it with the rules as they are now.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        (self.plan, self.error) = match std::fs::read_to_string(ws.dir.join(FILE)) {
            Ok(text) => match Screens::parse(&text) {
                Ok(s) => (Some(s), None),
                Err(e) => (None, Some(format!("{FILE} cannot be read: {e}"))),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => (None, None),
            Err(e) => (None, Some(format!("reading {FILE}: {e}"))),
        };
        if self.opened().is_none() {
            let first = self.plan.as_ref().and_then(|p| p.screens.first());
            self.open = first.map(|s| s.id.clone());
        }
        let schema = ws.project.as_ref().and_then(|p| p.schema.as_ref());
        let current = self.matrix.read(cx).current();
        self.waiting = schema.is_none() || current.is_none();
        if let (Some(schema), Some(matrix)) = (schema, current) {
            let rules = Rules::new(schema, matrix);
            self.suggested = suggest(&rules);
            self.people = rules.people();
            self.found = match &self.plan {
                Some(p) => check(p, &rules),
                None => Vec::new(),
            };
            self.choices = self
                .opened()
                .map(|s| choices(s, &rules))
                .unwrap_or_default();
        }
        let title = self.opened().map(|s| s.title.clone()).unwrap_or_default();
        self.title.update(cx, |i, cx| {
            if *i.value() != title {
                i.set_value(title, window, cx);
            }
        });
        cx.notify();
    }

    /// Change the screens, and the file with them.
    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Screens, &Screens, &Rules),
    ) {
        let ws = self.workspace.read(cx);
        let schema = ws.project.as_ref().and_then(|p| p.schema.as_ref());
        let (Some(schema), Some(matrix), None) =
            (schema, self.matrix.read(cx).current(), &self.error)
        else {
            return;
        };
        let mut plan = self.plan.clone().unwrap_or_default();
        f(&mut plan, &self.suggested, &Rules::new(schema, matrix));
        if let Err(e) = ws.save(FILE, &plan.to_toml()) {
            self.error = Some(format!("writing {FILE}: {e}"));
            cx.notify();
            return;
        }
        self.refresh(window, cx);
    }

    /// Change the open screen.
    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Screen, &Rules),
    ) {
        let id = self.open.clone();
        self.change(window, cx, |plan, _, rules| {
            if let Some(s) = plan.screens.iter_mut().find(|s| Some(&s.id) == id.as_ref()) {
                f(s, rules);
            }
        });
    }

    /// Nothing planned yet: what the plan would be, and a button to make it.
    fn start(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let n = self.suggested.screens.len();
        div()
            .max_w(px(760.))
            .mx_auto()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Plan the app's screens"),
            )
            .child(div().text_color(theme.muted_foreground).child(
                "Proton works out from the models and the access rules which screens the app \
                 needs, for whom, and what each may show and offer. You keep, drop and change \
                 them before anyone writes code.",
            ))
            .children(
                self.suggested
                    .screens
                    .iter()
                    .map(|s| self.line(s, cx).into_any_element()),
            )
            .when(n == 0 && !self.waiting, |d| {
                d.child(
                    "The rules let no person read a model of the app yet, so it needs no screens.",
                )
            })
            .child(
                div().flex().child(
                    Button::new("plan")
                        .primary()
                        .label(format!("Start with these {n} screens"))
                        .disabled(self.waiting || n == 0)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.change(window, cx, |plan, suggested, _| *plan = suggested.clone());
                        })),
                ),
            )
    }

    /// A screen in one line: its title, and for whom.
    fn line(&self, s: &Screen, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(s.title.clone())
                    .child(crate::ui::pill(kind(s.kind), theme.muted_foreground)),
            )
            .child(
                div()
                    .text_sm()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(s.roles.join(", ")),
            )
    }
}

fn kind(k: Kind) -> &'static str {
    match k {
        Kind::List => "list",
        Kind::Detail => "page",
        Kind::Create => "new",
        Kind::Edit => "edit",
    }
}

impl Render for ScreensView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = div().id("screens").size_full();
        if let Some(e) = &self.error {
            return body.p_6().text_color(theme.danger).child(e.clone());
        }
        let Some(plan) = self.plan.clone() else {
            return body.overflow_y_scroll().child(self.start(cx));
        };
        body.p_6()
            .children(plan.screens.iter().map(|s| self.line(s, cx)))
    }
}

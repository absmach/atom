//! The questions that start a new app in an empty folder: which agent builds
//! it, then what the app is, what it keeps, who may do what, what must never
//! happen, and its optional parts. The answers are kept in a file in the
//! project, which the agent reads first.

use crate::agent::{installed, AGENTS};
use crate::answers::{Answers, ANSWERS, PARTS, QUESTIONS, STEPS};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{InputEvent, Textarea, TextareaState},
    select::SelectState,
    theme::ActiveTheme as _,
    Disableable as _, IndexPath,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::path::PathBuf;

/// The answers are saved: start the agent on them.
pub struct StartNewApp;

impl EventEmitter<StartNewApp> for NewAppForm {}

pub struct NewAppForm {
    dir: PathBuf,
    /// The agent pane's own choice of agent.
    kind: Entity<SelectState<Vec<SharedString>>>,
    step: usize,
    inputs: Vec<Entity<TextareaState>>,
    parts: [bool; PARTS.len()],
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl NewAppForm {
    pub fn new(
        dir: PathBuf,
        kind: Entity<SelectState<Vec<SharedString>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved = Answers::load(&dir);
        let inputs: Vec<_> = QUESTIONS
            .iter()
            .zip(saved.text)
            .map(|(q, a)| {
                cx.new(|cx| {
                    let mut s = TextareaState::new(window, cx).placeholder(q.example);
                    s.set_value(a, window, cx);
                    s
                })
            })
            .collect();
        let subs = inputs
            .iter()
            .map(|i| {
                cx.subscribe(i, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            dir,
            kind,
            step: 0,
            inputs,
            parts: saved.parts,
            error: None,
            _subs: subs,
        }
    }

    fn answers(&self, cx: &App) -> Answers {
        Answers {
            text: std::array::from_fn(|i| self.inputs[i].read(cx).value().to_string()),
            parts: self.parts,
        }
    }

    fn agent(&self, cx: &App) -> usize {
        self.kind.read(cx).selected_index(cx).map_or(0, |i| i.row)
    }

    /// Save the answers, then show `step`, or start the agent after the last.
    fn go(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.error = self
            .answers(cx)
            .save(&self.dir)
            .err()
            .map(|e| format!("cannot save {ANSWERS}: {e}").into());
        if self.error.is_none() {
            if step < STEPS.len() {
                self.step = step;
                if let Some(i) = QUESTIONS.iter().position(|q| q.step == step) {
                    self.inputs[i].update(cx, |s, cx| s.focus(window, cx));
                }
            } else {
                cx.emit(StartNewApp);
            }
        }
        cx.notify();
    }

    fn choose_agent(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let chosen = self.agent(cx);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child("Which agent builds it?")
            .children(AGENTS.iter().enumerate().map(|(i, (label, program))| {
                let found = installed(program);
                div()
                    .id(*program)
                    .flex()
                    .justify_between()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(if i == chosen {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.kind.update(cx, |k, cx| {
                            k.set_selected_index(Some(IndexPath::new(i)), window, cx)
                        });
                        cx.notify();
                    }))
                    .child(div().font_weight(FontWeight::BOLD).child(*label))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if found {
                                theme.success
                            } else {
                                theme.muted_foreground
                            })
                            .child(if found { "installed" } else { "not found" }),
                    )
            }))
    }

    fn choose_parts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child("Which of these does it need? Leave out what you are not sure of.")
            .children(PARTS.iter().enumerate().map(|(i, (name, when))| {
                Checkbox::new(*name)
                    .label(format!("{name}: {when}"))
                    .checked(self.parts[i])
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        this.parts[i] = *on;
                        cx.notify();
                    }))
            }))
    }
}

impl Render for NewAppForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let step = self.step;
        let last = step + 1 == STEPS.len();
        let answers = self.answers(cx);
        let ready = if step == 0 {
            installed(AGENTS[self.agent(cx)].1)
        } else {
            answers.complete(step)
        };
        let optional = step > 0 && !QUESTIONS.iter().any(|q| q.step == step && q.required);
        div().id("new-app").size_full().overflow_y_scroll().child(
            div()
                .w_full()
                .max_w(px(760.))
                .mx_auto()
                .p_6()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("New app · step {} of {}", step + 1, STEPS.len())),
                )
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child(STEPS[step]),
                )
                .when(step == 0, |d| d.child(self.choose_agent(cx)))
                .when(last, |d| d.child(self.choose_parts(cx)))
                .children(
                    QUESTIONS
                        .iter()
                        .zip(&self.inputs)
                        .filter(|(q, _)| q.step == step)
                        .map(|(q, input)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(q.ask)
                                .child(Textarea::new(input).h(px(q.height)))
                        }),
                )
                .when_some(self.error.clone(), |d, e| {
                    d.child(div().text_sm().text_color(theme.danger).child(e))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(step > 0, |d| {
                            d.child(Button::new("back").ghost().label("Back").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.go(step - 1, window, cx)
                                }),
                            ))
                        })
                        .child(
                            Button::new("next")
                                .primary()
                                .label(if last { "Start the agent" } else { "Next" })
                                .disabled(!ready)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.go(step + 1, window, cx)
                                })),
                        )
                        .when(optional, |d| {
                            d.child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("You can leave this step empty."),
                            )
                        }),
                )
                .when(last, |d| {
                    d.child(div().text_sm().text_color(theme.muted_foreground).child(
                        "The agent asks about what is still open and shows you the plan \
                                 before it writes anything.",
                    ))
                }),
        )
    }
}

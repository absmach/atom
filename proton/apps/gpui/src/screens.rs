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
    choices, fix_all, suggest, Choices, Finding, Fix, Kind, Level, Rules, Screen, Screens, FILE,
    MEMBER,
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
    /// Asked once for new suggestions, which replace the file.
    again: bool,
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
            again: false,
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
                0 => State::Planned,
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
                Some(p) => proton_cli::ui::found(&ws.dir, p, schema, &rules),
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

    /// Make the changes that take problems away, each on its own screen.
    fn fix(&mut self, fixes: Vec<(String, Fix)>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |plan, _, _| {
            for (id, fix) in &fixes {
                fix.apply(plan, id);
            }
        });
    }

    fn fix_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |plan, _, rules| fix_all(plan, rules));
    }

    fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(id.into());
        self.again = false;
        self.refresh(window, cx);
    }

    /// A choice to turn on or off.
    fn choice(
        &self,
        id: String,
        label: &str,
        on: bool,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        crate::ui::chosen(Button::new(SharedString::from(id)), on, cx)
            .small()
            .label(label.to_string())
            .disabled(self.waiting)
            .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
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
                    .child(named(&s.roles)),
            )
    }

    fn list(&self, plan: &Screens, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = plan.screens.iter().enumerate().map(|(i, s)| {
            let id = s.id.clone();
            let open = self.open.as_ref() == Some(&s.id);
            let bad = self.problems().any(|f| f.screen.as_ref() == Some(&s.id));
            div()
                .id(("screen", i))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .when(open, |d| d.bg(theme.secondary_active))
                .hover(|s| s.bg(theme.secondary))
                .on_click(cx.listener(move |this, _, window, cx| this.select(&id, window, cx)))
                .child(self.line(s, cx))
                .when(bad, |d| d.child(div().text_color(theme.danger).child("●")))
        });
        let out = self.suggested.screens.iter().enumerate().filter(|(_, s)| {
            let there = |o: &Screen| o.id == s.id;
            !plan.screens.iter().any(there)
        });
        let left_out: Vec<_> = out
            .map(|(i, s)| {
                let s = s.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .child(self.line(&s, cx))
                    .child(
                        Button::new(("add", i))
                            .small()
                            .outline()
                            .label("Add")
                            .disabled(self.waiting)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open = Some(s.id.clone());
                                this.change(window, cx, |plan, _, _| plan.add(s.clone()));
                            })),
                    )
            })
            .collect();
        div()
            .id("screens-list")
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .p_2()
            .border_r_1()
            .border_color(theme.border)
            .children(rows)
            .when(!left_out.is_empty(), |d| {
                d.child(crate::ui::heading("Left out").px_3())
                    .children(left_out)
            })
    }

    /// The open screen: everything it could have, with what it has turned on.
    fn editor(&self, s: &Screen, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let section = |title: &str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().font_weight(FontWeight::BOLD).child(title.to_string()))
        };
        // What the file names stays visible, so that it can be turned off.
        let or_named = |could: &[String], named: &[String]| {
            let extra = named.iter().filter(|n| !could.contains(n));
            could.iter().chain(extra).cloned().collect::<Vec<_>>()
        };
        let roles = or_named(&self.choices.roles, &s.roles)
            .into_iter()
            .map(|r| {
                let on = s.roles.contains(&r);
                self.choice(
                    format!("role-{r}"),
                    &person(&r),
                    on,
                    cx,
                    move |this, w, cx| this.edit(w, cx, |s, rules| s.toggle_role(&r, rules)),
                )
            })
            .collect::<Vec<_>>();
        let could: Vec<String> = self.choices.fields.iter().map(|f| f.0.clone()).collect();
        let fields = or_named(&could, &s.fields)
            .into_iter()
            .map(|f| {
                let on = s.fields.contains(&f);
                let must = on && self.choices.required.contains(&f);
                let label = match s.only.get(&f) {
                    Some(who) => format!("{f} (only {})", named(who)),
                    None => f.clone(),
                };
                let b = self.choice(format!("field-{f}"), &label, on, cx, move |this, w, cx| {
                    this.edit(w, cx, |s, rules| s.toggle_field(&f, rules))
                });
                if must {
                    b.disabled(true)
                        .tooltip("A record cannot be made without it")
                } else {
                    b
                }
            })
            .collect::<Vec<_>>();
        let names: Vec<String> = self.choices.actions.iter().map(|a| a.0.clone()).collect();
        let offered: Vec<String> = s.actions.keys().cloned().collect();
        let actions = or_named(&names, &offered)
            .into_iter()
            .map(|a| {
                let has = s.actions.get(&a).cloned().unwrap_or_default();
                let can = self.choices.actions.iter().find(|c| c.0 == a);
                let who = or_named(can.map_or(&[][..], |c| &c.1), &has);
                let buttons = who.into_iter().map(|r| {
                    let (on, a) = (has.contains(&r), a.clone());
                    let id = format!("action-{a}-{r}");
                    self.choice(id, &person(&r), on, cx, move |this, w, cx| {
                        this.edit(w, cx, |s, _| s.toggle_action(&a, &r))
                    })
                });
                let buttons: Vec<_> = buttons.collect();
                row().child(div().w(px(90.)).child(a)).children(buttons)
            })
            .collect::<Vec<_>>();
        let parts = or_named(&self.choices.parts, &s.parts)
            .into_iter()
            .map(|p| {
                let on = s.parts.contains(&p);
                self.choice(
                    format!("part-{p}"),
                    &p.clone(),
                    on,
                    cx,
                    move |this, w, cx| this.edit(w, cx, |s, _| s.toggle_part(&p)),
                )
            })
            .collect::<Vec<_>>();
        let preset = s.preset.iter().map(|(f, v)| match v.as_str() {
            "caller" => format!("{f} is whoever fills in the form."),
            "now" => format!("{f} is the time it is sent."),
            v => format!("{f} is {v}."),
        });
        let found = self
            .found
            .iter()
            .filter(|f| f.screen.as_ref() == Some(&s.id))
            .enumerate()
            .map(|(i, f)| {
                let color = match f.level {
                    Level::Problem => theme.danger,
                    Level::Note => theme.warning,
                };
                let fix = f.fix.clone().filter(|_| f.level == Level::Problem);
                let id = s.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .text_color(color)
                    .child(f.message.clone())
                    .when_some(fix, |d, fix| {
                        d.child(
                            Button::new(("fix", i))
                                .xsmall()
                                .outline()
                                .label(fix.label())
                                .disabled(self.waiting)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.fix(vec![(id.clone(), fix.clone())], window, cx)
                                })),
                        )
                    })
            });
        let id = s.id.clone();
        div()
            .id("screen-editor")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(320.)).child(Input::new(&self.title)))
                    .child(muted(format!("{} {}", s.model, kind(s.kind))))
                    .child(div().flex_1())
                    .child(
                        Button::new("leave-out")
                            .small()
                            .outline()
                            .label("Leave out")
                            .tooltip("Plan the app without this screen")
                            .disabled(self.waiting)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.change(window, cx, |plan, _, _| plan.remove(&id));
                            })),
                    ),
            )
            .children(found)
            .child(section("Who opens it").child(row().children(roles)))
            .child(
                section(match s.kind {
                    Kind::List => "Columns",
                    Kind::Detail => "What it shows",
                    Kind::Create => "What it asks for",
                    Kind::Edit => "What can be changed",
                })
                .child(row().children(fields))
                .children(preset.map(muted)),
            )
            .when(!actions.is_empty(), |d| {
                d.child(section("What it offers, to whom").children(actions))
            })
            .when(!parts.is_empty(), |d| {
                d.child(section("Also lists").child(row().children(parts)))
            })
    }

    fn top(&self, plan: &Screens, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let people: Vec<_> = self
            .people
            .clone()
            .into_iter()
            .map(|r| {
                let on = plan.screens.iter().any(|s| s.roles.contains(&r));
                self.choice(
                    format!("person-{r}"),
                    &person(&r),
                    on,
                    cx,
                    move |this, w, cx| {
                        this.change(w, cx, |plan, suggested, rules| {
                            plan.toggle_person(&r, suggested, rules)
                        })
                    },
                )
                .tooltip("Give this role its screens, or none")
            })
            .collect();
        let problems = self.problems().count();
        let (color, says) = match problems {
            _ if self.waiting => (theme.warning, "Checking the access rules…".to_string()),
            0 => (
                theme.success,
                format!("{} screens, all within the rules", plan.screens.len()),
            ),
            1 => (theme.danger, "1 problem".into()),
            n => (theme.danger, format!("{n} problems")),
        };
        let general = self.found.iter().filter(|f| f.screen.is_none());
        div()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).child("Who uses it"))
                    .children(people)
                    .child(div().flex_1())
                    .child(div().text_sm().text_color(color).child(says))
                    .when(!self.waiting && !fixes(self.problems()).is_empty(), |d| {
                        let all = fixes(self.problems()).len();
                        d.child(
                            Button::new("fix-all")
                                .small()
                                .outline()
                                .label(if all == problems { "Fix all" } else { "Fix what can be" })
                                .tooltip("Take out what the rules do not allow, and ask for what a form needs; the rest of each screen stays")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.fix_all(window, cx)
                                })),
                        )
                    })
                    .when(*plan != self.suggested, |d| {
                        let label = if self.again {
                            "Replace all screens"
                        } else {
                            "Suggest again"
                        };
                        d.child(
                            Button::new("again")
                                .small()
                                .outline()
                                .label(label)
                                .tooltip("Start over from the models and rules; changes made here are lost")
                                .disabled(self.waiting)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if std::mem::replace(&mut this.again, true) {
                                        this.again = false;
                                        this.change(window, cx, |plan, suggested, _| {
                                            *plan = suggested.clone()
                                        });
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(general.map(|f| {
                let color = match f.level {
                    Level::Problem => theme.danger,
                    Level::Note => theme.muted_foreground,
                };
                div()
                    .text_sm()
                    .text_color(color)
                    .child(format!("{}.", f.message))
            }))
    }
}

/// The problems that have a fix, with the screen each is on.
fn fixes<'a>(problems: impl Iterator<Item = &'a Finding>) -> Vec<(String, Fix)> {
    problems
        .filter_map(|f| Some((f.screen.clone()?, f.fix.clone()?)))
        .collect()
}

/// Who a role is, for people: `member` is whoever is in the tenant.
fn person(role: &str) -> String {
    match role {
        MEMBER => "everyone".into(),
        r => r.into(),
    }
}

fn named(roles: &[String]) -> String {
    let all: Vec<_> = roles.iter().map(|r| person(r)).collect();
    all.join(", ")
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
        let editor = self.opened().cloned();
        body.flex().flex_col().child(self.top(&plan, cx)).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.list(&plan, cx))
                .when_some(editor, |d, s| d.child(self.editor(&s, cx))),
        )
    }
}

//! Build: the agent writes the UI, a browser checks it, the agent mends it.

use super::{BuildEvent, BuildView};
use crate::next::Screens as State;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::ui::settings::TECHNOLOGIES;
use proton_cli::ui::test::{self, Report, Visit, SIGN_IN};
use proton_cli::ui::{self, GUIDE};
use std::sync::mpsc;
use std::time::Duration;

impl BuildView {
    /// Write what the agent needs, then have it build the UI.
    fn build(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let schema = ws.project.as_ref().and_then(|p| p.schema.as_ref());
        let (Some(schema), Some(matrix)) = (schema, self.matrix.read(cx).current()) else {
            return;
        };
        match ui::prepare(&ws.dir, schema, matrix) {
            Ok(_) => {
                let built = !self.settings.dev.trim().is_empty();
                self.error = None;
                cx.emit(BuildEvent::Ask(task(built)));
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        cx.notify();
    }

    /// Open the screens in a browser, off the UI thread.
    fn check(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        let (tx, rx) = mpsc::channel();
        self.checking = Some("starting".into());
        self.error = None;
        let work = cx.background_spawn(async move {
            test::test(&dir, &[], &|s| {
                let _ = tx.send(s);
            })
        });
        self._check = Some(cx.spawn(async move |this, cx| {
            // Say where it is until it ends: then its end of the channel closes.
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let now = match rx.try_iter().last() {
                    Some(s) => s,
                    None if rx.try_recv() == Err(mpsc::TryRecvError::Disconnected) => break,
                    None => continue,
                };
                let told = this.update(cx, |v, cx| {
                    v.checking = Some(now);
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
            let done = work.await;
            let _ = this.update(cx, |v, cx| {
                v.checking = None;
                v.report = Report::load(&v.workspace.read(cx).dir);
                if let Err(e) = done {
                    v.error = Some(format!("{e:#}"));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn building(&mut self, plan: &State, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let dev = !self.settings.dev.trim().is_empty();
        let good = *plan == State::Planned && self.matrix.read(cx).current().is_some();
        let made = if self.settings.technology.is_empty() {
            TECHNOLOGIES[0].0.to_string()
        } else {
            self.settings.technology.clone()
        };
        let says = match plan {
            State::None => "Plan the screens first.".to_string(),
            State::Broken(_) => {
                "The rules do not allow the screens as planned: see Screens.".into()
            }
            _ if dev => format!(
                "Built with {made}. After a change of the models, the screens or the look, have \
                 the agent bring the UI up to date."
            ),
            _ => format!(
                "The agent gets {} screens, the look, {made}, the app's API with its own models, \
                 and how its work is checked. It writes the code in ui/.",
                self.screens.len()
            ),
        };
        let wrong: Vec<&Visit> = self
            .report
            .visits
            .iter()
            .filter(|v| !v.problems.is_empty())
            .collect();
        let fix = fix(&wrong);
        let buttons = div()
            .flex()
            .gap_2()
            .child(
                Button::new("build")
                    .map(|b| if dev { b.outline() } else { b.primary() })
                    .label(if dev { "Update it" } else { "Build it" })
                    .tooltip(format!(
                        "Write {GUIDE} and the app's API, and ask the agent"
                    ))
                    .disabled(!good || self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.build(cx))),
            )
            .when(dev, |d| {
                d.child(
                    Button::new("check-ui")
                        .primary()
                        .label("Check it in a browser")
                        .tooltip("Open each screen as a person of each role, without a window")
                        .disabled(self.checking.is_some() || !good)
                        .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                )
            })
            .when(!wrong.is_empty() && self.checking.is_none(), |d| {
                d.child(
                    Button::new("fix-ui")
                        .outline()
                        .label("Have the agent fix it")
                        .disabled(self.busy)
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(BuildEvent::Ask(fix.clone()))),
                        ),
                )
            });
        let signs_in = (SIGN_IN.to_string(), "Sign in".to_string());
        let all = std::iter::once(&signs_in).chain(&self.screens);
        let rows: Vec<_> = all.map(|(id, title)| self.row(id, title, cx)).collect();
        div()
            .id("ui-build")
            .size_full()
            .overflow_y_scroll()
            .child(
                self.page()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Build the app's UI"),
                            )
                            .child(muted(says)),
                    )
                    .child(buttons)
                    .when(self.busy, |d| {
                        d.child(muted(
                            "The agent is working. To stop it, press Esc in its pane.".into(),
                        ))
                    })
                    .children(self.checking.clone().map(|c| {
                        div()
                            .text_color(theme.warning)
                            .child(format!("Checking: {c}…"))
                    }))
                    .children(
                        self.error
                            .clone()
                            .map(|e| div().text_color(theme.danger).child(e)),
                    )
                    .when(dev, |d| {
                        d.child(div().flex().flex_col().gap_2().children(rows))
                    }),
            )
            .into_any_element()
    }

    /// A screen, with what the last check found on it.
    fn row(&self, id: &str, title: &str, cx: &App) -> Div {
        let theme = cx.theme();
        let (color, says) = match self.report.problems(id) {
            // Say why, where a visit found no one to open it.
            None => match self
                .report
                .visits
                .iter()
                .find(|v| v.screen == id && !v.notes.is_empty())
            {
                Some(v) => (theme.warning, format!("not checked: {}", v.notes[0])),
                None => (theme.muted_foreground, "not checked".to_string()),
            },
            Some(0) => (theme.success, "fine".into()),
            Some(1) => (theme.danger, "1 problem".into()),
            Some(n) => (theme.danger, format!("{n} problems")),
        };
        let visits = self.report.visits.iter().filter(|v| v.screen == id);
        let pictures = visits.clone().enumerate().filter_map(|(i, v)| {
            let file = format!("file://{}", v.picture.as_ref()?.display());
            let name = SharedString::from(format!("picture-{id}-{i}"));
            Some(
                Button::new(name)
                    .xsmall()
                    .outline()
                    .label(v.role.clone())
                    .tooltip(format!("What {} saw", v.person))
                    .on_click(move |_, _, cx| cx.open_url(&file)),
            )
        });
        let lines = visits.flat_map(|v| {
            let all = v.problems.iter().map(|p| (theme.danger, p));
            let all = all.chain(v.notes.iter().map(|n| (theme.muted_foreground, n)));
            all.map(|(color, text)| {
                div()
                    .text_sm()
                    .text_color(color)
                    .child(format!("{}: {text}", v.role))
            })
        });
        div()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(title.to_string())
                    .child(div().text_sm().text_color(color).child(says))
                    .child(div().flex_1())
                    .children(pictures),
            )
            .children(lines)
    }
}

/// What the agent is asked to do.
fn task(built: bool) -> String {
    let what = if built {
        "Bring the app's own UI up to date: the models, the planned screens or the look may have \
         changed. Compare ui/ with them, and change what differs."
    } else {
        "Build the app's own UI."
    };
    format!(
        "{what} Read {GUIDE} first and work as it says: one screen at a time, each checked with \
         the ui_test tool before the next. Ask me only when something is missing that you cannot \
         decide."
    )
}

fn fix(wrong: &[&Visit]) -> String {
    let mut s = format!(
        "Proton opened the app's UI in a browser and found these problems. Fix them in ui/ as \
         {GUIDE} says, and check the screens again with the ui_test tool:\n"
    );
    for v in wrong {
        for p in &v.problems {
            s.push_str(&format!("- {} as {} ({}): {p}\n", v.screen, v.role, v.path));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::{fix, task, Visit};

    #[test]
    fn the_agent_is_told_what_is_wrong_and_where() {
        let v = Visit {
            screen: "orders".into(),
            role: "support".into(),
            path: "/orders".into(),
            problems: vec!["offers `delete`".into()],
            ..Visit::default()
        };
        let text = fix(&[&v]);
        assert!(text.contains("- orders as support (/orders): offers `delete`\n"));
        assert!(text.contains("ui/AGENTS.md") && task(false).contains("ui/AGENTS.md"));
    }
}

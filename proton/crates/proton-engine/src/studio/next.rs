//! What to do next on the project as it stands: the one line under the
//! header, and the dot on each tab.

/// The parts of Studio.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Design,
    Data,
    Access,
    Ui,
    Run,
}

/// The steps to the app's own UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UiView {
    Look,
    /// The canvas, with what a browser found beside it.
    Check,
}

/// The parts of Access.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessView {
    Who,
    Proofs,
    Tests,
    Why,
    Changes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Good,
    Wait,
    Bad,
    /// Nothing to say yet.
    Quiet,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum Running {
    #[default]
    No,
    Starting,
    Yes,
    /// The last version that works runs, not the project as it is.
    Behind,
    Failed(String),
}

/// The app's own UI: its screens, and how far it is.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum Screens {
    #[default]
    None,
    /// The rules allow the plan, and nothing is built yet.
    Planned,
    /// The rules do not allow the plan, in this many ways.
    Broken(usize),
    /// There is a UI, and not every screen of it was ever opened.
    Unchecked,
    /// Every screen opened as it should, now or before the last change.
    Built,
    /// The last check in a browser found this many problems.
    Wrong(usize),
}

/// What the views know, gathered for one decision.
#[derive(Clone, Default)]
pub struct Facts {
    /// Problems in the sources, and the first one's message.
    pub problems: usize,
    pub problem: String,
    /// The proofs or tests still run on the latest change.
    pub checking: bool,
    /// Checks with a counterexample, and the first one's title.
    pub refuted: usize,
    pub refuted_title: String,
    /// Checks the solver could not decide.
    pub undecided: usize,
    pub failing_tests: usize,
    /// What a person has still to agree to, and the first of it.
    pub held: usize,
    pub held_text: String,
    /// The project has migration files.
    pub migrations: bool,
    /// The model has changes no migration makes.
    pub changed: bool,
    /// Migrations the open database has not applied.
    pub to_apply: usize,
    /// The database was read: without it, nothing is known of its tables.
    pub database: bool,
    /// Atom can run the project.
    pub runs: bool,
    pub running: Running,
    pub screens: Screens,
    /// The person wants no UI of the app's own, or not now.
    pub skip_ui: bool,
}

/// Where a step is done.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
pub struct Place {
    pub tab: Tab,
    pub access: Option<AccessView>,
    pub ui: Option<UiView>,
}

#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize)]
pub struct Step {
    pub text: String,
    pub tone: Tone,
    /// Where to go, and what the button says.
    pub go: Option<(&'static str, Place)>,
}

impl Step {
    /// Whether it is about the app's own UI, which an app can do without.
    pub fn skippable(&self) -> bool {
        self.go.is_some_and(|(_, place)| place.tab == Tab::Ui)
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

impl Facts {
    /// The first thing that stands in the way, from the sources to the run.
    pub fn next(&self) -> Step {
        let at = |tab| Place {
            tab,
            access: None,
            ui: None,
        };
        let access = |view| Place {
            tab: Tab::Access,
            access: Some(view),
            ui: None,
        };
        let ui = |view| Place {
            tab: Tab::Ui,
            access: None,
            ui: Some(view),
        };
        let step = |tone, text: String, go| Step { text, tone, go };
        if self.problems > 0 {
            let n = count(self.problems, "problem", "problems");
            return step(
                Tone::Bad,
                format!("Fix {n} in the source: {}", self.problem),
                Some(("Show me", at(Tab::Design))),
            );
        }
        if self.refuted > 0 {
            let n = count(self.refuted, "access check fails", "access checks fail");
            return step(
                Tone::Bad,
                format!("{n}: “{}”", self.refuted_title),
                Some(("Show me", access(AccessView::Proofs))),
            );
        }
        if self.failing_tests > 0 {
            let n = count(self.failing_tests, "access test fails", "access tests fail");
            return step(
                Tone::Bad,
                format!("{n}."),
                Some(("Show me", access(AccessView::Tests))),
            );
        }
        if self.held > 0 {
            let n = count(self.held, "change", "changes");
            return step(
                Tone::Wait,
                format!(
                    "{n} to who may do what for you to accept: {}.",
                    self.held_text
                ),
                Some(("Review", access(AccessView::Changes))),
            );
        }
        if self.checking {
            return step(Tone::Wait, "Checking the access rules…".into(), None);
        }
        if self.undecided > 0 {
            let n = count(self.undecided, "access check", "access checks");
            return step(
                Tone::Wait,
                format!("{n} could not be decided."),
                Some(("Show me", access(AccessView::Proofs))),
            );
        }
        if !self.migrations {
            return step(
                Tone::Wait,
                "The rules hold. Write the first migration, to make the tables.".into(),
                Some(("Go to Data", at(Tab::Data))),
            );
        }
        if self.changed {
            return step(
                Tone::Wait,
                "The model changed. Write a migration, to change the tables too.".into(),
                Some(("Go to Data", at(Tab::Data))),
            );
        }
        if self.to_apply > 0 {
            let n = count(self.to_apply, "migration", "migrations");
            return step(
                Tone::Wait,
                format!("Apply {n} to the open database."),
                Some(("Go to Data", at(Tab::Data))),
            );
        }
        if !self.skip_ui {
            if let Screens::Broken(n) = self.screens {
                let n = count(n, "problem", "problems");
                return step(
                    Tone::Bad,
                    format!(
                        "The rules no longer allow the screens as planned: {n}. Making the UI \
                         brings them in line."
                    ),
                    Some(("Make it again", ui(UiView::Look))),
                );
            }
            if let Screens::Wrong(n) = self.screens {
                let n = count(n, "problem", "problems");
                return step(
                    Tone::Wait,
                    format!("The last check of the app's UI found {n}."),
                    Some(("Show me", ui(UiView::Check))),
                );
            }
        }
        let holds = match self.database {
            true => "The rules hold and the tables match.",
            false => "The rules hold.",
        };
        if !self.runs {
            return step(Tone::Good, holds.into(), None);
        }
        // A run that was started and has trouble comes before a UI that is
        // still to be made.
        let run = |label| Some((label, at(Tab::Run)));
        match &self.running {
            Running::Starting => return step(Tone::Wait, "The app is starting…".into(), None),
            Running::Behind => {
                return step(
                    Tone::Wait,
                    "The app runs an earlier version: the last change would not work.".into(),
                    run("Show me"),
                )
            }
            Running::Failed(why) => {
                return step(
                    Tone::Bad,
                    format!("The app does not run: {}", why.lines().next().unwrap_or("")),
                    run("Show me"),
                )
            }
            Running::No | Running::Yes => {}
        }
        match self.screens {
            Screens::None | Screens::Planned if !self.skip_ui => step(
                Tone::Good,
                format!("{holds} Say how the app should look, and it gets its screens."),
                Some(("Make the UI", ui(UiView::Look))),
            ),
            Screens::Unchecked if !self.skip_ui => step(
                Tone::Wait,
                "Not every screen of the app's UI was opened yet. Have a browser open each, as \
                 people of each role."
                    .into(),
                Some(("Show me", ui(UiView::Check))),
            ),
            _ if self.running == Running::Yes => step(
                Tone::Good,
                "The app runs. Sign in as someone to try it; it follows your changes.".into(),
                run("Go to Run"),
            ),
            _ => step(
                Tone::Good,
                format!("{holds} Run the app and sign in to try it."),
                run("Go to Run"),
            ),
        }
    }

    pub fn tone(&self, tab: Tab) -> Tone {
        match tab {
            Tab::Design if self.problems > 0 => Tone::Bad,
            Tab::Design => Tone::Good,
            // The checks are of the last version that compiled.
            Tab::Data | Tab::Access | Tab::Ui if self.problems > 0 => Tone::Quiet,
            Tab::Data if !self.migrations || self.changed || self.to_apply > 0 => Tone::Wait,
            Tab::Data => Tone::Good,
            Tab::Access if self.refuted + self.failing_tests > 0 => Tone::Bad,
            Tab::Access if self.checking || self.undecided + self.held > 0 => Tone::Wait,
            Tab::Access => Tone::Good,
            Tab::Ui if self.skip_ui => Tone::Quiet,
            Tab::Ui => match self.screens {
                Screens::None => Tone::Quiet,
                Screens::Planned | Screens::Built => Tone::Good,
                Screens::Wrong(_) | Screens::Unchecked => Tone::Wait,
                Screens::Broken(_) => Tone::Bad,
            },
            Tab::Run => match self.running {
                Running::No => Tone::Quiet,
                Running::Yes => Tone::Good,
                Running::Starting | Running::Behind => Tone::Wait,
                Running::Failed(_) => Tone::Bad,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fine() -> Facts {
        Facts {
            migrations: true,
            runs: true,
            screens: Screens::Built,
            ..Facts::default()
        }
    }

    fn goes(f: &Facts) -> Option<Tab> {
        f.next().go.map(|g| g.1.tab)
    }

    #[test]
    fn the_source_comes_before_the_checks_and_the_run() {
        let mut f = Facts {
            problems: 2,
            problem: "no such type".into(),
            refuted: 1,
            running: Running::Behind,
            ..fine()
        };
        assert_eq!(f.next().text, "Fix 2 problems in the source: no such type");
        assert_eq!(f.tone(Tab::Access), Tone::Quiet);
        f.problems = 0;
        let place = f.next().go.map(|g| g.1);
        assert_eq!(place.and_then(|p| p.access), Some(AccessView::Proofs));
        f.refuted = 0;
        assert_eq!(goes(&f), Some(Tab::Run));
    }

    #[test]
    fn tables_come_before_the_run() {
        let mut f = fine();
        f.migrations = false;
        assert_eq!(goes(&f), Some(Tab::Data));
        f.migrations = true;
        f.changed = true;
        assert_eq!(goes(&f), Some(Tab::Data));
        f.changed = false;
        assert_eq!(goes(&f), Some(Tab::Run));
        assert_eq!(f.tone(Tab::Data), Tone::Good);
        f.runs = false;
        assert_eq!(f.next().go, None);
        // Nothing is said of tables that nobody has read.
        assert_eq!(f.next().text, "The rules hold.");
        f.database = true;
        assert_eq!(f.next().text, "The rules hold and the tables match.");
    }

    #[test]
    fn the_screens_come_before_the_run() {
        let mut f = fine();
        for (screens, view) in [
            (Screens::None, UiView::Look),
            (Screens::Planned, UiView::Look),
            (Screens::Unchecked, UiView::Check),
            (Screens::Wrong(2), UiView::Check),
            (Screens::Broken(1), UiView::Look),
        ] {
            f.screens = screens;
            for running in [Running::No, Running::Yes] {
                f.running = running;
                let place = f.next().go.map(|g| g.1);
                assert_eq!(place.and_then(|p| p.ui), Some(view), "{:?}", f.screens);
                assert!(f.next().skippable());
            }
        }
        assert_eq!(f.tone(Tab::Ui), Tone::Bad);
        f.screens = Screens::Built;
        assert_eq!(goes(&f), Some(Tab::Run));
        assert!(!f.next().skippable());
    }

    #[test]
    fn a_skipped_ui_is_never_next() {
        let mut f = fine();
        f.skip_ui = true;
        for screens in [
            Screens::None,
            Screens::Planned,
            Screens::Unchecked,
            Screens::Built,
            Screens::Wrong(2),
            Screens::Broken(1),
        ] {
            f.screens = screens;
            assert_eq!(goes(&f), Some(Tab::Run), "{:?}", f.screens);
            assert_eq!(f.tone(Tab::Ui), Tone::Quiet);
        }
    }

    #[test]
    fn a_run_in_trouble_comes_before_a_ui_to_be_made() {
        let mut f = fine();
        f.screens = Screens::None;
        for running in [Running::Behind, Running::Failed("no port".into())] {
            f.running = running;
            assert_eq!(goes(&f), Some(Tab::Run));
        }
    }
}

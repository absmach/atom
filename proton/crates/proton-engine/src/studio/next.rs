//! What to do next on the project as it stands: the one line under the
//! header, and the dot on each tab.

/// The parts of Studio.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Model,
    Data,
    Access,
    /// The app itself: its screens.
    App,
    /// How the app runs, who can be tried there, and its log.
    Run,
}

impl Tab {
    pub const ALL: [Self; 5] = [Self::Model, Self::Data, Self::Access, Self::App, Self::Run];
}

/// What of a tab a step is done in, where that is not what it opens on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Migrations,
    Proofs,
    Tests,
    Changes,
    /// How the app's UI looks, to have it made.
    Look,
    /// What a browser found of the app's screens.
    Check,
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
    /// What is wrong with the types of the app's code, and the first of it.
    /// The rules and the tables are as they were.
    pub types: usize,
    pub type_problem: String,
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
    pub view: Option<View>,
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
        self.go.is_some_and(|(_, at)| at.tab == Tab::App)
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
        let at = |tab, view| Place { tab, view };
        let access = |view| at(Tab::Access, Some(view));
        let app = |view| at(Tab::App, Some(view));
        let step = |tone, text: String, go| Step { text, tone, go };
        if self.problems > 0 {
            let n = count(self.problems, "problem", "problems");
            return step(
                Tone::Bad,
                format!("Fix {n} in the source: {}", self.problem),
                Some(("Show me", at(Tab::Model, None))),
            );
        }
        if self.types > 0 {
            let n = count(self.types, "type error", "type errors");
            return step(
                Tone::Bad,
                format!("Fix {n} in the code: {}", self.type_problem),
                Some(("Show me", at(Tab::Model, None))),
            );
        }
        if self.refuted > 0 {
            let n = count(self.refuted, "access check fails", "access checks fail");
            return step(
                Tone::Bad,
                format!("{n}: “{}”", self.refuted_title),
                Some(("Show me", access(View::Proofs))),
            );
        }
        if self.failing_tests > 0 {
            let n = count(self.failing_tests, "access test fails", "access tests fail");
            return step(
                Tone::Bad,
                format!("{n}."),
                Some(("Show me", access(View::Tests))),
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
                Some(("Review", access(View::Changes))),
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
                Some(("Show me", access(View::Proofs))),
            );
        }
        if !self.migrations {
            return step(
                Tone::Wait,
                "The rules hold. Write the first migration, to make the tables.".into(),
                Some(("Write it", at(Tab::Data, Some(View::Migrations)))),
            );
        }
        if self.changed {
            return step(
                Tone::Wait,
                "The model changed. Write a migration, to change the tables too.".into(),
                Some(("Write it", at(Tab::Data, Some(View::Migrations)))),
            );
        }
        if self.to_apply > 0 {
            let n = count(self.to_apply, "migration", "migrations");
            return step(
                Tone::Wait,
                format!("Apply {n} to the open database."),
                Some(("Go to Data", at(Tab::Data, None))),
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
                    Some(("Make it again", app(View::Look))),
                );
            }
            if let Screens::Wrong(n) = self.screens {
                let n = count(n, "problem", "problems");
                return step(
                    Tone::Wait,
                    format!("The last check of the app's UI found {n}."),
                    Some(("Show me", app(View::Check))),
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
        let run = |label| Some((label, at(Tab::Run, None)));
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
                // The tab opens on the look until there is a UI.
                Some(("Make the UI", at(Tab::App, None))),
            ),
            Screens::Unchecked if !self.skip_ui && self.running == Running::Yes => step(
                Tone::Good,
                "The app runs. Have a browser open each screen too, as people of each role.".into(),
                Some(("Show me", app(View::Check))),
            ),
            _ if self.running == Running::Yes => step(
                Tone::Good,
                "The app runs, and follows your changes.".into(),
                None,
            ),
            _ => step(
                Tone::Good,
                format!("{holds} Run the app and sign in to try it."),
                run("Show me"),
            ),
        }
    }

    pub fn tone(&self, tab: Tab) -> Tone {
        match tab {
            Tab::Model if self.problems + self.types > 0 => Tone::Bad,
            Tab::Model => Tone::Good,
            Tab::Run if matches!(self.running, Running::Failed(_)) => Tone::Bad,
            // The checks are of the last version that compiled.
            Tab::Data | Tab::Access | Tab::App | Tab::Run if self.problems > 0 => Tone::Quiet,
            Tab::Data if !self.migrations || self.changed || self.to_apply > 0 => Tone::Wait,
            Tab::Data => Tone::Good,
            Tab::Access if self.refuted + self.failing_tests > 0 => Tone::Bad,
            Tab::Access if self.checking || self.undecided + self.held > 0 => Tone::Wait,
            Tab::Access => Tone::Good,
            Tab::App if self.skip_ui => Tone::Quiet,
            Tab::App => match self.screens {
                Screens::Broken(_) => Tone::Bad,
                Screens::Wrong(_) => Tone::Wait,
                Screens::Built => Tone::Good,
                Screens::None | Screens::Planned | Screens::Unchecked => Tone::Quiet,
            },
            Tab::Run => match self.running {
                Running::Starting | Running::Behind => Tone::Wait,
                Running::Yes => Tone::Good,
                Running::No | Running::Failed(_) => Tone::Quiet,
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
        assert_eq!(place.and_then(|p| p.view), Some(View::Proofs));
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

    fn view(f: &Facts) -> Option<View> {
        f.next().go.and_then(|g| g.1.view)
    }

    #[test]
    fn screens_that_are_wrong_come_before_the_run() {
        let mut f = fine();
        for (screens, at) in [
            (Screens::None, None),
            (Screens::Planned, None),
            (Screens::Wrong(2), Some(View::Check)),
            (Screens::Broken(1), Some(View::Look)),
        ] {
            f.screens = screens;
            for running in [Running::No, Running::Yes] {
                f.running = running;
                assert_eq!(view(&f), at, "{:?}", f.screens);
                assert!(f.next().skippable());
            }
        }
        assert_eq!(f.tone(Tab::App), Tone::Bad);
        // Screens that nobody opened yet are tried by running the app first.
        f.screens = Screens::Unchecked;
        assert_eq!(view(&f), Some(View::Check));
        f.running = Running::No;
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
            assert_eq!(goes(&f), Some(Tab::Run));
            assert_eq!(f.tone(Tab::App), Tone::Quiet);
        }
    }

    #[test]
    fn a_run_in_trouble_comes_before_a_ui_to_be_made() {
        let mut f = fine();
        f.screens = Screens::None;
        for running in [Running::Behind, Running::Failed("no port".into())] {
            f.running = running;
            assert_eq!(goes(&f), Some(Tab::Run));
            assert_ne!(f.tone(Tab::Run), Tone::Quiet);
        }
    }
}

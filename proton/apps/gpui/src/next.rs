//! How the project stands: the dot on each tab.

use crate::studio::Tab;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    Failed,
}

/// What the views know, gathered for one decision.
#[derive(Clone, Default)]
pub struct Facts {
    /// Problems in the sources.
    pub problems: usize,
    /// The proofs or tests still run on the latest change.
    pub checking: bool,
    /// Checks with a counterexample.
    pub refuted: usize,
    /// Checks the solver could not decide.
    pub undecided: usize,
    pub failing_tests: usize,
    /// The project has migration files.
    pub migrations: bool,
    /// The model has changes no migration makes.
    pub changed: bool,
    /// Migrations the open database has not applied.
    pub to_apply: usize,
    pub running: Running,
}

impl Facts {
    pub fn tone(&self, tab: Tab) -> Tone {
        match tab {
            Tab::Design if self.problems > 0 => Tone::Bad,
            Tab::Design => Tone::Good,
            // The checks are of the last version that compiled.
            Tab::Data | Tab::Access if self.problems > 0 => Tone::Quiet,
            Tab::Data if !self.migrations || self.changed || self.to_apply > 0 => Tone::Wait,
            Tab::Data => Tone::Good,
            Tab::Access if self.refuted + self.failing_tests > 0 => Tone::Bad,
            Tab::Access if self.checking || self.undecided > 0 => Tone::Wait,
            Tab::Access => Tone::Good,
            Tab::Run => match self.running {
                Running::No => Tone::Quiet,
                Running::Yes => Tone::Good,
                Running::Starting | Running::Behind => Tone::Wait,
                Running::Failed => Tone::Bad,
            },
        }
    }
}

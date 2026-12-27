//! The app as it runs: what its runner has said so far.

use crate::run::compose;
use crate::run::database::Person;
use crate::run::look::Seen;
use crate::run::services::Container;
use crate::run::Event;
use crate::studio::next::Running;
use std::collections::VecDeque;

const LOG_LINES: usize = 200;

/// Atom's console.
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Console {
    #[default]
    Starting,
    Ready(String),
}

/// The app's own UI.
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Web {
    #[default]
    None,
    Starting,
    Ready(String),
    Missing(String),
}

#[derive(Default, serde::Serialize)]
pub struct Heard {
    /// What Atom does: starting, running at an address, or why not.
    pub state: Option<Event>,
    pub console: Console,
    pub web: Web,
    /// The UI is shown as it is built, not live.
    pub built: bool,
    /// Where the canvas shows the UI, and the token its pages answer to.
    pub canvas: Option<(String, String)>,
    /// What became of the project's `compose.yaml`, its own services, and why
    /// those do not run.
    pub compose: compose::Said,
    pub services: Vec<Container>,
    pub no_services: Option<String>,
    pub people: Vec<Person>,
    /// What some of them see, as the rules were when the app last started.
    pub seen: Option<Seen>,
    /// What it runs on, in a few words.
    pub database: String,
    /// The project has other seeds than the database was built with.
    pub old_seeds: bool,
    pub log: VecDeque<String>,
}

impl Heard {
    /// It is started: what an earlier run said no longer holds.
    pub fn start(&mut self) {
        *self = Self {
            state: Some(Event::Starting),
            database: std::mem::take(&mut self.database),
            old_seeds: self.old_seeds,
            ..Self::default()
        };
    }

    pub fn running(&self) -> Running {
        match &self.state {
            Some(Event::Starting) => Running::Starting,
            Some(Event::Running(_)) => Running::Yes,
            Some(Event::Kept(_)) => Running::Behind,
            Some(Event::Failed(why)) => Running::Failed(why.clone()),
            _ => Running::No,
        }
    }

    /// Take in what the run said; whether the app is up, when that may have
    /// changed.
    pub fn hear(&mut self, e: Event) -> Option<bool> {
        match e {
            Event::People(p) => self.people = p,
            Event::Seen(seen) => self.seen = Some(seen),
            Event::Database(d) => self.database = d,
            Event::OldSeeds => self.old_seeds = true,
            Event::Console(url) => self.console = Console::Ready(url),
            Event::Canvas { url, token } => self.canvas = Some((url, token)),
            Event::UiStarting(built) => {
                self.built = built;
                self.web = Web::Starting;
                self.canvas = None;
            }
            Event::Ui(url) => self.web = Web::Ready(url),
            Event::NoUi(why) => {
                self.web = Web::Missing(why);
                self.canvas = None;
            }
            Event::Compose(said) => self.compose = said,
            Event::Services(all) => {
                self.services = all;
                self.no_services = None;
            }
            Event::NoServices(why) => {
                self.services.clear();
                self.no_services = Some(why);
            }
            Event::Log(line) => {
                self.log.push_back(line);
                if self.log.len() > LOG_LINES {
                    self.log.pop_front();
                }
            }
            Event::Starting | Event::Running(_) | Event::Kept(_) | Event::Failed(_) => {
                self.old_seeds &= e != Event::Starting;
                self.state = Some(e);
                // An earlier version that still runs is up too.
                if !matches!(self.state, Some(Event::Starting)) {
                    return Some(self.up());
                }
            }
        }
        None
    }

    /// Whether some version of the app answers.
    pub fn up(&self) -> bool {
        matches!(self.state, Some(Event::Running(_) | Event::Kept(_)))
    }
}

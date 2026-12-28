//! The app as it runs: what its runner has said so far.

use crate::run::compose;
use crate::run::database::Person;
use crate::run::look::Seen;
use crate::run::services::Container;
use crate::run::Event;
use crate::studio::next::Running;
use std::collections::VecDeque;

/// The last lines of Atom, the UI and the services together, for the page.
const LOG_LINES: usize = 10_000;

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
    /// Asked for by itself, as it is long: see [`Log::since`].
    #[serde(skip)]
    pub log: Log,
}

/// What Atom, the UI and the services print: the last of it. Lines are
/// counted over all runs, so that who has some asks only for the rest.
#[derive(Default)]
pub struct Log {
    /// How many came before the first that is kept.
    first: usize,
    lines: VecDeque<String>,
}

/// Some of the log.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Lines {
    /// The first line that is still kept, and the first that is here.
    pub first: usize,
    pub at: usize,
    pub lines: Vec<String>,
}

impl Log {
    fn push(&mut self, line: String) {
        self.lines.push_back(line);
        if self.lines.len() > LOG_LINES {
            self.lines.pop_front();
            self.first += 1;
        }
    }

    /// The last line that says `what`.
    pub fn last(&self, what: &str) -> Option<&String> {
        self.lines.iter().rfind(|l| l.contains(what))
    }

    /// The lines from number `at` on: all, when that is not kept or not yet
    /// written, as after Studio itself started again.
    pub fn since(&self, at: usize) -> Lines {
        let end = self.first + self.lines.len();
        let at = if (self.first..=end).contains(&at) {
            at
        } else {
            self.first
        };
        Lines {
            first: self.first,
            at,
            lines: self.lines.range(at - self.first..).cloned().collect(),
        }
    }

    /// Another run begins.
    fn clear(self) -> Self {
        Self {
            first: self.first + self.lines.len(),
            lines: VecDeque::new(),
        }
    }
}

impl Heard {
    /// It is started: what an earlier run said no longer holds.
    pub fn start(&mut self) {
        *self = Self {
            state: Some(Event::Starting),
            database: std::mem::take(&mut self.database),
            old_seeds: self.old_seeds,
            log: std::mem::take(&mut self.log).clear(),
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
            Event::Log(line) => self.log.push(line),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_the_last_lines_and_gives_only_new_ones() {
        let mut heard = Heard::default();
        for n in 0..LOG_LINES + 5 {
            heard.hear(Event::Log(n.to_string()));
        }
        let all = heard.log.since(0);
        assert_eq!((all.first, all.at, all.lines.len()), (5, 5, LOG_LINES));
        let end = LOG_LINES + 5;
        assert_eq!(heard.log.since(end - 1).lines, [(end - 1).to_string()]);
        assert_eq!(heard.log.since(end).lines, [""; 0]);
        // Another run: none of the old lines, and the count goes on.
        heard.start();
        heard.hear(Event::Log("new".into()));
        let new = heard.log.since(end);
        assert_eq!((new.first, new.at), (end, end));
        assert_eq!(new.lines, ["new"]);
        // Who saw more than there is begins again.
        assert_eq!(heard.log.since(end * 2).at, end);
    }
}

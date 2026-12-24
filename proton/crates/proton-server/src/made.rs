//! What an agent was asked to make, the app or its UI: how far it is, and
//! going on from it once the agent has stopped and all of it holds. A page
//! only shows this, so it goes on without one too.

use crate::api::{compiled, work, Answer, Shared};
use crate::App;
use anyhow::{Context as _, Result};
use axum::extract::State;
use proton_core::schema::Runtime;
use proton_core::screens::{Level, Rules, Screens};
use proton_engine::reset;
use proton_engine::studio::next::Running;
use proton_engine::studio::project::Open;
use proton_engine::studio::ready::{self, Checked, Part};
use proton_engine::studio::wizard::{Stage, Wizard};
use proton_engine::studio::{checks, database};
use proton_engine::ui::ideas::Ideas;
use proton_engine::ui::test::{self, Report};
use serde_json::Value;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast::{error::RecvError, Receiver};
use tokio::time::MissedTickBehavior;

/// How often agents are looked at while there are any.
const LOOK: Duration = Duration::from_secs(1);

impl App {
    /// The parts of the app, and how each stands: at last, whether it runs.
    pub fn parts(&self) -> Result<Vec<Part>> {
        let open = self.open();
        let mut parts = self.sources(&open)?;
        if runs(&open) {
            parts.push(ready::runs(&self.heard().running()));
        }
        Ok(parts)
    }

    /// What the app is made of, and how each part stands.
    fn sources(&self, open: &Open) -> Result<Vec<Part>> {
        let database = match self.unmade(open) {
            Some(why) => Err(why),
            None => self.database(open),
        };
        if compiled(open).is_err() {
            return Ok(ready::app(open, None, database));
        }
        let (proofs, tests) = std::thread::scope(|side| {
            let tests = side.spawn(|| self.cases(open));
            let proofs = self.proofs(open);
            let tests = tests.join();
            (
                proofs,
                tests.unwrap_or_else(|e| std::panic::resume_unwind(e)),
            )
        });
        let (proofs, tests) = (proofs?, tests?);
        let tests: Option<&checks::Run> = (*tests).as_ref();
        let proofs = &proofs.1;
        Ok(ready::app(open, Some(Checked { proofs, tests }), database))
    }

    /// How the project's database stands; `None` when there is none yet, and
    /// what keeps it from being read otherwise.
    pub fn database(&self, open: &Open) -> Result<Option<database::State>, String> {
        let mut held = self.conn();
        if held.is_none() {
            *held = reset::find(&self.dir, open.database()).map_err(|e| format!("{e:#}"))?;
        }
        Ok(held.as_mut().map(|c| database::state(c, &self.dir)))
    }

    /// Why this version of the project gave no database when it was tried.
    fn unmade(&self, open: &Open) -> Option<String> {
        let unmade = self.unmade.lock().unwrap_or_else(|e| e.into_inner());
        (unmade.as_ref())
            .filter(|(version, _)| *version == open.version)
            .map(|(_, why)| why.clone())
    }

    /// Someone did something to the database: say so. What kept it from being
    /// made may be gone.
    pub fn touched(&self) {
        *self.unmade.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.tell("database", Value::Null);
    }

    /// Whether the database was filled with other seeds than there are now.
    fn old_seeds(&self, open: &Open) -> bool {
        matches!(self.database(open), Ok(Some(s)) if s.old_seeds)
    }

    /// Have the database there with all its migrations and seeds.
    fn make_database(&self, open: &Open) -> Result<()> {
        let mut held = self.conn();
        *held = None;
        let (mut c, filled) = reset::open(&self.dir, open.database())?;
        if filled.is_none() {
            database::apply(&mut c, &self.dir)?;
            database::load_new(&mut c, &self.dir)?;
        }
        *held = Some(c);
        Ok(())
    }

    /// Go on from what was asked for, if it is there and holds.
    fn go_on(self: &Arc<Self>) -> Result<()> {
        if Wizard::load(&self.dir).stage == Stage::Building {
            self.go_on_from_app()?;
        }
        if Ideas::load(&self.dir).making {
            self.go_on_from_ui()?;
        }
        Ok(())
    }

    fn go_on_from_app(self: &Arc<Self>) -> Result<()> {
        let open = self.open();
        let parts = self.sources(&open)?;
        // An app that runs brings its database up to date itself. One with
        // older demo data has to start over, which only the person may say:
        // nothing here tells whether someone made rows of their own in it.
        if ready::but_the_database(&parts)
            && self.unmade(&open).is_none()
            && self.runner().is_none()
            && !self.old_seeds(&open)
        {
            let made = self.make_database(&open);
            let why = made.err().map(|e| (open.version, format!("{e:#}")));
            *self.unmade.lock().unwrap_or_else(|e| e.into_inner()) = why;
            // Heard here too: the parts are looked at again.
            self.tell("database", Value::Null);
            self.tell("made", Value::Null);
            return Ok(());
        }
        if !ready::all(&parts) || (runs(&open) && !self.runs_now(&open)) {
            return Ok(());
        }
        // The checks took a while: the person may have gone back meanwhile.
        let now = Wizard::load(&self.dir);
        if now.stage != Stage::Building {
            return Ok(());
        }
        let stage = Stage::Done;
        Wizard { stage, ..now }.save(&self.dir)?;
        // Compared from here on, before anyone changes it.
        self.review(&open)?;
        self.tell("made", Value::Null);
        Ok(())
    }

    /// Whether the app that was built runs, after starting it when nobody
    /// did. What keeps it from running is among the parts; it is tried again
    /// once the project changes, or by the person in the Run tab.
    fn runs_now(self: &Arc<Self>, open: &Open) -> bool {
        let mut unrun = self.unrun.lock().unwrap_or_else(|e| e.into_inner());
        if self.runner().is_none() && *unrun != Some(open.version) {
            *unrun = self.run(false).is_err().then_some(open.version);
        }
        matches!(self.heard().running(), Running::Yes)
    }

    fn go_on_from_ui(self: &Arc<Self>) -> Result<()> {
        let open = self.open();
        let schema = compiled(&open)?.1;
        let matrix = self.matrix(&open)?;
        let rules = Rules::new(schema, &matrix);
        let plan = open.screens().map_err(|e| anyhow::anyhow!(e))?;
        let plan = plan.context("there is no plan of the screens")?;
        let found = proton_engine::ui::found(&open.dir, &plan, schema, &rules);
        let allowed = !found.iter().any(|f| f.level == Level::Problem);
        if !allowed || !ready::all(&screens(&open, &plan, &Report::load(&open.dir))) {
            return Ok(());
        }
        let now = Ideas::load(&self.dir);
        if !now.making {
            return Ok(());
        }
        Ideas {
            making: false,
            made: true,
            ..now
        }
        .save(&self.dir)?;
        self.tell("screens", Value::Null);
        // The canvas shows the app as it runs.
        self.run_if_it_can(&open)
    }

    fn run_if_it_can(self: &Arc<Self>, open: &Open) -> Result<()> {
        match runs(open) {
            true => self.run(false),
            false => Ok(()),
        }
    }

    /// An agent was asked for the app.
    pub fn build(&self) -> Result<()> {
        let stage = Stage::Building;
        let now = Wizard::load(&self.dir);
        Wizard { stage, ..now }.save(&self.dir)?;
        *self.unrun.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.tell("made", Value::Null);
        Ok(())
    }

    /// An agent was asked for the UI.
    pub fn make_ui(&self) -> Result<()> {
        let now = Ideas::load(&self.dir);
        if !now.making {
            // What a browser found before says nothing of what is made now.
            Report::forget(&self.dir)?;
        }
        Ideas {
            making: true,
            made: false,
            ..now
        }
        .save(&self.dir)?;
        self.tell("screens", Value::Null);
        Ok(())
    }
}

/// Whether the project is one that Studio can run.
fn runs(open: &Open) -> bool {
    compiled(open).is_ok_and(|(p, _)| p.runtime == Runtime::Atom)
}

/// Whether a run says that it runs now, or does not: not each line of its log.
fn says_state(more: &Value) -> bool {
    ["running", "kept", "failed"]
        .iter()
        .any(|s| more.get(s).is_some())
}

/// The planned screens, and how each stands.
pub fn screens(open: &Open, plan: &Screens, report: &Report) -> Vec<Part> {
    ready::screens(plan, report, test::source(&open.dir).as_deref())
}

/// How far the app is that an agent builds.
pub async fn parts(State(app): Shared) -> Answer {
    work(app, |app| app.parts()).await
}

/// Follow the agents and what changes, and go on once none is at work. Ends
/// with the app, which holds the other end of `news`.
pub async fn follow(app: Weak<App>, mut news: Receiver<Value>) {
    let mut busy = (false, Vec::new());
    // What was left when Studio closed may have been finished since.
    let mut due = true;
    // Of its own, so that a run with much to say does not put it off.
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let Some(open) = app
            .upgrade()
            .map(|a| a.terminals.any() || a.turns.at_work())
        else {
            return;
        };
        tokio::select! {
            heard = news.recv() => match heard {
                Err(RecvError::Closed) => return,
                Err(RecvError::Lagged(_)) => due = true,
                Ok(news) => due |= matches!(
                    news["what"].as_str(),
                    Some("project" | "screens" | "database" | "terminals" | "turns")
                ) || news["what"] == "run" && says_state(&news["more"]),
            },
            _ = look.tick(), if open || due => {
                let Some(app) = app.upgrade() else { return };
                let now = (app.turns.at_work(), app.terminals.at_work());
                if now != busy {
                    // One that stopped may have changed the UI, whose source
                    // nobody watches.
                    if busy.0 && !now.0 || busy.1.iter().any(|id| !now.1.contains(id)) {
                        app.tell("screens", Value::Null);
                    }
                    app.tell("terminals", Value::Null);
                    if now == (false, Vec::new()) {
                        // What they changed is compared now.
                        app.tell("review", Value::Null);
                    }
                    due = true;
                }
                busy = now;
                if due && busy == (false, Vec::new()) {
                    due = false;
                    // What keeps it is shown with the parts.
                    let _ = tokio::task::spawn_blocking(move || app.go_on()).await;
                }
            }
        }
    }
}

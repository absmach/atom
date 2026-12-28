//! What the agent is asked for from the buttons of Studio, and what is next.
//! The words are Proton's: a page names the task.

use crate::api::{compiled, on, work, Answer, Shared};
use crate::App;
use anyhow::{anyhow, bail, Context as _, Result};
use axum::extract::{Path, State};
use axum::Json;
use proton_core::schema::Runtime;
use proton_core::screens::Rules;
use proton_core::verify::Status;
use proton_engine::studio::brief::{self, About};
use proton_engine::studio::next::{Facts, Tab};
use proton_engine::studio::{asks, database, drift, next, outside, tasks};
use proton_engine::ui::notes;
use proton_engine::ui::settings::Settings;
use proton_engine::ui::test::{Report, Visit};
use proton_engine::{migrations, reset, typecheck};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Deserialize)]
#[serde(tag = "task", rename_all = "snake_case")]
pub enum Task {
    /// Words of the person's own.
    Said {
        text: String,
    },
    Seed,
    MoreRows {
        model: String,
    },
    /// One of the questions about a table, by its place among them.
    AboutTable {
        table: String,
        question: usize,
    },
    Squash,
    Drift,
    Review {
        what: String,
    },
    Indexes,
    FixCheck {
        id: String,
    },
    /// Take back the access that nobody agreed to.
    PutBack,
    BuildUi,
    FixUi,
    /// Name the main values of the UI's theme, to be changed by hand.
    NameTheme,
    /// Bundle the fonts that the settings name.
    SetFonts,
    /// Notes left on the canvas.
    Notes {
        ids: Vec<u64>,
    },
    NewApp,
}

impl Task {
    /// The whole request, after a brief on the project as it stands where the
    /// task needs one.
    pub fn text(&self, app: &App) -> Result<String> {
        let (about, task) = self.words(app)?;
        Ok(about.with(&app.open(), &task))
    }

    /// The words of the task, and what of the project goes before them.
    pub fn words(&self, app: &App) -> Result<(About, String)> {
        let open = app.open();
        let plugin = proton_engine::shared::plugin_dir();
        let d = open.database();
        let task = match self {
            Self::NewApp => return Ok((About::Nothing, brief::new_app(&app.dir, &plugin))),
            // A change to a screen needs neither the data model nor the rules.
            Self::Notes { ids } => {
                let notes = proton_engine::ui::notes::ask(&app.dir, ids)?;
                return Ok((About::Place, notes));
            }
            Self::Said { text } => text.clone(),
            Self::Seed => asks::SEED.into(),
            Self::MoreRows { model } => asks::more_rows(model),
            Self::AboutTable { table, question } => {
                let all = asks::about_table(table);
                all.get(*question).context("no such question")?.1.clone()
            }
            Self::Squash => {
                let m = migrations::load(&app.dir, compiled(&open)?.1, d)?;
                let edited: Vec<&str> = (m.files.iter().filter(|f| f.edited))
                    .map(|f| f.name.as_str())
                    .collect();
                asks::squash(d, &edited)
            }
            Self::Drift => match app.drift(&open)?.as_ref() {
                Some(found) if !found.is_empty() => asks::drift(d, found),
                _ => bail!("the migrations give what the model describes"),
            },
            Self::Review { what } => asks::review(what),
            Self::Indexes => {
                let s = compiled(&open)?.1;
                let plans = on(app, |c| database::explain(c, s))??;
                asks::indexes(&reset::describe(d), &plans)
            }
            Self::FixCheck { id } => {
                let proofs = app.proofs(&open)?;
                let mut found = proofs.1.iter();
                asks::fix_check(found.find(|f| f.id == *id).context("no such check")?)
            }
            Self::PutBack => match &*app.review(&open)? {
                Some(r) if !r.held.is_empty() => asks::put_back(&r.held),
                _ => bail!("nothing changed that you did not accept"),
            },
            Self::BuildUi => {
                let schema = compiled(&open)?.1;
                let matrix = app.matrix(&open)?;
                crate::ui::plan(app, &open, &Rules::new(schema, &matrix))?;
                // Asked for, it is no longer skipped.
                open.skip_ui(false).map_err(|e| anyhow!(e))?;
                let there = !Settings::load(&app.dir)?.dev.trim().is_empty();
                proton_engine::ui::prepare(&app.dir, schema, &matrix)?;
                asks::build_ui(there)
            }
            Self::NameTheme => asks::name_theme(),
            Self::SetFonts => asks::set_fonts(&Settings::load(&app.dir)?.font),
            Self::FixUi => {
                let report = Report::load(&app.dir);
                let wrong: Vec<&Visit> = (report.visits.iter())
                    .filter(|v| !v.problems.is_empty())
                    .collect();
                asks::fix_ui(&wrong)
            }
        };
        Ok((About::Project, task))
    }
}

impl Task {
    /// What a person asked for, where the request says more than that.
    pub fn said(&self) -> String {
        match self {
            Self::Said { text } => text.trim().into(),
            Self::Seed => "Write sample data".into(),
            Self::MoreRows { model } => format!("Write more sample data for {model}"),
            Self::AboutTable { table, question } => match asks::about_table(table).get(*question) {
                Some((asked, _)) => format!("{table}: {asked}"),
                None => table.clone(),
            },
            Self::Squash => "Make the migrations one".into(),
            Self::Drift => "Bring the migrations in line with the model".into(),
            Self::Review { what } => format!("Review {what}"),
            Self::Indexes => "Look at the indexes".into(),
            Self::FixCheck { id } => format!("Fix the check {id}"),
            Self::PutBack => "Take back the access that nobody agreed to".into(),
            Self::BuildUi => "Build the UI".into(),
            Self::FixUi => "Fix what the browser found in the UI".into(),
            Self::NameTheme => "Name the values of the UI's theme".into(),
            Self::SetFonts => "Bundle the fonts".into(),
            Self::Notes { ids } if ids.len() == 1 => "Do the note on the canvas".into(),
            Self::Notes { ids } => format!("Do {} notes on the canvas", ids.len()),
            Self::NewApp => "Build the app as planned".into(),
        }
    }
}

impl App {
    /// An agent has the task now.
    pub fn asked(&self, task: &Task) -> Result<()> {
        match task {
            Task::NewApp => self.build()?,
            Task::BuildUi => self.make_ui()?,
            Task::Notes { ids } => {
                notes::mark(&self.dir, ids, notes::State::Taken)?;
                self.tell("notes", Value::Null);
            }
            _ => {}
        }
        Ok(())
    }
}

/// What was left for an agent outside Studio, the oldest first.
pub async fn left(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(tasks::load(&app.dir)?))).await
}

/// The names of the agents outside Studio that have Proton's tools now.
pub async fn outside(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(outside::there(&app.dir)))).await
}

/// Leave a task for an agent that the person runs themselves.
pub async fn leave(State(app): Shared, Json(task): Json<Task>) -> Answer {
    work(app, move |app| {
        // The screens stay as they are asked for until they are being made.
        let _held = matches!(task, Task::BuildUi).then(|| app.screens());
        let (about, text) = task.words(app)?;
        let notes = match &task {
            Task::Notes { ids } => ids.clone(),
            _ => Vec::new(),
        };
        let left = tasks::add(&app.dir, task.said(), about, text, notes)?;
        app.asked(&task)?;
        app.tell("tasks", Value::Null);
        Ok(json!({ "id": left.id }))
    })
    .await
}

/// Have a task wait again, as when the agent that took it ended.
pub async fn leave_again(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        tasks::reopen(&app.dir, id)?;
        app.tell("tasks", Value::Null);
        Ok(Value::Null)
    })
    .await
}

pub async fn take_back(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        tasks::remove(&app.dir, id)?;
        for what in ["tasks", "notes"] {
            app.tell(what, Value::Null);
        }
        Ok(Value::Null)
    })
    .await
}

/// The questions Studio offers about a table.
pub async fn questions() -> Answer {
    let all: Vec<&str> = asks::about_table("").iter().map(|q| q.0).collect();
    Ok(Json(json!(all)))
}

/// Where the migrations no longer give the tables Cedar describes.
pub async fn differences(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(*app.drift(&app.open())?))).await
}

impl App {
    /// Nothing when there are no migrations, or one of them fails to run.
    pub fn drift(
        &self,
        open: &proton_engine::studio::project::Open,
    ) -> Result<std::sync::Arc<Option<Vec<proton_engine::drift::Finding>>>> {
        let (s, d) = (compiled(open)?.1, open.database());
        Ok(self.drifted.get(open.version, || {
            let files = migrations::load(&self.dir, s, d).ok()?.files;
            let files: Vec<_> = files.into_iter().map(|f| (f.name, f.text)).collect();
            drift::differences(d, &proton_core::sql::ddl(s, d), &files)
        }))
    }
}

fn facts(app: &App) -> Result<Facts> {
    let open = app.open();
    let problems = open.project.as_ref().map_or(&[][..], |p| &p.diagnostics);
    let mut facts = Facts {
        problems: problems.len() + usize::from(open.error.is_some()),
        problem: (open.error.clone())
            .or_else(|| problems.first().map(|d| d.message.clone()))
            .unwrap_or_default(),
        skip_ui: open.skips_ui(),
        ..Facts::default()
    };
    // Nothing more is known of sources that do not compile.
    let Ok((p, s)) = compiled(&open) else {
        return Ok(facts);
    };
    // The proofs, the access tests and what each role may do take a solver
    // each and need nothing of one another: side by side, they take as long
    // as the longest.
    let (proofs, cases, matrix, review, types) = std::thread::scope(|side| {
        let types = side.spawn(|| app.types(&open));
        let cases = side.spawn(|| app.cases(&open));
        let review = side.spawn(|| app.review(&open));
        let matrix = side.spawn(|| app.matrix(&open));
        let proofs = app.proofs(&open);
        (
            proofs,
            joined(cases.join()),
            joined(matrix.join()),
            joined(review.join()),
            joined(types.join()),
        )
    });
    // Without TypeScript nothing is known of them, which the code pane says.
    let types = types?;
    let types = types.iter().filter(|d| d.code == typecheck::WRONG);
    facts.types = types.clone().count();
    facts.type_problem = types.map(|d| d.message.clone()).next().unwrap_or_default();
    let proofs = proofs?;
    let of = |status| proofs.1.iter().filter(move |f| f.status == status);
    facts.refuted = of(Status::Refuted).count();
    facts.refuted_title = of(Status::Refuted)
        .next()
        .map(|f| f.title.clone())
        .unwrap_or_default();
    facts.undecided = of(Status::Unknown).count();
    facts.failing_tests = cases?.as_ref().as_ref().map_or(0, |r| r.failing());
    if let Some(review) = &*review? {
        facts.held = review.held.len();
        facts.held_text = (review.held.first())
            .map(|h| h.text.clone())
            .unwrap_or_default();
    }
    let m = migrations::load(&app.dir, s, open.database())?;
    facts.migrations = !m.files.is_empty();
    facts.changed = !m.up_to_date();
    if let Ok(Some(state)) = app.database(&open) {
        facts.database = true;
        facts.to_apply = state.pending.len();
    }
    facts.runs = p.runtime == Runtime::Atom;
    facts.running = app.heard().running();
    facts.screens = crate::ui::state(&open, &Rules::new(s, &*matrix?));
    Ok(facts)
}

/// What a thread gave back; its panic goes on here.
fn joined<T>(r: std::thread::Result<T>) -> T {
    r.unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// What to do next, and how each tab stands.
pub async fn next(State(app): Shared) -> Answer {
    work(app, |app| {
        let facts = facts(app)?;
        let step = facts.next();
        let tones: Vec<(Tab, next::Tone)> = Tab::ALL.map(|t| (t, facts.tone(t))).into();
        let tones: std::collections::HashMap<_, _> = tones.into_iter().collect();
        Ok(json!({ "step": step, "skippable": step.skippable(), "tones": tones }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Search {
    #[serde(default)]
    query: String,
}

/// The pages of the guide that hold the words, all of them without any.
pub async fn guide(axum::extract::Query(s): axum::extract::Query<Search>) -> Answer {
    let pages: Vec<Value> = proton_engine::studio::guide::matches(&s.query)
        .into_iter()
        .map(|(i, places)| {
            let page = &proton_engine::studio::guide::GUIDE[i];
            json!({
                "slug": page.slug,
                "section": page.section,
                "title": page.title,
                "about": page.about,
                "body": page.body,
                "places": places,
            })
        })
        .collect();
    Ok(Json(json!(pages)))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Migrating {
    /// Later changes go in the next one.
    Finish,
    Discard,
    Squash,
}

#[derive(Deserialize)]
pub struct How {
    #[serde(rename = "do")]
    what: Migrating,
    /// Lose what was written by hand.
    #[serde(default)]
    force: bool,
}

pub async fn migrating(State(app): Shared, Json(how): Json<How>) -> Answer {
    work(app, move |app| {
        let said = {
            let open = app.open();
            let (dir, s, d) = (&app.dir, compiled(&open)?.1, open.database());
            match how.what {
                Migrating::Finish => {
                    format!("{} is finished", proton_engine::draft::finish(dir, s, d)?)
                }
                Migrating::Discard => {
                    let file = proton_engine::draft::discard(dir, s, d, how.force)?;
                    format!("{file} is gone, and the model keeps its changes")
                }
                Migrating::Squash => match migrations::squash(dir, s, d, how.force)? {
                    Some(file) => format!(
                        "{file} replaces them all. A database that had the old ones starts over: \
                         reset it"
                    ),
                    None => "There is nothing to squash".into(),
                },
            }
        };
        app.reload();
        Ok(json!({ "said": said }))
    })
    .await
}

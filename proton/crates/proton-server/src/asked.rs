//! What the agent is asked for from the buttons of Studio, and what is next.
//! The words are Proton's: a page names the task.

use crate::api::{compiled, on, work, Answer, Shared};
use crate::App;
use anyhow::{bail, Context as _, Result};
use axum::extract::State;
use axum::Json;
use proton_core::schema::Runtime;
use proton_core::screens::Rules;
use proton_core::verify::Status;
use proton_engine::studio::next::{Facts, Tab};
use proton_engine::studio::{answers, asks, brief, database, drift, next};
use proton_engine::ui::settings::Settings;
use proton_engine::ui::test::{Report, Visit};
use proton_engine::{migrations, reset};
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
    BuildUi,
    FixUi,
    /// Notes left on the canvas.
    Notes {
        ids: Vec<u64>,
    },
    NewApp,
    FromSpec {
        files: Vec<String>,
        notes: Vec<String>,
    },
}

impl Task {
    /// The whole request, after a brief on the project as it stands.
    pub fn text(&self, app: &App) -> Result<String> {
        let open = app.open();
        let plugin = proton_engine::shared::plugin_dir();
        let d = open.database();
        let task = match self {
            Self::NewApp => return Ok(brief::new_app(&app.dir, &plugin)),
            Self::FromSpec { files, notes } => {
                let (files, notes) = (files.clone(), notes.clone());
                let taken = proton_engine::studio::spec::Taken { files, notes };
                return Ok(brief::from_spec(&app.dir, &plugin, &taken));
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
                asks::indexes(&reset::describe(&app.dir, d), &plans)
            }
            Self::FixCheck { id } => {
                let proofs = app.proofs(&open)?;
                let mut found = proofs.1.iter();
                asks::fix_check(found.find(|f| f.id == *id).context("no such check")?)
            }
            Self::BuildUi => {
                let schema = compiled(&open)?.1;
                proton_engine::ui::prepare(&app.dir, schema, &*app.matrix(&open)?)?;
                asks::build_ui(!Settings::load(&app.dir)?.dev.trim().is_empty())
            }
            Self::Notes { ids } => proton_engine::ui::notes::ask(&app.dir, ids)?,
            Self::FixUi => {
                let report = Report::load(&app.dir);
                let wrong: Vec<&Visit> = (report.visits.iter())
                    .filter(|v| !v.problems.is_empty())
                    .collect();
                asks::fix_ui(&wrong)
            }
        };
        let on = reset::describe(&app.dir, d);
        let project = open.project.as_ref();
        Ok(brief::request(
            &brief::brief(&app.dir, project, Some(&on)),
            &task,
        ))
    }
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
    let (proofs, cases, matrix) = std::thread::scope(|side| {
        let cases = side.spawn(|| app.cases(&open));
        let matrix = side.spawn(|| app.matrix(&open));
        let proofs = app.proofs(&open);
        (proofs, joined(cases.join()), joined(matrix.join()))
    });
    let proofs = proofs?;
    let of = |status| proofs.1.iter().filter(move |f| f.status == status);
    facts.refuted = of(Status::Refuted).count();
    facts.refuted_title = of(Status::Refuted)
        .next()
        .map(|f| f.title.clone())
        .unwrap_or_default();
    facts.undecided = of(Status::Unknown).count();
    facts.failing_tests = cases?.as_ref().as_ref().map_or(0, |r| r.failing());
    let m = migrations::load(&app.dir, s, open.database())?;
    facts.migrations = !m.files.is_empty();
    facts.changed = !m.up_to_date();
    facts.to_apply = on(app, |c| {
        let seeds = app.seed_sums(&open, c.dialect());
        database::state(c, &app.dir, &seeds)
    })
    .map_or(0, |s| s.pending.len());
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
        let tones: Vec<(Tab, next::Tone)> =
            [Tab::Design, Tab::Data, Tab::Access, Tab::Ui, Tab::Run]
                .map(|t| (t, facts.tone(t)))
                .into();
        let tones: std::collections::HashMap<_, _> = tones.into_iter().collect();
        Ok(json!({ "step": step, "skippable": step.skippable(), "tones": tones }))
    })
    .await
}

/// The questions of a new app, with the answers so far.
pub async fn new_app(State(app): Shared) -> Answer {
    work(app, |app| {
        let questions: Vec<Value> = (answers::QUESTIONS.iter())
            .map(|q| {
                json!({
                    "step": q.step,
                    "ask": q.ask,
                    "example": q.example,
                    "required": q.required,
                    "height": q.height,
                })
            })
            .collect();
        let a = answers::Answers::load(&app.dir);
        Ok(json!({
            "steps": answers::STEPS,
            "questions": questions,
            "parts": answers::PARTS,
            "answers": { "text": a.text, "parts": a.parts },
        }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Answered {
    text: [String; answers::QUESTIONS.len()],
    parts: [bool; answers::PARTS.len()],
}

pub async fn answer(State(app): Shared, Json(a): Json<Answered>) -> Answer {
    work(app, move |app| {
        let (text, parts) = (a.text, a.parts);
        answers::Answers { text, parts }.save(&app.dir)?;
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
pub struct Document {
    name: String,
}

/// Take a document into the project, for an app that begins from it.
pub async fn document(
    State(app): Shared,
    axum::extract::Query(of): axum::extract::Query<Document>,
    body: axum::body::Bytes,
) -> Answer {
    work(app, move |app| {
        // Its name alone: a document has no place of its own to say.
        let name = std::path::Path::new(&of.name).file_name();
        let name = name.context("a document needs a name")?;
        let name_s = name.to_string_lossy();
        anyhow::ensure!(!name_s.starts_with('.'), "`{name_s}` is hidden");
        let kind = std::path::Path::new(name).extension();
        let kind = kind.map(|k| k.to_string_lossy().to_lowercase());
        let kinds = proton_engine::studio::spec::KINDS;
        anyhow::ensure!(
            kind.is_some_and(|k| kinds.contains(&k.as_str())),
            "{name_s} is not a PDF, Markdown, Word (.docx) or text file"
        );
        let folder = app.dir.join(proton_engine::studio::spec::SPEC);
        std::fs::create_dir_all(&folder)?;
        let file = folder.join(name);
        std::fs::write(&file, &body)?;
        let taken = proton_engine::studio::spec::take(&app.dir, &[file])?;
        Ok(json!({ "files": taken.files, "notes": taken.notes }))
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
        .map(|i| {
            let page = &proton_engine::studio::guide::GUIDE[i];
            json!({ "slug": page.slug, "title": page.title, "body": page.body })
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

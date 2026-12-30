//! The app's own UI: its screens, how it should look, and what a browser
//! found of it. All of it is in files of the project, which others change too.

use crate::api::{compiled, work, Answer, Error, Shared};
use crate::{made, App};
use anyhow::{anyhow, ensure, Context as _, Result};
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use proton_core::screens::{fix_all, suggest, Level, Rules, Screens, FILE};
use proton_engine::run::compose::Runs;
use proton_engine::run::gateway;
use proton_engine::studio::next;
use proton_engine::studio::project::Open;
use proton_engine::studio::ready;
use proton_engine::studio::wizard::Asked;
use proton_engine::ui::canvas::As;
use proton_engine::ui::ideas::{self, Ideas};
use proton_engine::ui::looks::{FONTS, LAYOUTS, PALETTES};
use proton_engine::ui::settings::{Settings, DEVICES, STYLES};
use proton_engine::ui::test::{self, Report, SIGN_IN};
use proton_engine::ui::{edit, notes, theme};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// How far the UI is.
pub fn state(open: &Open, rules: &Rules) -> next::Screens {
    let plan = match open.screens() {
        Err(_) => return next::Screens::Broken(1),
        Ok(None) => return next::Screens::None,
        Ok(Some(plan)) => plan,
    };
    let schema = rules.schema;
    let found = proton_engine::ui::found(&open.dir, &plan, schema, rules);
    let problems = found.iter().filter(|f| f.level == Level::Problem).count();
    if problems > 0 {
        return next::Screens::Broken(problems);
    }
    if !Settings::load(&open.dir).is_ok_and(|s| !s.dev.trim().is_empty()) {
        return next::Screens::Planned;
    }
    let report = Report::load(&open.dir);
    match report.visits.iter().map(|v| v.problems.len()).sum() {
        0 if ready::stood(&made::screens(open, &plan, &report)) => next::Screens::Built,
        0 => next::Screens::Unchecked,
        n => next::Screens::Wrong(n),
    }
}

pub async fn ui(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let (p, schema) = compiled(&open)?;
        let matrix = app.matrix(&open)?;
        let rules = Rules::new(schema, &matrix);
        let (plan, error) = match open.screens() {
            Ok(plan) => (plan, None),
            Err(e) => (None, Some(e)),
        };
        let found: Vec<Value> = (plan.iter())
            .flat_map(|p| proton_engine::ui::found(&open.dir, p, schema, &rules))
            .map(|f| {
                json!({
                    "level": f.level,
                    "screen": f.screen,
                    "message": f.message,
                    "fix": f.fix.as_ref().map(|x| x.label()),
                })
            })
            .collect();
        let suggested = suggest(&rules, &p.operations);
        // Without a plan, of the screens there would be.
        let blind = match &plan {
            Some(p) => proton_engine::ui::blind(p, schema, &rules),
            None => proton_engine::ui::blind(&suggested, schema, &rules),
        };
        let report = Report::load(&open.dir);
        let made = plan.as_ref().map(|p| made::screens(&open, p, &report));
        let layouts: Vec<_> = LAYOUTS.iter().map(|l| (l.label, l.hint)).collect();
        let (settings, settings_error) = match Settings::load(&open.dir) {
            Ok(s) => (s, None),
            Err(e) => (Settings::default(), Some(format!("{e:#}"))),
        };
        Ok(json!({
            "error": error,
            "plan": plan.map(|p| p.screens),
            "suggested": suggested.screens,
            "people": rules.people(),
            "found": found,
            "settings": settings,
            "settings_error": settings_error,
            "offers": {
                "styles": STYLES,
                "devices": DEVICES,
                "palettes": *PALETTES,
                "fonts": *FONTS,
                "layouts": layouts,
            },
            "ideas": Ideas::load(&open.dir),
            "blind": blind,
            "report": report.visits,
            "made": made.unwrap_or_default(),
            "sign_in": SIGN_IN,
            "checking": *app.checking(),
            "skipped": open.skips_ui(),
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Change {
    /// Take one that the rules call for.
    Add { id: String },
    /// Leave one out.
    Remove { id: String },
}

impl Change {
    fn make(&self, plan: &mut Screens, suggested: Screens) -> Result<()> {
        match self {
            Self::Add { id } if plan.screens.iter().any(|s| s.id == *id) => {}
            Self::Add { id } => {
                let mut all = suggested.screens.into_iter();
                let s = all.find(|s| s.id == *id);
                plan.add(s.with_context(|| format!("no screen `{id}` is suggested"))?);
            }
            Self::Remove { id } => plan.remove(id),
        }
        Ok(())
    }
}

pub async fn change(State(app): Shared, Json(change): Json<Change>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let (p, schema) = compiled(&open)?;
        let matrix = app.matrix(&open)?;
        let suggested = suggest(&Rules::new(schema, &matrix), &p.operations);
        let _held = app.screens();
        // Broken files are someone's to mend, not ours to replace.
        let plan = open.screens().map_err(|e| anyhow!(e))?;
        // Until something is chosen, the plan is what the rules call for.
        let mut plan = plan.unwrap_or_else(|| suggested.clone());
        change.make(&mut plan, suggested)?;
        ensure!(
            !plan.screens.is_empty() || !Ideas::load(&app.dir).making,
            "the UI is being made: leave it a screen, or go back to the look first"
        );
        open.save(FILE, &plan.to_toml())?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

/// What a person chooses of the look; the rest of the file is the agent's.
#[derive(Deserialize)]
pub struct Look {
    style: Option<String>,
    color: Option<String>,
    accent: Option<String>,
    background: Option<String>,
    text: Option<String>,
    font: Option<String>,
    layout: Option<String>,
    device: Option<String>,
    notes: Option<String>,
}

pub async fn look(State(app): Shared, Json(look): Json<Look>) -> Answer {
    work(app, move |app| {
        let mut s = Settings::load(&app.dir)?;
        for (now, wanted) in [
            (&mut s.style, look.style),
            (&mut s.color, look.color),
            (&mut s.accent, look.accent),
            (&mut s.background, look.background),
            (&mut s.text, look.text),
            (&mut s.font, look.font),
            (&mut s.layout, look.layout),
            (&mut s.device, look.device),
            (&mut s.notes, look.notes),
        ] {
            if let Some(wanted) = wanted {
                *now = wanted;
            }
        }
        s.save(&app.dir)?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

/// Have a plan of screens that the rules allow: the one there is, mended, or
/// the one they call for.
pub fn plan(app: &App, open: &Open, rules: &Rules) -> Result<()> {
    let was = open.screens().map_err(|e| anyhow!(e))?;
    let operations = &compiled(open)?.0.operations;
    let mut plan = was.clone().unwrap_or_else(|| suggest(rules, operations));
    fix_all(&mut plan, rules);
    ensure!(
        !plan.screens.is_empty(),
        "every screen is left out: take one that the UI is to have"
    );
    if was.as_ref() != Some(&plan) {
        open.save(FILE, &plan.to_toml())?;
        app.tell("screens", Value::Null);
    }
    Ok(())
}

/// Let everyone in a tenant see it, which the UI needs.
pub async fn see_tenant(State(app): Shared) -> Answer {
    work(app, |app| {
        let file = proton_engine::ui::add_see_tenant(&app.dir, compiled(&app.open())?.1)?;
        app.reload();
        Ok(json!({ "file": file }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Agent {
    agent: String,
}

/// Ask an agent for questions and palettes that suit this app. Without them
/// there is still all that suits any.
pub async fn ideas(State(app): Shared, Json(by): Json<Agent>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let (p, schema) = compiled(&open)?;
        let matrix = app.matrix(&open)?;
        let screens = match open.screens() {
            Ok(Some(plan)) => plan,
            _ => suggest(&Rules::new(schema, &matrix), &p.operations),
        };
        let said = std::fs::read_to_string(app.dir.join(proton_engine::ui::ASKED));
        let prompt = ideas::ask(&said.unwrap_or_default(), &screens);
        let found = ideas::read(&crate::new_app::ask(&by.agent, &prompt, true)?)?;
        let now = Ideas::load(&app.dir);
        Ideas {
            asked: true,
            making: now.making,
            made: now.made,
            ..found
        }
        .save(&app.dir)?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
pub struct Picked {
    questions: Option<Vec<Asked>>,
    /// Wait no longer for the UI that is being made.
    #[serde(default)]
    stop: bool,
}

/// Keep what was picked.
pub async fn picked(State(app): Shared, Json(p): Json<Picked>) -> Answer {
    work(app, move |app| {
        let mut ideas = Ideas::load(&app.dir);
        ideas.questions = p.questions.unwrap_or(ideas.questions);
        ideas.making &= !p.stop;
        ideas.save(&app.dir)?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
pub struct Skip {
    skip: bool,
}

/// The plain UI that works, made without an agent.
pub async fn prepare(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let matrix = app.matrix(&open)?;
        proton_engine::ui::prepare(&app.dir, compiled(&open)?.1, &matrix)?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

pub async fn skip(State(app): Shared, Json(s): Json<Skip>) -> Answer {
    work(app, move |app| {
        app.open().skip_ui(s.skip).map_err(|e| anyhow!(e))?;
        app.tell("screens", Value::Null);
        Ok(Value::Null)
    })
    .await
}

/// Open each screen in a browser as a person of each role. The news say
/// where it is.
pub async fn check(State(app): Shared) -> Answer {
    work(app, |app| {
        {
            let mut checking = app.checking();
            ensure!(checking.is_none(), "it is being checked already");
            *checking = Some("starting".into());
        }
        app.tell("screens", Value::Null);
        // Also when it panics, or it would be checked for ever.
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            test::test(&app.dir, &[], Runs::Always, &|now| {
                *app.checking() = Some(now);
                app.tell("screens", Value::Null);
            })
        }));
        *app.checking() = None;
        app.tell("screens", Value::Null);
        let report = done.map_err(|_| anyhow!("the check stopped"))??;
        let problems: usize = report.visits.iter().map(|v| v.problems.len()).sum();
        Ok(json!({ "problems": problems }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Visited {
    screen: String,
    role: String,
}

/// What someone saw in the last check.
pub async fn picture(State(app): Shared, Query(of): Query<Visited>) -> Result<Response, Error> {
    let visits = Report::load(&app.dir).visits.into_iter();
    let mut pictures = visits.filter(|v| v.screen == of.screen && v.role == of.role);
    let file = pictures.find_map(|v| v.picture);
    let file = app.dir.join(file.context("there is no picture of it")?);
    // The report is a file like any other: it may not lead elsewhere.
    let file = file.canonicalize().context("the picture is gone")?;
    if !file.starts_with(app.dir.join(".proton")) || file.extension().is_none_or(|e| e != "png") {
        return Err(anyhow!("the report names no picture of this project").into());
    }
    let bytes = tokio::fs::read(file).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

#[derive(Deserialize)]
pub struct Eyes {
    role: Option<String>,
    person: Option<String>,
}

/// Every screen on the canvas, as a role or a person sees it: each at its
/// address behind the canvas's gateway, signed in as them.
pub async fn canvas(State(app): Shared, Query(of): Query<Eyes>) -> Answer {
    work(app, move |app| {
        let who = match (of.person, of.role) {
            (Some(person), _) => As::Person(person),
            (None, role) => As::Role(role.context("whose screens?")?),
        };
        let (url, token, web) = {
            let heard = app.heard();
            let (url, token) = heard.canvas.clone().context("the app's UI does not run")?;
            let proton_engine::studio::run::Web::Ready(web) = &heard.web else {
                anyhow::bail!("the app's UI does not run");
            };
            (url, token, web.clone())
        };
        let board = proton_engine::ui::canvas::board(&app.dir, &web, &who)?;
        let device = Settings::load(&app.dir)
            .map(|s| s.device)
            .unwrap_or_default();
        let size = match device.as_str() {
            "phone" => [390, 844],
            _ => [1280, 800],
        };
        let who = board.person.as_ref().map(|p| &p.identifier);
        let screens: Vec<Value> = (board.screens.iter())
            .map(|t| {
                let src = match (&t.path, who) {
                    (Some(path), Some(who)) => Some(gateway::sign_in_url(&url, who, path)),
                    _ => None,
                };
                json!({ "id": t.id, "title": t.title, "src": src, "why": t.why })
            })
            .collect();
        Ok(json!({
            "token": token,
            "size": size,
            "tailwind": proton_engine::ui::tailwind(&app.dir),
            "person": board.person,
            "screens": screens,
        }))
    })
    .await
}

#[derive(Deserialize)]
pub struct At {
    /// A mark: `src/pages/items.tsx:12:4`, under `ui/`.
    at: String,
}

/// The file of a marked element: the lines about it, to see what pointing at
/// it means, and all of it, to work a change out from.
pub async fn source(State(app): Shared, Query(of): Query<At>) -> Answer {
    work(app, move |app| {
        let (_, line) = mark(&of.at).context("the mark names no place")?;
        // A mark comes from the page: it may not lead out of the UI's source.
        let (file, text) = edit::source(&app.dir, &of.at)?;
        let lines: Vec<&str> = text.lines().collect();
        let from = line.saturating_sub(4);
        let to = (line + 3).min(lines.len());
        Ok(json!({
            "file": file,
            "line": line,
            "from": from + 1,
            "lines": lines.get(from..to).unwrap_or_default(),
            "text": text,
        }))
    })
    .await
}

/// The file and line of a mark.
fn mark(at: &str) -> Option<(&str, usize)> {
    let (rest, _column) = at.rsplit_once(':')?;
    let (file, line) = rest.rsplit_once(':')?;
    Some((file, line.parse().ok()?))
}

/// The notes on the canvas.
pub async fn notes(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(notes::load(&app.dir)?))).await
}

pub async fn note(State(app): Shared, Json(note): Json<notes::Note>) -> Answer {
    work(app, move |app| {
        let note = notes::add(&app.dir, note)?;
        app.tell("notes", Value::Null);
        Ok(json!(note))
    })
    .await
}

#[derive(Deserialize)]
pub struct Said {
    text: String,
}

pub async fn change_note(
    State(app): Shared,
    Path(id): Path<u64>,
    Json(said): Json<Said>,
) -> Answer {
    work(app, move |app| {
        notes::change(&app.dir, id, &said.text)?;
        app.tell("notes", Value::Null);
        Ok(Value::Null)
    })
    .await
}

pub async fn remove_note(State(app): Shared, Path(id): Path<u64>) -> Answer {
    work(app, move |app| {
        notes::remove(&app.dir, id)?;
        app.tell("notes", Value::Null);
        Ok(Value::Null)
    })
    .await
}

/// The file a change went to, and how many can be undone and done again.
fn written(dir: &std::path::Path, file: String) -> Value {
    let (undoable, redoable) = edit::steps(dir);
    json!({ "file": file, "undoable": undoable, "redoable": redoable })
}

/// The values that the whole UI is drawn with.
pub async fn theme(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(theme::load(&app.dir)?))).await
}

/// Give some of them others, by name.
pub async fn change_theme(
    State(app): Shared,
    Json(values): Json<BTreeMap<String, String>>,
) -> Answer {
    work(app, move |app| {
        let file = theme::write(&app.dir, &values)?;
        Ok(written(&app.dir, file))
    })
    .await
}

/// After a step back or forth: when it was the theme's, the settings follow.
fn stepped(dir: &std::path::Path, file: String) -> Result<Value> {
    if file.ends_with(".css") {
        theme::tell(dir)?;
    }
    Ok(written(dir, file))
}

/// Write changes made on the canvas into the UI's source, all or none.
pub async fn edit(State(app): Shared, Json(changes): Json<Vec<edit::Change>>) -> Answer {
    work(app, move |app| {
        let file = edit::write(&app.dir, &changes)?;
        Ok(written(&app.dir, file))
    })
    .await
}

pub async fn undo_edit(State(app): Shared) -> Answer {
    work(app, |app| {
        let file = edit::undo(&app.dir)?;
        stepped(&app.dir, file)
    })
    .await
}

pub async fn redo_edit(State(app): Shared) -> Answer {
    work(app, |app| {
        let file = edit::redo(&app.dir)?;
        stepped(&app.dir, file)
    })
    .await
}

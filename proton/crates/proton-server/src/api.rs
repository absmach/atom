//! The calls. Those that work do so on a thread that may block.

use crate::{asked, cloud, design, files, made, new_app, terminal, turns, ui, App};
use anyhow::{anyhow, bail, ensure, Context as _, Result};
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use proton_core::access::Ask;
use proton_core::cases;
use proton_core::explore::listed;
use proton_core::project::Project;
use proton_core::screens::Rules;
use proton_core::sql::Dialect;
use proton_core::Schema;
use proton_engine::db::Conn;
use proton_engine::explore::{self, Refusal, Refused};
use proton_engine::run::database::{Person, PASSWORD};
use proton_engine::run::{self, gateway, Options, Runner};
use proton_engine::studio::project::Open;
use proton_engine::studio::run::{Console, Web};
use proton_engine::studio::{checks, data, database, operations as code, recent, why};
use proton_engine::update::{studios, Progress};
use proton_engine::{explain, reset, update};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt as _};

pub struct Error(anyhow::Error);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        // What was asked for was worked out from what a file no longer says.
        let (status, code) = if self.0.is::<proton_engine::kept::Stale>() {
            (StatusCode::CONFLICT, "CONFLICT")
        } else if self.0.is::<run::call::Unanswered>() {
            (StatusCode::GATEWAY_TIMEOUT, "NO_ANSWER")
        } else {
            (StatusCode::BAD_REQUEST, "BAD_REQUEST")
        };
        let why = json!({ "error": format!("{:#}", self.0), "code": code });
        (status, Json(why)).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

pub type Answer = Result<Json<Value>, Error>;
pub type Shared = State<Arc<App>>;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/events", get(events))
        .route("/project", get(project))
        .route("/projects", get(projects).post(open_project))
        .route("/files", get(read_file).put(write_file))
        .route("/studio/view", get(view).put(keep_view))
        .route("/design", get(design::design).post(design::change))
        .route("/ui", get(ui::ui).put(ui::look))
        .route("/ui/screens", post(ui::change))
        .route("/ui/prepare", post(ui::prepare))
        .route("/ui/skip", put(ui::skip))
        .route("/ui/check", post(ui::check))
        .route("/ui/picture", get(ui::picture))
        .route("/ui/canvas", get(ui::canvas))
        .route("/ui/source", get(ui::source))
        .route("/ui/ideas", post(ui::ideas).put(ui::picked))
        .route("/ui/see-tenant", post(ui::see_tenant))
        .route("/ui/notes", get(ui::notes).post(ui::note))
        .route("/ui/edit", post(ui::edit))
        .route("/ui/theme", get(ui::theme).post(ui::change_theme))
        .route("/ui/edit/undo", post(ui::undo_edit))
        .route("/ui/edit/redo", post(ui::redo_edit))
        .route(
            "/ui/notes/{id}",
            put(ui::change_note).delete(ui::remove_note),
        )
        .route("/next", get(asked::next))
        .route("/review", get(review))
        .route("/release", get(release))
        .route("/cloud", get(cloud::state))
        .route("/cloud/login", post(cloud::login).delete(cloud::logout))
        .route("/cloud/apps", get(cloud::apps))
        .route("/cloud/connect", post(cloud::connect))
        .route("/cloud/commit", post(cloud::commit))
        .route("/cloud/push", post(cloud::push))
        .route("/update", get(newest).post(update).put(not_now))
        .route("/update/progress", get(updating))
        .route("/review/accept", post(accept))
        .route("/questions", get(asked::questions))
        .route("/new-app", get(new_app::get).put(new_app::put))
        .route("/new-app/parts", get(made::parts))
        .route("/new-app/example", post(new_app::example))
        .route("/new-app/questions", post(new_app::questions))
        .route("/new-app/plan", post(new_app::plan))
        .route(
            "/new-app/document",
            post(new_app::document)
                .delete(new_app::forget)
                .layer(DefaultBodyLimit::max(64 << 20)),
        )
        .route("/guide", get(asked::guide))
        .route("/checks", get(proofs))
        .route("/matrix", get(matrix))
        .route("/types", get(types))
        .route("/operations", get(operations))
        .route("/operations/records", post(records))
        .route("/operations/call", post(call))
        .route("/tests", get(tests))
        .route("/tests/answers", post(answers))
        .route("/tests/calls", get(calls))
        .route("/tests/case", post(save_case))
        .route("/explain", post(explained))
        .route("/data", get(of_data))
        .route("/migrations", post(migrate).put(asked::migrating))
        .route("/migrations/differences", get(asked::differences))
        .route("/kind", put(set_kind))
        .route("/database", get(tables))
        .route("/database/query", post(query))
        .route("/database/access", post(access))
        .route("/database/state", get(state))
        .route("/database/open", post(open))
        .route("/database/apply", post(apply))
        .route("/database/seed", post(seed))
        .route("/database/rows", post(rows))
        .route("/database/reset", post(start_over))
        .route("/database/plans", get(plans))
        .route("/run", get(running).post(start).delete(stop))
        .route("/run/log", get(log))
        .route("/run/reset", post(rerun))
        .route("/run/ui", post(show))
        .route("/run/services", post(services))
        .route(
            "/turns",
            get(turns::list).post(turns::ask).delete(turns::stop),
        )
        .route("/turns/{id}/accept", post(turns::accept))
        .route("/turns/{id}/undo", post(turns::undo))
        .route("/tasks", get(asked::left).post(asked::leave))
        .route(
            "/tasks/{id}",
            put(asked::leave_again).delete(asked::take_back),
        )
        .route("/outside", get(asked::outside))
        .route("/terminals", get(terminal::list).post(terminal::start))
        .route("/terminals/ask", post(terminal::ask))
        .route("/terminals/{id}", delete(terminal::stop))
        .route("/terminals/{id}/socket", get(terminal::attach))
}

/// What an embedded Studio answers: what the project says, the checks on it,
/// and the rows of its database. What changes its files, makes or wipes its
/// database, or runs an agent, a terminal or the app is not there to ask: all
/// of that belongs to the program Studio is part of.
pub fn embedded() -> Router<Arc<App>> {
    Router::new()
        .route("/events", get(events))
        .route("/project", get(project))
        .route("/files", get(read_file))
        .route("/studio/view", get(view).put(keep_view))
        .route("/design", get(design::design))
        .route("/checks", get(proofs))
        .route("/matrix", get(matrix))
        .route("/operations", get(operations))
        .route("/tests", get(tests))
        .route("/tests/answers", post(answers))
        .route("/explain", post(explained))
        .route("/database", get(tables))
        .route("/database/query", post(query))
        .route("/database/access", post(access))
        .route("/database/state", get(state))
        .fallback(|| async { StatusCode::NOT_FOUND })
}

/// Answer with what `work` gives, on a thread that may block.
pub async fn work<T: Serialize + Send + 'static>(
    app: Arc<App>,
    work: impl FnOnce(&Arc<App>) -> Result<T> + Send + 'static,
) -> Answer {
    let done = tokio::task::spawn_blocking(move || {
        Ok::<_, anyhow::Error>(serde_json::to_value(work(&app)?)?)
    });
    let done = done.await;
    crate::WORKED.notify_one();
    Ok(Json(done??))
}

pub fn compiled(open: &Open) -> Result<(&Project, &Schema)> {
    let p = open.project.as_ref();
    let p = p.with_context(|| open.error.clone().unwrap_or("no project".into()))?;
    let s = p.schema.as_ref().context("the sources do not compile")?;
    Ok((p, s))
}

/// What changed, as it does.
async fn events(State(app): Shared) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let news = BroadcastStream::new(app.news.subscribe()).map(|news| {
        // One that fell behind reads everything again.
        let news = news.unwrap_or_else(|_| json!({ "what": "all", "more": null }));
        Ok(Event::default().data(news.to_string()))
    });
    Sse::new(news).keep_alive(KeepAlive::default())
}

async fn project(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let p = open.project.as_ref();
        Ok(json!({
            "dir": open.dir,
            "name": open.dir.file_name().map(|n| n.to_string_lossy()),
            "version": open.version,
            "error": open.error,
            "empty": open.is_empty(),
            "database": open.database(),
            "runtime": p.map(|p| p.runtime),
            "skips_ui": open.skips_ui(),
            "embedded": app.embedded,
            "diagnostics": p.map(|p| &p.diagnostics),
            // What Atom in production refuses the app for, which a run lets
            // pass: each with the optional feature it is part of, if any.
            "production": p.and_then(|p| p.schema.as_ref()).map(|s| {
                proton_core::atom::for_production(s)
                    .into_iter()
                    .map(|r| {
                        json!({
                            "model": r.model,
                            "action": r.action,
                            "guards": r.guards,
                            "feature": r.feature(),
                        })
                    })
                    .collect::<Vec<_>>()
            }),
            "schema": open.schema(),
            "inputs": open.inputs(),
        }))
    })
    .await
}

/// The projects opened lately, where there are windows to open them in.
async fn projects(State(app): Shared) -> Answer {
    let recent = match app.windows {
        Some(_) => recent::recent(),
        None => Vec::new(),
    };
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let recent: Vec<Value> = recent
        .iter()
        .filter(|dir| **dir != app.dir)
        .map(|dir| json!({ "dir": dir, "label": recent::label(dir, home.as_deref()) }))
        .collect();
    Ok(Json(
        json!({ "windows": app.windows.is_some(), "recent": recent }),
    ))
}

#[derive(Deserialize)]
struct Other {
    /// One of the projects opened lately; without it, the person chooses.
    dir: Option<std::path::PathBuf>,
    /// The person chooses a folder for a new app.
    #[serde(default)]
    new: bool,
    /// In a window of its own, and this one stays.
    #[serde(default)]
    beside: bool,
    /// The person was told what stops here.
    #[serde(default)]
    sure: bool,
}

/// Open another project, unless something works here that would stop with
/// this one: then that is the answer, for the person to decide.
async fn open_project(State(app): Shared, Json(other): Json<Other>) -> Answer {
    work(app, move |app| {
        let windows = app.windows.as_ref().context("there are no windows here")?;
        let unknown = |dir| !recent::recent().contains(dir);
        ensure!(
            !other.dir.as_ref().is_some_and(unknown),
            "only a project opened lately"
        );
        ensure!(
            !(other.new && other.dir.is_some()),
            "the person chooses where a new app goes"
        );
        let mut stops = Vec::new();
        if !other.beside && !other.sure {
            stops.extend(app.runner().is_some().then_some("app"));
            stops.extend(app.agent_works().then_some("agent"));
        }
        if stops.is_empty() {
            match other.dir {
                None if other.new => windows.create(other.beside),
                None => windows.choose(other.beside),
                Some(dir) => windows.open(dir, other.beside),
            }
        }
        Ok(json!({ "stops": stops }))
    })
    .await
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn read_file(State(app): Shared, Query(f): Query<Named>) -> Answer {
    work(app, move |app| {
        Ok(json!({ "text": files::read(&app.dir, &f.name)?, "name": f.name }))
    })
    .await
}

#[derive(Deserialize)]
struct File {
    name: String,
    text: String,
    /// What the file says as the change was made from; none, a new file.
    /// Written only while it still says that.
    #[serde(default)]
    was: Option<String>,
}

async fn write_file(State(app): Shared, Json(f): Json<File>) -> Answer {
    work(app, move |app| {
        files::write(&app.dir, &f.name, &f.text, f.was.as_deref())?;
        app.reload();
        Ok(json!({ "name": f.name }))
    })
    .await
}

/// How Studio was left on this project: the page, the role on the canvas and
/// which panes show. Kept with the project, since each run of Studio is at
/// another address, whose page keeps nothing of the last.
const VIEW: &str = ".proton/studio.json";

async fn view(State(app): Shared) -> Answer {
    work(app, |app| {
        let kept: Option<Value> = proton_engine::kept::load(&app.dir.join(VIEW))
            .ok()
            .flatten();
        Ok(kept.filter(Value::is_object).unwrap_or_else(|| json!({})))
    })
    .await
}

async fn keep_view(State(app): Shared, Json(view): Json<Value>) -> Answer {
    work(app, move |app| {
        anyhow::ensure!(view.is_object(), "a view is an object");
        let bytes = serde_json::to_vec(&view)?;
        anyhow::ensure!(bytes.len() <= 16 * 1024, "a view is small");
        proton_engine::kept::replace(&app.dir.join(VIEW), &bytes)?;
        Ok(Value::Null)
    })
    .await
}

async fn proofs(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let (solver, findings) = &*app.proofs(&open)?;
        Ok(json!({ "solver": solver, "findings": findings }))
    })
    .await
}

/// What changed in who may do what since a person last agreed to it.
async fn review(State(app): Shared) -> Answer {
    work(app, |app| {
        let working = app.agent_works();
        Ok(json!({ "working": working, "review": *app.review(&app.open())? }))
    })
    .await
}

#[derive(Deserialize)]
struct Seen {
    /// Of the review that was shown.
    id: String,
}

async fn accept(State(app): Shared, Json(seen): Json<Seen>) -> Answer {
    work(app, move |app| app.accept(&seen.id)).await
}

#[derive(Deserialize)]
struct Since {
    base: String,
}

/// Whether the project may go out, compared with a Git revision.
async fn release(State(app): Shared, Query(of): Query<Since>) -> Answer {
    work(app, move |app| {
        proton_engine::release::report(&app.dir, Some(&of.base), false, None)
    })
    .await
}

/// Whether a newer release of Studio is out. A page asks by itself, so
/// `ATOM_UPDATE_CHECK=off` keeps it from asking GitHub.
async fn newest(State(app): Shared) -> Answer {
    work(app, |app| {
        if std::env::var_os("ATOM_UPDATE_CHECK").is_some_and(|v| v == "off") {
            return Ok(Value::Null);
        }
        let found = update::find()?;
        let later = found.newest.as_deref().is_some_and(update::is_later);
        Ok(json!({ "found": found, "later": later, "windows": app.windows.is_some() }))
    })
    .await
}

#[derive(Deserialize)]
struct Update {
    version: String,
}

/// The person was told, and does not want it now.
async fn not_now(State(app): Shared, Json(of): Json<Update>) -> Answer {
    work(app, move |_| update::later(&of.version)).await
}

/// Install the release a person agreed to in place of this one. Then every
/// open Studio closes, this one last; a window comes back in the new version.
async fn update(State(app): Shared, Json(to): Json<Update>) -> Answer {
    work(app, move |app| {
        {
            let mut now = app.updating();
            ensure!(now.is_none(), "an update is under way");
            *now = Some(Progress::step("Looking for the release"));
        }
        let done = install(app, &to.version);
        // One that failed can be tried again; after the other this one closes.
        if done.is_err() {
            *app.updating() = None;
        }
        done
    })
    .await
}

fn install(app: &App, version: &str) -> Result<Value> {
    let alone = update::alone()?;
    let found = update::find()?;
    ensure!(
        found.newest.as_deref() == Some(version),
        "{version} is not the newest release any more"
    );
    let mut said = update::install_quietly(&alone, version, |now| {
        *app.updating() = Some(now.clone());
    })?;
    *app.updating() = Some(Progress::step("Closing every open Studio"));
    for pid in studios::close(&alone.prefix) {
        said += &format!("\nstill open: close it yourself (process {pid})");
    }
    if app.windows.is_some() {
        let window = alone.prefix.join("bin").join(studios::WINDOW);
        studios::start_after(std::process::id(), &window, &app.dir)?;
    }
    studios::close_this();
    // Held until this one has ended: it would end in the middle of another.
    std::mem::forget(alone);
    Ok(json!({ "said": said }))
}

/// How far the update is; nothing while there is none.
async fn updating(State(app): Shared) -> Answer {
    Ok(Json(json!(*app.updating())))
}

async fn matrix(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let matrix = app.matrix(&open)?;
        let said = Rules::new(compiled(&open)?.1, &matrix).said();
        Ok(json!({ "roles": matrix.roles, "cells": matrix.cells, "said": said }))
    })
    .await
}

/// What is wrong with the types of the app's code; nothing yet of sources
/// that do not compile.
async fn types(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        if compiled(&open).is_err() {
            return Ok(json!([]));
        }
        Ok(json!(*app.types(&open)?))
    })
    .await
}

/// The app's own operations and hooks, and the settings of their code.
async fn operations(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let (p, s) = compiled(&open)?;
        let matrix = app.matrix(&open)?;
        let shown = code::shown(&p.operations, &p.jobs, s, &matrix, &Rules::new(s, &matrix));
        Ok(json!({
            "operations": shown, "hooks": p.hooks, "settings": p.settings,
            // What a server of the app's own does.
            "jobs": code::runs(&p.jobs, None),
        }))
    })
    .await
}

impl App {
    /// Where the app answers, for a call as `who`: one of the people it has
    /// said it has.
    fn answers(&self, who: &str) -> Result<u16> {
        let heard = self.heard();
        let Some(run::Event::Running(url)) = &heard.state else {
            bail!("the app does not run as the project is now");
        };
        ensure!(
            heard.people.iter().any(|p| p.identifier == who),
            "the app has nobody called {who}"
        );
        run::http::port(url)
    }
}

#[derive(Deserialize)]
struct Of {
    #[serde(flatten)]
    caller: run::call::Caller,
    model: String,
    #[serde(default)]
    search: String,
}

/// The records an operation can be tried on, as a person sees them.
async fn records(State(app): Shared, Json(of): Json<Of>) -> Answer {
    work(app, move |app| {
        let port = app.answers(&of.caller.who)?;
        let model = compiled(&app.open())?.1.models.get(&of.model).cloned();
        let model = model.context("no such model")?;
        run::call::records(port, &of.caller, &model, &of.search)
    })
    .await
}

#[derive(Deserialize)]
struct Call {
    #[serde(flatten)]
    caller: run::call::Caller,
    operation: String,
    id: String,
    /// As it was typed: a page's numbers would round the large ones.
    typed: BTreeMap<String, String>,
    retry_key: String,
}

/// Try an operation on the running app.
async fn call(State(app): Shared, Json(of): Json<Call>) -> Answer {
    work(app, move |app| {
        let port = app.answers(&of.caller.who)?;
        let input = {
            let open = app.open();
            let mut all = compiled(&open)?.0.operations.iter();
            let operation = all.find(|o| o.name == of.operation);
            run::call::input(operation.context("no such operation")?, &of.typed)?
        };
        let why = || {
            let named = format!("the operation `{}`", of.operation);
            let heard = app.heard();
            heard.log.last(&named).cloned()
        };
        let before = why();
        let done = run::call::call(
            port,
            &of.caller,
            &of.operation,
            &of.id,
            input,
            &of.retry_key,
        );
        // It may have written, whatever it answered.
        app.tell("database", Value::Null);
        let Err(e) = done else { return done };
        if e.to_string() != run::call::BROKEN {
            return Err(e);
        }
        // The log comes a moment after the answer.
        for _ in 0..20 {
            match why().filter(|now| before.as_ref() != Some(now)) {
                Some(line) => {
                    let said = line
                        .split_once("internal error: ")
                        .map_or(&*line, |(_, w)| w);
                    bail!("{e}. {said}");
                }
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        Err(e.context("the app's log says why"))
    })
    .await
}

async fn tests(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let (p, s) = compiled(&open)?;
        let (Some(suite), Some(run)) = (&p.suite, &*app.cases(&open)?) else {
            return Ok(json!({ "missing": checks::why_no_cases(p) }));
        };
        let callers = why::callers(s, &suite.world);
        let tenants = why::tenants(s, &suite.world);
        let ok: Vec<bool> = (0..run.results.len()).map(|i| run.ok(i)).collect();
        Ok(json!({
            "ok": ok,
            "failing": run.failing(),
            "calls": suite.calls.len(),
            "run": run,
            "callers": callers,
            "tenants": tenants,
        }))
    })
    .await
}

/// The calls of the tests, which Atom makes: apart from the cases, which need
/// no container.
async fn calls(State(app): Shared) -> Answer {
    work(app, |app| Ok(json!(*app.calls(&app.open())?))).await
}

#[derive(Deserialize)]
struct Asker {
    /// `human:10`.
    caller: String,
    tenant: Option<i64>,
}

/// What a caller of the test data may do with each of its records.
async fn answers(State(app): Shared, Json(who): Json<Asker>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let (p, s) = compiled(&open)?;
        let suite = p.suite.as_ref().context("there is no test data")?;
        let req = cases::request(s, &suite.world, &who.caller, who.tenant, suite.now)
            .context("no such caller")?;
        Ok(json!(why::answers(s, &suite.world, &req, who.tenant)))
    })
    .await
}

/// A record's number in the test data, or its id in the database.
#[derive(Deserialize)]
#[serde(untagged)]
enum Key {
    Number(i64),
    Id(String),
}

impl Key {
    fn number(&self) -> Result<i64> {
        match self {
            Key::Number(n) => Ok(*n),
            Key::Id(id) => explore::number_of(id)
                .context("tests know only records from seeds, and this one was made in the app"),
        }
    }
}

#[derive(Deserialize)]
struct NewCase {
    /// `human:10`, or its id in the database.
    caller: String,
    tenant: Option<Key>,
    model: String,
    id: Key,
    action: String,
    field: Option<String>,
    expect: bool,
}

/// Keep an answer as a test. One from the database must be the answer on
/// the test data too, or the test would fail from the start.
async fn save_case(State(app): Shared, Json(c): Json<NewCase>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let (p, s) = compiled(&open)?;
        let suite = p
            .suite
            .as_ref()
            .ok_or_else(|| anyhow!(checks::why_no_cases(p)))?;
        let world = &suite.world;
        let (tenant, id) = (c.tenant.map(|t| t.number()).transpose()?, c.id.number()?);
        let known = why::callers(s, world).into_iter().map(|(name, _)| name);
        let caller = match explore::number_of(&c.caller) {
            None => known.into_iter().find(|name| *name == c.caller),
            Some(n) => known
                .into_iter()
                .find(|name| name.ends_with(&format!(":{n}"))),
        };
        let share = "Put `seeds = true` in access.tests.toml to test with the seeds' records.";
        let caller =
            caller.with_context(|| format!("The test data has no such caller. {share}"))?;
        ensure!(
            world
                .records
                .get(&c.model)
                .is_some_and(|r| r.contains_key(&id)),
            "The test data has no {}#{id}. {share}",
            c.model
        );
        let target = explain::target(s, &c.model, &c.action, c.field)?;
        if matches!(c.id, Key::Id(_)) {
            let req = cases::request(s, world, &caller, tenant, suite.now).context("no caller")?;
            let (there, _) = why::decide(s, world, &req, &c.model, id, &target);
            ensure!(
                there.allowed == c.expect,
                "The answer on the test data is another: its records differ from the database's."
            );
        }
        why::save_case(
            &open,
            &why::case(&caller, tenant, &c.model, id, &target, c.expect),
        )?;
        app.reload();
        Ok(json!({ "caller": caller, "id": id }))
    })
    .await
}

async fn explained(State(app): Shared, Json(ask): Json<explain::Ask>) -> Answer {
    work(app, |app| {
        let open = app.open();
        let (p, s) = compiled(&open)?;
        explain::explain(s, &p.suite.clone().unwrap_or_default(), ask)
    })
    .await
}

#[derive(Deserialize)]
struct Role {
    role: Option<String>,
}

async fn of_data(State(app): Shared, Query(of): Query<Role>) -> Answer {
    work(app, move |app| {
        data::load(&app.open(), of.role.as_deref()).map_err(|e| anyhow!(e))
    })
    .await
}

async fn migrate(State(app): Shared) -> Answer {
    work(app, |app| {
        let wrote = {
            let open = app.open();
            data::generate(&app.dir, compiled(&open)?.1, open.database())?
        };
        app.reload();
        Ok(json!({ "wrote": wrote }))
    })
    .await
}

#[derive(Deserialize)]
struct Kind {
    database: Dialect,
}

async fn set_kind(State(app): Shared, Json(k): Json<Kind>) -> Answer {
    work(app, move |app| {
        app.open().set_database(k.database)?;
        app.reload();
        *app.conn() = None;
        app.touched();
        Ok(Value::Null)
    })
    .await
}

/// Work on the project's database as it is; none is made for it.
pub fn on<T>(app: &App, work: impl FnOnce(&mut Conn) -> T) -> Result<T> {
    let mut held = app.conn();
    if held.is_none() {
        *held = reset::find(&app.dir, app.open().database())?;
    }
    let c = held.as_mut().context("the project has no database yet")?;
    Ok(work(c))
}

/// As [`on`], then say that the database is another.
fn change<T>(app: &App, work: impl FnOnce(&mut Conn) -> Result<T>) -> Result<T> {
    let done = on(app, work)?;
    app.touched();
    done
}

async fn tables(State(app): Shared) -> Answer {
    work(app, |app| {
        let (d, tables) = on(app, |c| (c.dialect(), explore::tables(c)))?;
        let open = app.open();
        Ok(listed(tables?, compiled(&open)?.1, d))
    })
    .await
}

async fn query(State(app): Shared, Json(q): Json<explore::Query>) -> Answer {
    work(app, move |app| {
        let (write, asked) = {
            let open = app.open();
            (q.write, on(app, |c| explore::ask(c, open.schema(), &q))?)
        };
        match asked {
            Ok(page) => {
                if write {
                    app.touched();
                }
                Ok(json!(page))
            }
            Err(Refused::Refusal(Refusal::Writes)) => Ok(json!({ "writes": true })),
            Err(Refused::Refusal(Refusal::Statement(why))) => Err(anyhow!(why)),
            Err(Refused::Broken(e)) => {
                // The next call opens it again.
                *app.conn() = None;
                Err(e)
            }
        }
    })
    .await
}

async fn access(State(app): Shared, Json(ask): Json<Ask>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let schema = compiled(&open)?.1;
        match on(app, |c| explore::access(c, schema, &ask))? {
            Ok(access) => Ok(access),
            Err(Refused::Refusal(Refusal::Statement(why))) => Err(anyhow!(why)),
            Err(Refused::Refusal(Refusal::Writes)) => unreachable!("it only asks"),
            Err(Refused::Broken(e)) => Err(e),
        }
    })
    .await
}

async fn state(State(app): Shared) -> Answer {
    work(app, |app| {
        let mut held = app.conn();
        let open = app.open();
        let d = open.database();
        if held.is_none() {
            *held = reset::find(&app.dir, d)?;
        }
        let of = held.as_mut();
        Ok(json!({
            "dialect": d,
            "about": reset::describe(d),
            "address": reset::address(&app.dir, d).ok().flatten(),
            "state": of.map(|c| database::state(c, &app.dir)),
        }))
    })
    .await
}

/// Open the database, first making and filling it when there is none.
async fn open(State(app): Shared) -> Answer {
    work(app, |app| {
        let d = app.open().database();
        let mut held = app.conn();
        *held = None;
        let (c, filled) = reset::open(&app.dir, d)?;
        *held = Some(c);
        drop(held);
        app.touched();
        Ok(json!({ "filled": filled.map(|f| f.summary()) }))
    })
    .await
}

async fn apply(State(app): Shared) -> Answer {
    work(app, |app| change(app, |c| database::apply(c, &app.dir))).await
}

async fn seed(State(app): Shared) -> Answer {
    work(app, |app| change(app, |c| database::load_new(c, &app.dir))).await
}

#[derive(Deserialize)]
struct More {
    table: String,
    count: usize,
}

async fn rows(State(app): Shared, Json(more): Json<More>) -> Answer {
    work(app, move |app| {
        let file = {
            let open = app.open();
            let s = compiled(&open)?.1;
            change(app, |c| {
                database::add_rows(c, &app.dir, s, &more.table, more.count)
            })?
        };
        Ok(json!({ "file": file }))
    })
    .await
}

/// Wipe, migrate and seed. A running app does so itself, as it has to stop.
async fn start_over(State(app): Shared) -> Answer {
    work(app, |app| {
        if let Some(runner) = &*app.runner() {
            *app.conn() = None;
            runner.reset();
            app.touched();
            return Ok(json!({ "said": "The app starts over with its database." }));
        }
        let d = app.open().database();
        let mut held = app.conn();
        *held = None;
        let (conn, said) = database::reset(&app.dir, d);
        *held = conn?;
        drop(held);
        app.touched();
        Ok(json!({ "said": said }))
    })
    .await
}

async fn plans(State(app): Shared) -> Answer {
    work(app, |app| {
        let open = app.open();
        let s = compiled(&open)?.1;
        on(app, |c| database::explain(c, s))?
    })
    .await
}

async fn running(State(app): Shared) -> Answer {
    work(app, |app| {
        let on = app.runner().is_some();
        let heard = app.heard();
        // The pages where each person signs in, with the form filled in.
        let to = |p: &Person| {
            json!({
                "app": match &heard.web {
                    Web::Ready(url) => Some(gateway::sign_in_url(url, &p.identifier, "/")),
                    _ => None,
                },
                "console": match &heard.console {
                    Console::Ready(url) => Some(run::sign_in_url(url, &p.identifier)),
                    _ => None,
                },
            })
        };
        let links: Vec<Value> = heard.people.iter().map(to).collect();
        Ok(json!({
            "on": on,
            "up": heard.up(),
            "heard": &*heard,
            "links": links,
            "password": PASSWORD,
        }))
    })
    .await
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    at: usize,
}

/// What the run printed, from line `at` on.
async fn log(State(app): Shared, Query(after): Query<After>) -> Answer {
    work(app, move |app| Ok(json!(app.heard().log.since(after.at)))).await
}

#[derive(Deserialize)]
struct Start {
    #[serde(default)]
    fresh: bool,
}

async fn start(State(app): Shared, Json(how): Json<Start>) -> Answer {
    work(app, move |app| app.run(how.fresh)).await
}

impl App {
    /// Run the app, unless it does.
    pub fn run(self: &Arc<Self>, fresh: bool) -> Result<()> {
        let mut runner = self.runner();
        if runner.is_none() {
            self.heard().start();
            let told = Arc::downgrade(self);
            let options = Options {
                fresh,
                // The person opened the project and runs it: all of it.
                compose: run::compose::Runs::Always,
                ..Options::default()
            };
            let started = Runner::start(&self.dir, options, move |e| {
                if let Some(app) = told.upgrade() {
                    app.hear(e);
                }
            });
            match started {
                Ok(started) => *runner = Some(started),
                // Said as any other failure to run, or it would be starting
                // for ever.
                Err(e) => {
                    self.hear(run::Event::Failed(format!("{e:#}")));
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

async fn stop(State(app): Shared) -> Answer {
    work(app, |app| {
        // Waits for Atom to end, which may still have something to say.
        let runner = app.runner().take();
        drop(runner);
        app.heard().state = None;
        app.tell("run", Value::Null);
        Ok(Value::Null)
    })
    .await
}

#[derive(Deserialize)]
struct Show {
    built: bool,
}

/// Show the app's UI built, or live.
async fn show(State(app): Shared, Json(how): Json<Show>) -> Answer {
    work(app, move |app| {
        let runner = app.runner();
        (runner.as_ref().context("the app does not run")?).show(how.built);
        Ok(Value::Null)
    })
    .await
}

/// Start the project's own services again.
async fn services(State(app): Shared) -> Answer {
    work(app, |app| {
        let runner = app.runner();
        (runner.as_ref().context("the app does not run")?).restart_services();
        Ok(Value::Null)
    })
    .await
}

async fn rerun(State(app): Shared) -> Answer {
    work(app, |app| {
        let runner = app.runner();
        runner.as_ref().context("the app does not run")?.reset();
        Ok(Value::Null)
    })
    .await
}

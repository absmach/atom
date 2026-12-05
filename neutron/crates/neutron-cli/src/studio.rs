//! `neutron studio`: a local server for the Studio UI. It reads the project
//! from disk on every request, writes files the UI saves, and pushes a
//! server-sent event whenever a file changes, so edits from an editor or an
//! agent show up immediately.

use crate::sandbox::Sandbox;
use anyhow::{Context, Result};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use neutron_core::cases;
use neutron_core::eval::Evaluator;
use neutron_core::policy::{Action, FieldAction, Target};
use neutron_core::project::{self, Project};
use neutron_core::sql::{self, Dialect};
use neutron_core::verify::Verifier;
use neutron_core::Schema;
use neutron_z3::Z3;
use notify::{RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Clone)]
struct App {
    dir: Arc<PathBuf>,
    changes: broadcast::Sender<String>,
}

struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("{:#}", self.0) })),
        )
            .into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(e.into())
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

/// Where the built Studio files are: `NEUTRON_STUDIO_DIR`, or the copy in
/// this repository.
fn ui_dir() -> PathBuf {
    std::env::var_os("NEUTRON_STUDIO_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/studio/build"))
}

pub async fn serve(dir: PathBuf, port: u16) -> Result<()> {
    let dir = dir
        .canonicalize()
        .with_context(|| format!("opening {}", dir.display()))?;
    let (tx, _) = broadcast::channel(16);
    let app = App {
        dir: Arc::new(dir.clone()),
        changes: tx.clone(),
    };
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove() {
                let names: Vec<String> = ev.paths.iter().map(|p| p.display().to_string()).collect();
                let _ = tx.send(names.join(","));
            }
        }
    })?;
    watcher.watch(&dir, RecursiveMode::Recursive)?;

    let ui = ui_dir();
    let api = Router::new()
        .route("/project", get(get_project))
        .route("/file", put(put_file))
        .route("/prove", post(prove))
        .route("/matrix", post(matrix))
        .route("/sql", get(get_sql))
        .route("/tests", post(tests))
        .route("/explain", post(explain))
        .route("/query", post(query))
        .route("/events", get(events))
        .with_state(app);
    let router = Router::new()
        .nest("/api", api)
        .fallback_service(ServeDir::new(&ui).fallback(ServeFile::new(ui.join("index.html"))));
    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    if !ui.join("index.html").exists() {
        eprintln!(
            "note: Studio UI is not built ({}); run `make build`. The API still works.",
            ui.display()
        );
    }
    println!(
        "Neutron Studio: http://{addr}  (project: {})",
        dir.display()
    );
    axum::serve(listener, router).await?;
    drop(watcher);
    Ok(())
}

fn load(app: &App) -> Result<Project> {
    Ok(project::load(&app.dir)?)
}

fn schema(p: &Project) -> Result<&Schema> {
    if !p.diagnostics.is_empty() {
        anyhow::bail!(
            "the project has {} problem(s); see diagnostics",
            p.diagnostics.len()
        );
    }
    p.schema.as_ref().context("no schema")
}

async fn blocking<F>(f: F) -> ApiResult
where
    F: FnOnce() -> Result<Value> + Send + 'static,
{
    let v = tokio::task::spawn_blocking(f).await??;
    Ok(Json(v))
}

async fn get_project(State(app): State<App>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let read = |n: &str| std::fs::read_to_string(app.dir.join(n)).ok();
        Ok(json!({
            "root": app.dir.display().to_string(),
            "sources": p.sources.iter().map(|s| json!({"name": s.name, "text": s.text})).collect::<Vec<_>>(),
            "props": read("access.props.cedar"),
            "tests": read("access.tests.toml"),
            "diagnostics": p.diagnostics,
            "schema": p.schema,
            "props_count": p.props.items.len(),
            "cases_count": p.suite.as_ref().map_or(0, |s| s.cases.len()),
        }))
    })
    .await
}

#[derive(Deserialize)]
struct FileBody {
    name: String,
    text: String,
}

async fn put_file(State(app): State<App>, Json(b): Json<FileBody>) -> ApiResult {
    let rel = Path::new(&b.name);
    let safe = rel
        .extension()
        .is_some_and(|e| e == "toml" || e == "cedar" || e == "cedarschema")
        && rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe {
        return Err(anyhow::anyhow!(
            "only .cedarschema, .cedar and .toml files inside the project can be written"
        )
        .into());
    }
    let path = app.dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, b.text)?;
    Ok(Json(json!({ "saved": b.name })))
}

async fn prove(State(app): State<App>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let z3 = Z3::default();
        let v = Verifier::new(s, &z3);
        let mut f = v.builtins();
        f.extend(v.properties(&p.props));
        Ok(json!({ "solver": neutron_core::smt::Solver::name(&z3), "findings": f }))
    })
    .await
}

async fn matrix(State(app): State<App>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        Ok(serde_json::to_value(
            Verifier::new(s, &Z3::default()).matrix(),
        )?)
    })
    .await
}

#[derive(Deserialize)]
struct SqlParams {
    dialect: Option<String>,
    #[serde(rename = "as")]
    as_role: Option<String>,
}

async fn get_sql(State(app): State<App>, Query(q): Query<SqlParams>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let d = q
            .dialect
            .as_deref()
            .and_then(Dialect::parse)
            .unwrap_or(Dialect::Postgres);
        let roles = q
            .as_role
            .filter(|r| !r.is_empty())
            .map(|r| s.role_closure(&[r]));
        let mut filters = Vec::new();
        for m in s.models.values().filter(|m| !m.access.is_empty()) {
            let mut targets: Vec<Target> = Action::ALL.into_iter().map(Target::Action).collect();
            for (f, rules) in &m.access.fields {
                for fa in rules.keys() {
                    targets.push(Target::Field(f.clone(), *fa));
                }
            }
            for t in targets {
                filters.push(json!({
                    "model": m.name,
                    "target": neutron_core::smt::target_label(&t),
                    "sql": sql::select(s, &m.name, &t, roles.as_ref(), d),
                }));
            }
        }
        Ok(json!({ "ddl": sql::ddl(s, d), "filters": filters }))
    })
    .await
}

async fn tests(State(app): State<App>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let Some(suite) = &p.suite else {
            return Ok(json!({ "results": [], "sql": [] }));
        };
        let results = cases::run(s, suite);
        let sb = Sandbox::new(s)?;
        sb.load(s, suite)?;
        let sqlr = sb.run(s, suite)?;
        Ok(json!({ "results": results, "sql": sqlr, "world": suite.world }))
    })
    .await
}

#[derive(Deserialize)]
struct ExplainBody {
    caller: String,
    tenant: Option<i64>,
    model: String,
    id: i64,
    action: String,
    field: Option<String>,
}

async fn explain(State(app): State<App>, Json(b): Json<ExplainBody>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let suite = p.suite.clone().unwrap_or_default();
        let req = cases::request(s, &suite.world, &b.caller, b.tenant, suite.now)
            .context("caller must look like user:10 or device:3")?;
        let a = Action::parse(&b.action).context("unknown action")?;
        anyhow::ensure!(
            s.models.contains_key(&b.model),
            "unknown model `{}`",
            b.model
        );
        let ev = Evaluator::new(s, &suite.world, &req);
        let target = match b.field.filter(|f| !f.is_empty()) {
            Some(f) => {
                let fa = if a == Action::Read {
                    FieldAction::Read
                } else {
                    FieldAction::Update
                };
                Target::Field(f, fa)
            }
            None => Target::Action(a),
        };
        let d = match &target {
            Target::Field(f, fa) => ev.decide_field(&b.model, f, *fa, b.id),
            Target::Action(a) => ev.decide(&b.model, *a, b.id),
        };
        let engine = neutron_core::cedar::Engine::new(s).map_err(anyhow::Error::msg)?;
        let ent = neutron_core::eval::Ent {
            model: b.model.clone(),
            id: b.id,
        };
        let cedar = engine.decide(s, &suite.world, &req, &ent, &target);
        Ok(json!({ "request": req, "decision": d, "cedar": cedar }))
    })
    .await
}

#[derive(Deserialize)]
struct QueryBody {
    sql: String,
}

async fn query(State(app): State<App>, Json(b): Json<QueryBody>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let sb = Sandbox::new(s)?;
        if let Some(suite) = &p.suite {
            sb.load(s, suite)?;
        }
        let (cols, rows) = sb.query(&b.sql)?;
        Ok(json!({ "columns": cols, "rows": rows }))
    })
    .await
}

async fn events(
    State(app): State<App>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(app.changes.subscribe())
        .filter_map(|m| m.ok())
        .map(|m| Ok(Event::default().event("change").data(m)));
    Sse::new(stream).keep_alive(KeepAlive::default())
}

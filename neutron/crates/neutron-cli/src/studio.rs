//! The Studio server the desktop app runs in process, on 127.0.0.1: it serves
//! the UI and its API, reads the project from disk on every request, writes files the UI saves, and pushes a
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
use neutron_core::policy::{Action, Target};
use neutron_core::project::{self, Project};
use neutron_core::sql::{self, Dialect};
use neutron_core::verify::Verifier;
use neutron_core::Schema;
use neutron_z3::Z3;
use notify::{RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::SocketAddr;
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

/// Where the built Studio files are: `NEUTRON_STUDIO_DIR`; next to an
/// installed binary, `<prefix>/share/neutron/studio`; or this repository's
/// build.
pub fn ui_dir() -> PathBuf {
    shared(
        "NEUTRON_STUDIO_DIR",
        "studio",
        "apps/studio/build",
        "index.html",
    )
}

/// Where the Claude Code plugin (the Cedar skill and the MCP server) is:
/// `NEUTRON_PLUGIN_DIR`, `<prefix>/share/neutron/plugin`, or this repository's.
pub fn plugin_dir() -> PathBuf {
    shared(
        "NEUTRON_PLUGIN_DIR",
        "plugin",
        "plugin",
        ".claude-plugin/plugin.json",
    )
}

fn shared(var: &str, installed: &str, repo: &str, marker: &str) -> PathBuf {
    if let Some(d) = std::env::var_os(var) {
        return PathBuf::from(d);
    }
    let installed = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.join("share/neutron").join(installed)));
    match installed {
        Some(d) if d.join(marker).exists() => d,
        _ => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(repo),
    }
}

/// A Studio server bound to its address, not yet serving.
pub struct Server {
    pub addr: SocketAddr,
    /// The project folder, canonical.
    pub dir: PathBuf,
    listener: tokio::net::TcpListener,
    router: Router,
    watcher: notify::RecommendedWatcher,
}

impl Server {
    pub async fn run(self) -> Result<()> {
        let Server {
            listener,
            router,
            watcher,
            ..
        } = self;
        axum::serve(listener, router).await?;
        drop(watcher);
        Ok(())
    }
}

/// Bind Studio for the project in `dir` on 127.0.0.1:`port` (0 picks a free
/// port), serving the built UI from `ui`.
pub async fn bind(dir: PathBuf, port: u16, ui: PathBuf) -> Result<Server> {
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

    let api = Router::new()
        .route("/project", get(get_project))
        .route("/file", put(put_file))
        .route("/prove", post(prove))
        .route("/matrix", post(matrix))
        .route("/sql", get(get_sql))
        .route("/migrate", post(migrate))
        .route("/tests", post(tests))
        .route("/explain", post(explain))
        .route("/query", post(query))
        .route("/events", get(events))
        .with_state(app);
    if !ui.join("index.html").exists() {
        eprintln!(
            "note: Studio UI is not built ({}); run `make build`. The API still works.",
            ui.display()
        );
    }
    let router = Router::new()
        .nest("/api", api)
        .fallback_service(ServeDir::new(&ui).fallback(ServeFile::new(ui.join("index.html"))));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    Ok(Server {
        addr: listener.local_addr()?,
        dir,
        listener,
        router,
        watcher,
    })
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
    let migration = rel.starts_with("migrations") && rel.extension().is_some_and(|e| e == "sql");
    let safe = (migration
        || rel
            .extension()
            .is_some_and(|e| e == "toml" || e == "cedar" || e == "cedarschema"))
        && rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe {
        return Err(anyhow::anyhow!(
            "only .cedarschema, .cedar and .toml files, and .sql files under migrations/, can be written"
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
        let migrations = crate::migrations::load(&p.root, s, d)?;
        Ok(json!({ "ddl": sql::ddl(s, d), "filters": filters, "migrations": migrations }))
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
        let (ddl, _) = crate::migrations::tables_sql(&p.root, s, Dialect::Sqlite)?;
        let sb = Sandbox::with_tables(&ddl)?;
        sb.load(s, suite)?;
        let sqlr = sb.run(s, suite)?;
        Ok(json!({ "results": results, "sql": sqlr, "world": suite.world }))
    })
    .await
}

async fn explain(State(app): State<App>, Json(b): Json<crate::explain::Ask>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let suite = p.suite.clone().unwrap_or_default();
        Ok(serde_json::to_value(crate::explain::explain(
            s, &suite, b,
        )?)?)
    })
    .await
}

#[derive(Deserialize)]
struct MigrateBody {
    dialect: String,
    #[serde(default)]
    name: String,
}

/// Write the pending table changes as the next migration file.
async fn migrate(State(app): State<App>, Json(b): Json<MigrateBody>) -> ApiResult {
    blocking(move || {
        let p = load(&app)?;
        let s = schema(&p)?;
        let d = Dialect::parse(&b.dialect).context("dialect is postgres or sqlite")?;
        let m = crate::migrations::load(&p.root, s, d)?;
        Ok(json!({ "wrote": m.write(&p.root, s, &b.name)? }))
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
        let (ddl, _) = crate::migrations::tables_sql(&p.root, s, Dialect::Sqlite)?;
        let sb = Sandbox::with_tables(&ddl)?;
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

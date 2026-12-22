//! A project over HTTP, for Proton Studio on the same machine: what it says,
//! the checks on it, its database, and the app as it runs. What each call
//! does is in `proton-studio`; here is only who may ask, and the JSON.
//!
//! `/api/database` and `/api/database/query` answer as Atom's `/database`
//! does, so one explorer shows both.

mod agent;
mod api;
mod asked;
mod design;
mod files;
mod guard;
mod kept;
mod terminal;
mod ui;

use crate::kept::Kept;
use anyhow::{Context as _, Result};
use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use axum::{middleware, Router};
use proton_core::verify::{Finding, Matrix};
use proton_engine::db::Conn;
use proton_engine::draft;
use proton_engine::run::{self, Runner};
use proton_engine::studio::checks;
use proton_engine::studio::project::{self, News, Open};
use proton_engine::studio::run::Heard;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::broadcast;
use tower_http::services::{ServeDir, ServeFile};

/// The program that shows Studio in windows of its own. A page can ask it for
/// another project, but never names a folder it was not told of.
pub trait Windows: Send + Sync {
    /// Show one of the projects opened lately.
    fn open(&self, dir: PathBuf);
    /// Let the person choose a folder with the system's dialog.
    fn choose(&self);
}

/// What one project's Studio shares: every call takes what it needs.
struct App {
    dir: PathBuf,
    /// The project as it was read last; whoever works on it keeps that one.
    open: Mutex<Arc<Open>>,
    /// The project's database, once something asked for it.
    conn: Mutex<Option<Conn>>,
    runner: Mutex<Option<Runner>>,
    heard: Mutex<Heard>,
    /// What changed, for every window: see [`App::tell`].
    news: broadcast::Sender<Value>,
    windows: Option<Arc<dyn Windows>>,
    terminals: terminal::Terminals,
    turns: agent::Work,
    matrix: Kept<Matrix>,
    proofs: Kept<(String, Vec<Finding>)>,
    cases: Kept<Option<checks::Run>>,
    drifted: Kept<Option<Vec<proton_engine::drift::Finding>>>,
    /// Where the check of the app's UI is, while one runs.
    checking: Mutex<Option<String>>,
}

impl App {
    fn open(&self) -> Arc<Open> {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Change the project that is open, and say so.
    fn reopen(&self, change: impl FnOnce(&mut Open)) {
        let version = {
            let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
            change(Arc::make_mut(&mut open));
            follow(&open);
            open.version
        };
        self.tell("project", json!({ "version": version }));
    }

    fn reload(&self) {
        self.reopen(Open::reload);
    }

    /// What each role may do, by the solver.
    fn matrix(&self, open: &Open) -> Result<Arc<Matrix>> {
        let s = api::compiled(open)?.1;
        Ok(self.matrix.get(open.version, || checks::matrix(s)))
    }

    /// The solver's name, and what it found.
    fn proofs(&self, open: &Open) -> Result<Arc<(String, Vec<Finding>)>> {
        let (p, s) = api::compiled(open)?;
        let made = || checks::prove(s, &p.props);
        Ok(self.proofs.get(open.version, made))
    }

    /// The cases of `access.tests.toml`, when there are any.
    fn cases(&self, open: &Open) -> Result<Arc<Option<checks::Run>>> {
        let (p, s) = api::compiled(open)?;
        let made = || Some(checks::cases(&self.dir, s, p.suite.clone()?));
        Ok(self.cases.get(open.version, made))
    }

    fn checking(&self) -> MutexGuard<'_, Option<String>> {
        self.checking.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn conn(&self) -> MutexGuard<'_, Option<Conn>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn runner(&self) -> MutexGuard<'_, Option<Runner>> {
        self.runner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Say that `what` changed: `project`, `screens`, `database`, `run`
    /// `terminals` or `agent`.
    fn tell(&self, what: &str, more: Value) {
        // Nobody listens while no window is open.
        let _ = self.news.send(json!({ "what": what, "more": more }));
    }

    /// Take in what the running app says.
    fn hear(&self, e: run::Event) {
        // It may be another database now.
        if matches!(e, run::Event::Database(_) | run::Event::People(_)) {
            *self.conn() = None;
            self.tell("database", Value::Null);
        }
        let said = json!(e);
        self.heard().hear(e);
        self.tell("run", said);
    }
}

/// Bring an open draft up to date with the model, before anyone asks what the
/// database lacks. Why it cannot is said with the migrations.
fn follow(open: &Open) {
    if let Some(schema) = open.schema() {
        let _ = draft::follow(&open.dir, schema, open.database());
    }
}

/// A server bound to its address, not yet serving.
pub struct Server {
    addr: SocketAddr,
    token: String,
    listener: tokio::net::TcpListener,
    router: Router,
    app: Arc<App>,
    /// Tells of changes to the folder for as long as it is kept.
    _watcher: Option<notify::RecommendedWatcher>,
}

/// Where Studio's built pages are: `PROTON_STUDIO_DIR`; next to an installed
/// program, `<prefix>/share/proton/studio`; or this repository's build.
fn pages() -> PathBuf {
    proton_engine::shared::folder(
        "PROTON_STUDIO_DIR",
        "studio",
        "apps/studio/dist",
        "index.html",
    )
}

impl Server {
    /// Bind the project in `dir` to 127.0.0.1:`port` (0 takes any free port).
    pub async fn bind(dir: PathBuf, port: u16) -> Result<Self> {
        Self::within(dir, port, None).await
    }

    /// As [`Server::bind`], for a program with windows.
    pub async fn within(
        dir: PathBuf,
        port: u16,
        windows: Option<Arc<dyn Windows>>,
    ) -> Result<Self> {
        let dir = dir
            .canonicalize()
            .with_context(|| format!("opening {}", dir.display()))?;
        anyhow::ensure!(dir.is_dir(), "{} is not a folder", dir.display());
        let (news, _) = broadcast::channel(256);
        // The model may have changed while nothing was open.
        let open = Open::new(dir.clone());
        follow(&open);
        let app = Arc::new(App {
            open: Mutex::new(Arc::new(open)),
            conn: Mutex::new(None),
            runner: Mutex::new(None),
            heard: Mutex::new(Heard::default()),
            news,
            windows,
            terminals: Default::default(),
            turns: Default::default(),
            matrix: Default::default(),
            proofs: Default::default(),
            cases: Default::default(),
            drifted: Default::default(),
            checking: Default::default(),
            dir: dir.clone(),
        });
        let told = Arc::downgrade(&app);
        let watcher = project::watch(&dir, move |news| {
            let Some(app) = told.upgrade() else { return };
            match news {
                News::Screens => app.tell("screens", Value::Null),
                News::Project(p) => app.reopen(|open| open.set(*p)),
            }
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let addr = listener.local_addr()?;
        let guard = Arc::new(guard::Guard {
            token: guard::token()?,
            addr,
        });
        let known = middleware::from_fn_with_state(guard.clone(), guard::known);
        let api = api::routes().with_state(app.clone()).route_layer(known);
        let pages = pages();
        let index = ServeFile::new(pages.join("index.html"));
        let router = Router::new()
            .nest("/api", api)
            .fallback_service(ServeDir::new(&pages).fallback(index))
            .layer(middleware::map_response_with_state(policy(addr), protected))
            .layer(middleware::from_fn_with_state(guard.clone(), guard::local));
        Ok(Self {
            addr,
            token: guard.token.clone(),
            listener,
            router,
            app,
            _watcher: watcher,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.app.dir
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The address that opens Studio. The token is behind `#`, which a
    /// browser neither sends nor names to other sites.
    pub fn url(&self) -> String {
        format!("http://{}/#token={}", self.addr, self.token)
    }

    /// Serve until `stop`, then end what was started for the project.
    pub async fn run(self, stop: impl std::future::Future<Output = ()>) -> Result<()> {
        // Windows keep listening for news, so there is no waiting for them.
        tokio::select! {
            served = async { axum::serve(self.listener, self.router).await } => served?,
            () = stop => {}
        }
        let app = self.app;
        tokio::task::spawn_blocking(move || {
            let runner = app.runner().take();
            drop(runner);
            app.conn().take();
            app.terminals.end();
            app.turns.end();
        })
        .await?;
        Ok(())
    }
}

/// What a page of Studio may load: its own files, and only it itself. A web
/// view may not count a socket on the same address as its own. The canvas
/// frames the app's UI, which runs on this machine too.
fn policy(addr: SocketAddr) -> HeaderValue {
    let port = addr.port();
    let text = format!(
        "default-src 'self'; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; \
         img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; \
         frame-src http://127.0.0.1:*; \
         frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'"
    );
    HeaderValue::from_str(&text).expect("a policy is a header's text")
}

async fn protected(State(policy): State<HeaderValue>, mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

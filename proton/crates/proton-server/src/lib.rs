//! A project over HTTP, for Atom Studio on the same machine: what it says,
//! the checks on it, its database, and the app as it runs. What each call
//! does is in `proton-engine`; here is only who may ask, and the JSON.
//!
//! `/api/database` and `/api/database/query` answer as Atom's `/database`
//! does, so one explorer shows both.

mod api;
mod asked;
mod cloud;
mod design;
mod files;
mod guard;
mod kept;
mod made;
mod new_app;
mod pages;
mod terminal;
mod turns;
mod ui;

use crate::kept::Kept;
use anyhow::{bail, Context as _, Result};
use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use axum::{middleware, Router};
use proton_core::project::Project;
use proton_core::verify::{Finding, Matrix};
use proton_core::Schema;
use proton_engine::calls::{self, Calls};
use proton_engine::db::Conn;
use proton_engine::draft;
use proton_engine::review::{self, Review};
use proton_engine::run::{self, Runner};
use proton_engine::studio::checks;
use proton_engine::studio::project::{self, News, Open};
use proton_engine::studio::run::Heard;
use proton_engine::studio::wizard::{Stage, Wizard};
use proton_engine::typecheck;
use proton_engine::update::Progress;
use serde_json::{json, Value};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{broadcast, Notify};

/// The window that shows a project, of a program with windows of its own. A
/// page can ask it for another project, but never names a folder it was not
/// told of. That takes the place of this one, whose server ends, or with
/// `beside` goes in a window of its own.
pub trait Windows: Send + Sync {
    /// Show one of the projects opened lately.
    fn open(&self, dir: PathBuf, beside: bool);
    /// Let the person choose a folder with the system's dialog.
    fn choose(&self, beside: bool);
    /// Let the person choose or make a folder for a new app.
    fn create(&self, beside: bool);
}

/// The runtime a server runs on. One person's Studio asks little at a time,
/// and what takes long runs on the blocking pool: two workers, not one per
/// core, which only kept memory and threads.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("proton-server")
        .enable_all()
        .build()?;
    runtime.spawn(give_back_when_quiet());
    Ok(runtime)
}

/// Something was worked out: see [`give_back_when_quiet`].
static WORKED: Notify = Notify::const_new();

/// Give the system its memory back once nothing was asked for a while. glibc
/// keeps a heap for nearly each thread, with all that a proof or a page once
/// took. Fewer heaps would hold less, and have the threads wait for each other.
async fn give_back_when_quiet() {
    const QUIET: Duration = Duration::from_secs(2);
    loop {
        WORKED.notified().await;
        while tokio::time::timeout(QUIET, WORKED.notified()).await.is_ok() {}
        let _ = tokio::task::spawn_blocking(proton_engine::memory::give_back).await;
    }
}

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
    /// Part of another program's page: see [`Server::embedded`].
    embedded: bool,
    terminals: terminal::Terminals,
    turns: turns::Turns,
    /// What tells the rules of one version from another's.
    rules: Kept<u64>,
    matrix: Kept<Matrix>,
    /// What a person has to agree to, by the files it was worked out from.
    review: Kept<Option<Review>>,
    proofs: Kept<(String, Vec<Finding>)>,
    cases: Kept<Option<checks::Run>>,
    calls: Kept<Calls>,
    drifted: Kept<Option<Vec<proton_engine::drift::Finding>>>,
    types: Kept<typecheck::Checked>,
    /// The seeds' names and checksums, and what they were made of.
    /// Where the check of the app's UI is, while one runs.
    checking: Mutex<Option<String>>,
    /// How far an update of Studio is, while one is installed.
    updating: Mutex<Option<Progress>>,
    /// The version of the project that gave no database, and why.
    unmade: Mutex<Option<(u64, String)>>,
    /// The version that could not be started when it was built.
    unrun: Mutex<Option<u64>>,
    /// The sign-in to Atom Cloud that waits for the person.
    signing: Mutex<cloud::Signing>,
    /// Held while what a person agreed to is written, or compared with.
    accepting: Mutex<()>,
    /// Held while the planned screens change, or an agent is asked for them.
    screens: Mutex<()>,
}

impl App {
    fn updating(&self) -> MutexGuard<'_, Option<Progress>> {
        self.updating.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self) -> Arc<Open> {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Change the project that is open, and say so.
    fn reopen(&self, change: impl FnOnce(&mut Open)) {
        let (version, other) = {
            let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
            let was = open.database();
            change(Arc::make_mut(&mut open));
            follow(&open);
            (open.version, open.database() != was)
        };
        self.tell("project", json!({ "version": version }));
        // A project that names another database, by hand too, has no rows
        // of the last one.
        if other {
            *self.conn() = None;
            self.tell("database", Value::Null);
        }
    }

    /// Whether an agent is at work, in a terminal or not.
    fn agent_works(&self) -> bool {
        self.turns.at_work() || !self.terminals.at_work().is_empty()
    }

    fn screens(&self) -> MutexGuard<'_, ()> {
        self.screens.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reload(&self) {
        self.reopen(Open::reload);
    }

    /// [`rules_of`] the project, worked out once for each version of it.
    fn rules(&self, open: &Open) -> Result<u64> {
        let (p, s) = api::compiled(open)?;
        Ok(*self.rules.get(open.version, || rules_of(p, s)))
    }

    /// What each role may do, by the solver.
    fn matrix(&self, open: &Open) -> Result<Arc<Matrix>> {
        let s = api::compiled(open)?.1;
        Ok(self.matrix.get(self.rules(open)?, || checks::matrix(s)))
    }

    /// The solver's name, and what it found.
    fn proofs(&self, open: &Open) -> Result<Arc<(String, Vec<Finding>)>> {
        let (p, s) = api::compiled(open)?;
        let made = || checks::prove(s, &p.props);
        Ok(self.proofs.get(self.rules(open)?, made))
    }

    /// What changed in who may do what since a person last agreed to it. What
    /// a project says when Studio first opens it counts as agreed to, and so
    /// does a new app once the agent has built it. Nothing while an agent is
    /// at work: it is not done.
    fn review(&self, open: &Open) -> Result<Arc<Option<Review>>> {
        if self.agent_works() {
            return Ok(Arc::new(None));
        }
        let _one = self.accepting.lock().unwrap_or_else(|e| e.into_inner());
        let mut version = review::version(&self.dir)?;
        let compiles = (open.project.as_ref()).is_some_and(|p| p.diagnostics.is_empty());
        let building = Wizard::load(&self.dir).stage == Stage::Building;
        if version.accepted.is_none() && compiles && !building {
            review::accept(&self.dir, None)?;
            version = review::version(&self.dir)?;
        }
        let mut of = DefaultHasher::new();
        version.hash(&mut of);
        self.review
            .try_get(of.finish(), || review::review(&self.dir))
    }

    /// A person agrees to what the review with this `id` showed.
    fn accept(&self, id: &str) -> Result<()> {
        {
            let _one = self.accepting.lock().unwrap_or_else(|e| e.into_inner());
            review::accept(&self.dir, Some(id))?;
        }
        self.tell("review", Value::Null);
        Ok(())
    }

    /// The cases of `access.tests.toml`, when there are any.
    fn cases(&self, open: &Open) -> Result<Arc<Option<checks::Run>>> {
        let (p, s) = api::compiled(open)?;
        let made = || Some(checks::cases(&self.dir, s, p.suite.clone()?));
        Ok(self.cases.get(open.version, made))
    }

    /// The calls of `access.tests.toml`, made by Atom. Those that could not be
    /// made are tried again when somebody asks.
    fn calls(&self, open: &Open) -> Result<Arc<Calls>> {
        let p = api::compiled(open)?.0;
        (self.calls).try_get(open.version, || match calls::run(p) {
            all if all.not_run.is_some() => bail!("{}", all.wrong().unwrap_or_default()),
            all => Ok(all),
        })
    }

    /// What is wrong with the types of the app's code.
    fn types(&self, open: &Open) -> Result<Arc<typecheck::Checked>> {
        let p = api::compiled(open)?.0;
        Ok((self.types).get(open.version, || typecheck::problems(p)))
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

    /// Say that `what` changed: `project`, `screens`, `database`, `run`,
    /// `terminals`, `turns`, `notes`, `review`, `cloud` or `made`, how far a new app is.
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

/// A number for the compiled rules and properties, which is all the solver is
/// asked about: a change to a seed, a test, a migration or a comment leaves
/// it, and what was proved, as it was.
fn rules_of(p: &Project, s: &Schema) -> u64 {
    let mut of = DefaultHasher::new();
    serde_json::to_string(s).unwrap_or_default().hash(&mut of);
    format!("{:?}", p.props).hash(&mut of);
    of.finish()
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
    _watcher: Option<project::Watching>,
}

impl Server {
    /// Bind the project in `dir` to 127.0.0.1:`port` (0 takes any free port).
    pub async fn bind(dir: PathBuf, port: u16) -> Result<Self> {
        Self::start(dir, port, None, false).await
    }

    /// As [`Server::bind`], for a program that shows Studio in a page of its
    /// own and passes a person's calls on. It answers only what shows the
    /// project and works on its rows.
    pub async fn embedded(dir: PathBuf, port: u16) -> Result<Self> {
        Self::start(dir, port, None, true).await
    }

    /// As [`Server::bind`], for a program with windows.
    pub async fn within(
        dir: PathBuf,
        port: u16,
        windows: Option<Arc<dyn Windows>>,
    ) -> Result<Self> {
        Self::start(dir, port, windows, false).await
    }

    async fn start(
        dir: PathBuf,
        port: u16,
        windows: Option<Arc<dyn Windows>>,
        embedded: bool,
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
            embedded,
            terminals: Default::default(),
            turns: Default::default(),
            rules: Default::default(),
            matrix: Default::default(),
            review: Default::default(),
            proofs: Default::default(),
            cases: Default::default(),
            calls: Default::default(),
            drifted: Default::default(),
            types: Default::default(),
            checking: Default::default(),
            updating: Mutex::new(None),
            unmade: Default::default(),
            unrun: Default::default(),
            signing: Default::default(),
            accepting: Default::default(),
            screens: Default::default(),
            dir: dir.clone(),
        });
        tokio::spawn(made::follow(Arc::downgrade(&app), app.news.subscribe()));
        let told = Arc::downgrade(&app);
        let watcher = project::watch(&dir, move |news| {
            let Some(app) = told.upgrade() else { return };
            match news {
                News::Screens => app.tell("screens", Value::Null),
                News::Notes => app.tell("notes", Value::Null),
                News::Tasks => {
                    app.tell("tasks", Value::Null);
                    // One that is done may have changed the UI, whose source
                    // nobody watches.
                    app.tell("screens", Value::Null);
                }
                News::Outside => app.tell("outside", Value::Null),
                News::Database => app.touched(),
                News::Release => app.tell("release", Value::Null),
                News::Project => app.reload(),
            }
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let addr = listener.local_addr()?;
        let guard = Arc::new(guard::Guard {
            token: guard::token()?,
            addr,
        });
        let known = middleware::from_fn_with_state(guard.clone(), guard::known);
        let routes = match embedded {
            true => api::embedded(),
            false => api::routes(),
        };
        let api = routes.with_state(app.clone()).route_layer(known);
        let router = Router::new()
            .nest("/api", api)
            .merge(pages::router())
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

    /// Tells where the canvas's screens come from while the app runs, for a
    /// window that shows only the addresses it knows.
    pub fn canvas(&self) -> impl Fn() -> Option<String> + Send + Sync + 'static {
        let app = Arc::downgrade(&self.app);
        move || Some(app.upgrade()?.heard().canvas.as_ref()?.0.clone())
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
            app.turns.stop();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rules_and_properties_are_proved_again() {
        let dir = std::env::temp_dir().join(format!("proton-rules-of-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::create_dir_all(dir.join("seeds")).unwrap();
        let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
        let of = || {
            let p = proton_core::project::load(&dir).unwrap();
            assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
            rules_of(&p, p.schema.as_ref().unwrap())
        };
        let rule = r#"permit (principal, action == Action::"read", resource is Note);"#;
        write("proton.toml", "runtime = \"atom\"\n");
        write(
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\nentity Note in [Shop] { shop: Shop, title: String };",
        );
        write("schema/app.cedar", rule);
        let first = of();
        write("seeds/0001_demo.toml", "[fixtures]\n");
        write("schema/app.cedar", &format!("// Said again.\n{rule}"));
        assert_eq!(of(), first);
        write(
            "access.props.cedar",
            r#"@never("nobody deletes") permit (principal, action == Action::"delete", resource is Note);"#,
        );
        let with_property = of();
        assert_ne!(with_property, first);
        write("schema/app.cedar", &rule.replace("read", "update"));
        assert_ne!(of(), with_property);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

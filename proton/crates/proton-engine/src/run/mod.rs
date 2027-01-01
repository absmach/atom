//! Run the app: Atom on the project's folder and its database, with its
//! console, the app's own UI when it has one, and the services the project
//! names itself, each a container of the project's stack ([`crate::stack`]). When the schema, policies or
//! migrations change, Atom starts again on them, but only once they would
//! work: until then the last version that did keeps running.

pub mod call;
pub mod compose;
pub mod console;
pub mod database;
pub mod gateway;
pub mod http;
pub mod look;
pub mod process;
pub mod services;
mod web;

use crate::db;
use crate::stack::{self, Service};
use crate::CLI;
use crate::{docker_pg, draft, migrations, operations, reset};
use anyhow::{bail, ensure, Context as _, Result};
use database::Person;
use proton_core::project;
use proton_core::sql::Dialect;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use process::{Log, Port, Process};

pub use console::sign_in_url;
pub use web::ADDRESS as UI_ADDRESS;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Starting,
    /// The database it runs on, in a few words.
    Database(String),
    /// Atom runs the project as it is now, at this address.
    Running(String),
    /// The project changed but would not run, why: the last version still does.
    Kept(String),
    /// Nothing runs, why. A change or a reset tries again.
    Failed(String),
    /// The database was built with other seeds than the project has now.
    OldSeeds,
    /// Who can sign in, the first of them.
    People(Vec<Person>),
    /// What the people see through the app's API, as the rules are now.
    Seen(look::Seen),
    /// The console is ready at this address.
    Console(String),
    /// The app's own UI is being installed or started, or built when true.
    UiStarting(bool),
    /// The app's own UI is ready at this address, with Atom under `/atom`.
    Ui(String),
    /// The canvas shows the UI at this address, to a page that knows the
    /// token.
    Canvas {
        url: String,
        token: String,
    },
    /// The app's UI does not run, why.
    NoUi(String),
    /// What became of the project's `compose.yaml`.
    Compose(compose::Said),
    /// How each of the project's own services is.
    Services(Vec<services::Container>),
    /// They do not run, why.
    NoServices(String),
    /// A line Atom or the console printed, or a step of the run.
    Log(String),
}

type Tell = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Build the database anew first.
    pub fresh: bool,
    /// The app's UI as it is built for production, in place of the live one.
    pub built: bool,
    /// What it takes to run `compose.yaml`.
    pub compose: compose::Runs,
}

enum Order {
    Reset,
    /// Start the project's own services again.
    Services,
    /// Show the UI built, or live.
    Built(bool),
    Stop,
}

/// A run. Dropping it stops everything it started.
pub struct Runner {
    orders: mpsc::Sender<Order>,
    /// Cuts short whatever is waiting for a program to start.
    stopping: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Runner {
    /// Start the app in `dir`; `tell` hears what happens, on other threads.
    pub fn start(
        dir: &Path,
        options: Options,
        tell: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let dir = dir.canonicalize()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let lock = only(&dir)?;
        stack::docker(&["version", "--format", "{{.Server.Version}}"])
            .context("the app runs in Docker, which does not answer")?;
        let ports = [Port::free()?, Port::free()?];
        let mut run = Run {
            stopping: stopping.clone(),
            atom: Service::new(&dir, "atom"),
            web: web::Web::start(&dir, &ports[0], options.built)?,
            services: services::Services::new(&dir),
            compose: compose::Compose::default(),
            always: options.compose == compose::Runs::Always,
            ports,
            dir,
            server: None,
            ran: None,
            runs: None,
            made: String::new(),
            tell: Arc::new(tell),
            _lock: lock,
        };
        let (orders, inbox) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut seen = inputs(&run.dir);
            let mut composed = compose::inputs(&run.dir);
            run.adopt(options.compose == compose::Runs::Now);
            run.launch(options.fresh);
            loop {
                run.web
                    .follow(&run.dir, run.compose.web.as_ref(), &run.tell);
                if run.server.is_some() {
                    let own = run.compose.services.as_ref();
                    let before = &run.compose.before;
                    run.services.follow(own, before, &run.tell);
                }
                match inbox.recv_timeout(Duration::from_millis(400)) {
                    Ok(Order::Reset) => {
                        seen = inputs(&run.dir);
                        run.launch(true);
                    }
                    Ok(Order::Built(built)) => run.web.show(built),
                    Ok(Order::Services) => {
                        run.services.stop();
                        // They follow Atom, which may have failed for want of them.
                        if run.server.is_none() {
                            run.launch(false);
                        }
                    }
                    Ok(Order::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let now = inputs(&run.dir);
                        if compose::inputs(&run.dir) != composed {
                            std::thread::sleep(Duration::from_millis(200));
                            composed = compose::inputs(&run.dir);
                            if run.adopt(false) {
                                run.launch(false);
                            }
                        } else if now != seen {
                            // Let an editor or agent finish writing.
                            std::thread::sleep(Duration::from_millis(200));
                            seen = inputs(&run.dir);
                            run.reload();
                        } else if run.server.as_mut().is_some_and(Process::ended) {
                            let why = run.server.take().map(|s| s.why()).unwrap_or_default();
                            run.tell(Event::Failed(format!("Atom stopped: {why}")));
                        }
                    }
                }
            }
        });
        Ok(Self {
            orders,
            stopping,
            thread: Some(thread),
        })
    }

    /// Build the database anew from the migrations and seeds, and run on it.
    pub fn reset(&self) {
        let _ = self.orders.send(Order::Reset);
    }

    /// Start the project's own services again, as after a change to a file
    /// they read or are built from.
    pub fn restart_services(&self) {
        let _ = self.orders.send(Order::Services);
    }

    /// Build the UI as for production and show that, anew each time it is
    /// asked for; or show the live one again.
    pub fn show(&self, built: bool) {
        let _ = self.orders.send(Order::Built(built));
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = self.orders.send(Order::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The project's to run, until the file is dropped: its stack is one.
fn only(dir: &Path) -> Result<std::fs::File> {
    let folder = dir.join(stack::STACK);
    std::fs::create_dir_all(&folder)?;
    let file = std::fs::File::create(folder.join("lock"))?;
    ensure!(
        file.try_lock().is_ok(),
        "this app runs already, from another Studio or `{CLI} run`: stop it there first"
    );
    Ok(file)
}

/// How Atom says that it does not take the project itself.
const REFUSES: [&str; 2] = ["Atom's Proton app: ", "the app's operations: "];
/// How it says that a setting or a secret of the app is not set, or not right.
const UNSET: &str = "the app's settings: ";
/// Where the app's settings and secrets are, beside `proton.toml`.
const ENV: &str = ".env";

/// The files a run depends on. Tests, properties and seeds are not.
fn inputs(dir: &Path) -> Vec<(String, String)> {
    let sources = project::read_sources(dir).unwrap_or_default();
    let mut all: Vec<_> = sources.into_iter().map(|s| (s.name, s.text)).collect();
    if let Ok((_, d)) = project::settings(dir) {
        all.extend(database::migrations(dir, d));
    }
    let config = std::fs::read_to_string(dir.join("proton.toml")).unwrap_or_default();
    all.push(("proton.toml".into(), config));
    all.extend(operations::scripts(dir));
    all.push((ENV.into(), env(dir)));
    all
}

fn env(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(ENV)).unwrap_or_default()
}

/// Whether Atom would run the project: it compiles for Atom, and its
/// migrations give its tables. The database it runs on, and what Atom would
/// run: the compiled schema, the settings and the migrations, the same after
/// a change to a comment or to the layout of the sources. The types and the
/// clients of the app follow it.
fn check(dir: &Path) -> Result<(Dialect, String)> {
    let p = operations::open(dir)?;
    if let Some(d) = operations::stops(&p) {
        bail!("{d}");
    }
    let Some(schema) = &p.schema else {
        bail!("the project does not compile")
    };
    ensure!(
        p.runtime == proton_core::schema::Runtime::Atom,
        "this project is not for Atom: put `runtime = \"atom\"` in proton.toml"
    );
    let (d, folder) = (p.database, db::dialect_dir(p.database));
    draft::follow(dir, schema, d)?;
    let m = migrations::load(dir, schema, d)?;
    if let Some(why) = m.left_to_review() {
        bail!("{why}");
    }
    ensure!(
        m.up_to_date(),
        "the model changed: write a migration for it (`{CLI} migrate --dialect {folder}`)"
    );
    let mut runs = serde_json::to_string(schema)?;
    runs.push_str(&std::fs::read_to_string(dir.join("proton.toml")).unwrap_or_default());
    let scripts = operations::scripts(dir);
    for (name, text) in database::migrations(dir, d).into_iter().chain(scripts) {
        runs.push_str(&name);
        runs.push_str(&text);
    }
    if !p.environment().is_empty() {
        runs.push_str(&env(dir));
    }
    Ok((d, runs))
}

struct Run {
    dir: PathBuf,
    atom: Service,
    stopping: Arc<AtomicBool>,
    /// HTTP and gRPC, the same for the whole run unless one is taken.
    ports: [Port; 2],
    web: web::Web,
    services: services::Services,
    /// What the project's `compose.yaml` says, as it was last taken in.
    compose: compose::Compose,
    /// It is taken in as it is, without asking a person.
    always: bool,
    server: Option<Process>,
    /// The kind of database it ran on last, and the migrations that has,
    /// with their checksums.
    ran: Option<(Dialect, Vec<(String, String)>)>,
    /// What the running Atom runs, as [`check`] says it.
    runs: Option<String>,
    /// What the container was made of that Atom last ran in. It reads the
    /// project's files as it starts, so it is started again until this is
    /// something else.
    made: String,
    tell: Tell,
    _lock: std::fs::File,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.services.stop();
        self.server = None;
        self.atom.remove();
        self.web.stop();
        stack::tidy(&self.dir);
    }
}

impl Run {
    fn tell(&self, e: Event) {
        (self.tell)(e);
    }

    fn log(&self) -> Log {
        let tell = self.tell.clone();
        Arc::new(move |line| tell(Event::Log(line)))
    }

    /// Take in the project's `compose.yaml`, if a person agreed to it as it
    /// is, does so now, or need not; what runs stays as it is until then.
    /// Whether Atom is to start with it: it is another for Atom, or Atom does
    /// not run.
    fn adopt(&mut self, agrees: bool) -> bool {
        let taken = compose::read(&self.dir).and_then(|c| {
            // Not kept as agreed to: `atom run` still asks.
            if self.always || c.accepted(&self.dir) {
                return Ok(Ok(c));
            }
            if !agrees {
                return Ok(Err(c.offer(&self.dir)));
            }
            c.accept(&self.dir)?;
            Ok(Ok(c))
        });
        let (said, new) = match taken {
            Ok(Ok(c)) => (compose::Said::Taken, Some(c)),
            Ok(Err(offer)) => (compose::Said::Waits(offer), None),
            Err(e) => (compose::Said::Wrong(format!("{e:#}")), None),
        };
        self.tell(Event::Compose(said));
        let Some(new) = new else { return false };
        if let (Some(own), true) = (&new.services, new.services != self.compose.services) {
            self.tell(Event::Services(services::starting(own)));
        }
        let atom = new.atom != self.compose.atom;
        self.compose = new;
        atom || self.server.is_none()
    }

    /// Run the project as it is now, if it would work.
    fn reload(&mut self) {
        let ok = check(&self.dir).and_then(|(d, runs)| match &self.ran {
            Some((on, ran)) if *on == d => draft::step(&self.dir, d, ran).map(|_| runs),
            // Another database than it ran on.
            _ => Ok(runs),
        });
        match ok {
            // Only a comment or the layout changed: Atom would run the same.
            Ok(runs) if self.server.is_some() && self.runs.as_ref() == Some(&runs) => {
                self.tell(Event::Running(self.address()));
            }
            Ok(_) => self.launch(false),
            Err(e) if self.server.is_some() => self.tell(Event::Kept(format!("{e:#}"))),
            Err(e) => self.tell(Event::Failed(format!("{e:#}"))),
        }
    }

    fn launch(&mut self, fresh: bool) {
        self.tell(Event::Starting);
        match self.try_launch(fresh) {
            Ok((people, models)) => {
                self.tell(Event::Console(format!("{}/console", self.address())));
                self.tell(Event::Running(self.address()));
                if !models.is_empty() {
                    let seen = look::look(self.ports[0].get(), &people, &models);
                    self.tell(Event::Seen(seen));
                }
            }
            Err(e) => {
                self.server = None;
                self.tell(Event::Failed(format!("{e:#}")));
            }
        }
    }

    /// Start Atom. The people, and the models with records.
    fn try_launch(&mut self, fresh: bool) -> Result<(Vec<Person>, Vec<String>)> {
        let (d, runs) = check(&self.dir)?;
        self.runs = None;
        let (own, log) = (&self.compose, self.log());
        self.services
            .prepare(own.services.as_ref(), &own.before, &log)?;
        self.tell(Event::Database(reset::describe(d)));
        // Atom holds the database: stop it before touching that.
        self.server = None;
        let (mut c, filled) = match fresh {
            true => reset::reset(&self.dir, d).map(|(c, filled)| (c, Some(filled)))?,
            false => reset::open(&self.dir, d)?,
        };
        if let Some(filled) = filled {
            self.tell(Event::Log(format!("New database: {}", filled.summary())));
        } else if database::seeds_changed(&mut c, &self.dir)? {
            self.tell(Event::OldSeeds);
        }
        let files = database::migrations(&self.dir, d);
        if let Some(step) = draft::step(&self.dir, d, &c.applied()?)? {
            c.follow(&step)?;
            self.tell(Event::Log(format!("The database follows {}", step.name)));
        }
        // Before Atom starts, the records are those of the seeds and the app.
        let models = (project::load(&self.dir)?.schema)
            .map(|schema| look::filled(&schema, &mut c))
            .unwrap_or_default();
        let ran = c.applied()?;
        self.ran = Some((d, ran));
        if !database::give_passwords(&mut c)? {
            // Atom's first start makes its own tables.
            drop(self.serve(d)?);
            database::give_passwords(&mut c)?;
        }
        let people = database::people(&mut c)?;
        self.tell(Event::People(people.clone()));
        drop(c);
        self.server = Some(self.serve(d)?);
        self.runs = Some(runs);
        self.ran = Some((d, db::checksums(&files)));
        Ok((people, models))
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.ports[0].get())
    }

    /// Start Atom and wait until it answers.
    fn serve(&mut self, d: Dialect) -> Result<Process> {
        let ports = self.ports.clone();
        process::on_free(&ports, &self.log(), || self.serve_once(d))
    }

    fn serve_once(&mut self, d: Dialect) -> Result<Process> {
        let [http, grpc] = self.ports.each_ref().map(Port::get);
        let local = self.dir.join(".proton");
        std::fs::create_dir_all(local.join("files"))?;
        keep_out_of_git(&local)?;
        let image = process::image();
        let id = stack::pull(&image, |say| self.tell(Event::Log(say)))?;
        let service = json!({
            "image": image,
            // What it writes in the project is the project's owner's.
            "user": stack::owner(&self.dir)?,
            "stop_grace_period": "3s",
            "ports": [
                format!("127.0.0.1:{http}:8080"),
                format!("127.0.0.1:{grpc}:8081"),
            ],
            // The project where it is here, so that its paths hold there.
            "volumes": [stack::folder(&self.dir, &self.dir)],
            "environment": {
                "ATOM_APP_DIR": self.dir,
                "ATOM_APP_STRICT": "false",
                "DATABASE_URL": match d {
                    Dialect::Sqlite => {
                        format!("sqlite://{}", self.dir.join(reset::SQLITE).display())
                    }
                    Dialect::Postgres => docker_pg::inside(),
                },
                "LISTEN_ADDR": "0.0.0.0:8080",
                "GRPC_ADDR": "0.0.0.0:8081",
                "ATOM_PUBLIC_BASE_URL": self.address(),
                "ATOM_CORS_ALLOWED_ORIGINS":
                    format!("{},{}", self.address(), self.web.address()),
                "ADMIN_SECRET": database::PASSWORD,
                "ATOM_RATE_LIMIT_ENABLED": "false",
                // One person develops on it: two workers, not one per core.
                "TOKIO_WORKER_THREADS": "2",
                // Its database is there to be looked around in.
                "ATOM_SQL_CONSOLE_ENABLED": "true",
                // The UI renews a session that ran out by its cookie.
                "ATOM_REFRESH_TOKENS_ENABLED": "true",
                "ATOM_STORAGE_BACKEND": "local",
                "ATOM_STORAGE_LOCAL_PATH": local.join("files"),
                // The development keys of Atom's .env.example.
                "ATOM_KEY_ENCRYPTION_KEY": "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=",
                "ATOM_PKI_CA_KEY_ENCRYPTION_KEY": "YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODk=",
            },
        });
        let project = project::load(&self.dir)?;
        let asked: Vec<&str> = project.environment().into_keys().collect();
        self.atom.write_with(service, json!({}), &asked)?;
        let env = (!asked.is_empty()).then(|| self.dir.join(ENV));
        self.atom.add(self.compose.atom.as_ref())?;
        let values = env.as_deref().map(|_| self::env(&self.dir));
        let made = [id, self.atom.text(), values.unwrap_or_default()].join("\n");
        // What Atom waits for in `compose.yaml` starts with it each time, which
        // is for Compose to do.
        let same = std::mem::take(&mut self.made) == made && self.compose.before.is_empty();
        let again = same.then(|| self.atom.again()).flatten();
        // An Atom that does not take the project runs an app of its own.
        let took = Arc::new(AtomicBool::new(false));
        let log = {
            let (tell, took) = (self.log(), took.clone());
            Arc::new(move |line: String| {
                if line.contains("running the Proton app") {
                    took.store(true, Ordering::Relaxed);
                }
                tell(line)
            }) as Log
        };
        let older = || {
            format!(
                "this Atom does not run Proton apps: it is older than they are (pull a newer \
                 {image}, or name another in ATOM_IMAGE)"
            )
        };
        let start = again.unwrap_or_else(|| self.atom.up(env.as_deref()));
        let mut p = Process::start(start, &log)?;
        let ready = p.ready(
            http,
            "/health/ready",
            Duration::from_secs(60),
            &self.stopping,
        );
        // `check` found nothing wrong with the project.
        let refused = |e: &anyhow::Error| REFUSES.iter().any(|r| e.to_string().contains(r));
        match ready {
            Ok(()) if took.load(Ordering::Relaxed) => {
                self.made = made;
                Ok(p)
            }
            Ok(()) => bail!("{}", older()),
            Err(e) if refused(&e) => {
                let from = stack::revision(&image).map(|r| format!(", built from {r:.12},"));
                Err(e.context(format!(
                    "{image}{} refuses what this Proton finds nothing wrong with: it may be older. \
                     Pull a newer one, build one from the source of this Proton, or name another \
                     in ATOM_IMAGE",
                    from.unwrap_or_default()
                )))
            }
            Err(e) if e.to_string().contains(UNSET) => Err(e.context(format!(
                "Atom needs the settings and secrets that proton.toml declares: set them in {}, or in the \
                 shell this runs in",
                self.dir.join(ENV).display()
            ))),
            Err(e) if took.load(Ordering::Relaxed) || process::from_docker(&e) => Err(e),
            Err(e) if self.compose.atom.is_some() => {
                let before = &self.compose.before;
                if !before.is_empty() {
                    self.services.last_words(before, &self.log());
                }
                Err(e.context(format!(
                    "Atom does not start with what {} adds to it",
                    compose::FILE
                )))
            }
            Err(e) => Err(e.context(older())),
        }
    }
}

/// `.proton` holds the development database and what tools leave behind. Git
/// takes only what people of a project share of it.
fn keep_out_of_git(local: &Path) -> Result<()> {
    let file = local.join(".gitignore");
    if !file.exists() {
        std::fs::write(
            file,
            "# Written once: what stays on this machine.\n\
             /*\n!/studio.json\n!/new-app.md\n!/spec/\n!/accepted/\n",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_runs_the_same_after_a_comment_and_not_after_a_rule() {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/proton-app");
        let dir = std::env::temp_dir().join(format!("proton_run_same_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in ["proton.toml", "schema", "migrations"] {
            let to = dir.join(f);
            if from.join(f).is_dir() {
                for e in walk(&from.join(f)) {
                    let at = to.join(e.strip_prefix(from.join(f)).unwrap());
                    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                    std::fs::copy(&e, at).unwrap();
                }
            } else {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::copy(from.join(f), to).unwrap();
            }
        }
        let rules = dir.join("schema/access.cedar");
        let text = std::fs::read_to_string(&rules).unwrap();
        let (_, before) = check(&dir).unwrap();
        std::fs::write(
            &rules,
            format!("// Said again.\n\n{}", text.replace("\n\n", "\n\n\n")),
        )
        .unwrap();
        assert_eq!(check(&dir).unwrap().1, before);
        let wider = text.replacen(
            "when { principal in resource.member };",
            "when { true };",
            1,
        );
        assert_ne!(wider, text);
        std::fs::write(&rules, wider).unwrap();
        assert_ne!(check(&dir).unwrap().1, before);
        // `.env` matters to a project with settings.
        let (_, before) = check(&dir).unwrap();
        std::fs::write(dir.join(ENV), "APP_MOST=3").unwrap();
        assert_eq!(check(&dir).unwrap().1, before);
        let config = std::fs::read_to_string(dir.join("proton.toml")).unwrap();
        let config = format!("{config}\n[settings]\nAPP_MOST = \"Long\"\n");
        std::fs::write(dir.join("proton.toml"), config).unwrap();
        let (_, before) = check(&dir).unwrap();
        std::fs::write(dir.join(ENV), "APP_MOST=4").unwrap();
        assert_ne!(check(&dir).unwrap().1, before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .flat_map(|e| {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p)
                } else {
                    vec![p]
                }
            })
            .collect()
    }
}

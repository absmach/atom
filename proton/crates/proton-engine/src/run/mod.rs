//! Run the app: Atom on the project's folder and its database, with its
//! console, and the app's own UI when it has one. When the schema, policies or
//! migrations change, Atom starts again on them, but only once they would
//! work: until then the last version that did keeps running.

pub mod console;
pub mod database;
pub mod gateway;
pub mod http;
pub mod look;
pub mod process;
mod web;

use crate::db;
use crate::{docker_pg, draft, migrations, reset};
use anyhow::{bail, ensure, Result};
use database::Person;
use proton_core::project;
use proton_core::sql::Dialect;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use process::{Atom, Log, Process};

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
    /// What seeded people see in a new database, through the app's API.
    Seen(look::Seen),
    /// The console is ready at this address.
    Console(String),
    /// There is no console, why.
    NoConsole(String),
    /// The app's own UI is being installed or started.
    UiStarting,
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
    /// A line Atom or the console printed, or a step of the run.
    Log(String),
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Build the database anew first.
    pub fresh: bool,
    /// Atom alone, without its console.
    pub no_console: bool,
}

enum Order {
    Reset,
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
        let ports = [process::free_port()?, process::free_port()?];
        let mut run = Run {
            stopping: stopping.clone(),
            atom: process::atom()?,
            web: web::Web::start(&dir, ports[0])?,
            ports,
            console: None,
            dir,
            server: None,
            ran: None,
            runs: None,
            tell: Arc::new(tell),
        };
        let (orders, inbox) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if !options.no_console {
                run.find_console();
            }
            let mut seen = inputs(&run.dir);
            run.launch(options.fresh);
            loop {
                run.web.follow(&run.dir, &run.tell);
                match inbox.recv_timeout(Duration::from_millis(400)) {
                    Ok(Order::Reset) => {
                        seen = inputs(&run.dir);
                        run.launch(true);
                    }
                    Ok(Order::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let now = inputs(&run.dir);
                        if now != seen {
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

/// The files a run depends on. Tests, properties and seeds are not.
fn inputs(dir: &Path) -> Vec<(String, String)> {
    let sources = project::read_sources(dir).unwrap_or_default();
    let mut all: Vec<_> = sources.into_iter().map(|s| (s.name, s.text)).collect();
    if let Ok((_, d)) = project::settings(dir) {
        all.extend(database::migrations(dir, d));
    }
    let config = std::fs::read_to_string(dir.join("proton.toml")).unwrap_or_default();
    all.push(("proton.toml".into(), config));
    all
}

/// Whether Atom would run the project: it compiles for Atom, and its
/// migrations give its tables. The database it runs on, and what Atom would
/// run: the compiled schema, the settings and the migrations, the same after
/// a change to a comment or to the layout of the sources.
fn check(dir: &Path) -> Result<(Dialect, String)> {
    let p = project::load(dir)?;
    if let Some(d) = p.diagnostics.iter().find(|d| {
        !matches!(
            d.file.as_deref(),
            Some("access.tests.toml" | "access.props.cedar")
        )
    }) {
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
    for (name, text) in database::migrations(dir, d) {
        if let Some(note) = proton_core::migrate::unhandled(&text).first() {
            bail!("migrations/{folder}/{name} has a change left for you to make: {note}");
        }
    }
    ensure!(
        migrations::load(dir, schema, d)?.up_to_date(),
        "the model changed: write a migration for it (`proton migrate --dialect {folder}`)"
    );
    let mut runs = serde_json::to_string(schema)?;
    runs.push_str(&std::fs::read_to_string(dir.join("proton.toml")).unwrap_or_default());
    for (name, text) in database::migrations(dir, d) {
        runs.push_str(&name);
        runs.push_str(&text);
    }
    Ok((d, runs))
}

struct Run {
    dir: PathBuf,
    atom: Atom,
    stopping: Arc<AtomicBool>,
    /// HTTP and gRPC, the same for the whole run.
    ports: [u16; 2],
    /// The console Atom serves.
    console: Option<PathBuf>,
    web: web::Web,
    server: Option<Process>,
    /// The kind of database it ran on last, and the migrations that has,
    /// with their checksums.
    ran: Option<(Dialect, Vec<(String, String)>)>,
    /// What the running Atom runs, as [`check`] says it.
    runs: Option<String>,
    tell: Arc<dyn Fn(Event) + Send + Sync>,
}

/// Stop the container `name` and take it away, if there is one.
fn remove(name: &str) {
    let _ = std::process::Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

impl Drop for Run {
    /// A container outlives the program that started it, when that is made
    /// to stop.
    fn drop(&mut self) {
        if let Atom::Image(_) = self.atom {
            self.server = None;
            remove(&self.container());
        }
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
            Ok(new) => {
                self.tell(Event::Running(self.address()));
                if let Some((people, models)) = new {
                    let seen = look::look(self.ports[0], &people, &models);
                    self.tell(Event::Seen(seen));
                }
            }
            Err(e) => {
                self.server = None;
                self.tell(Event::Failed(format!("{e:#}")));
            }
        }
    }

    /// Start Atom. The people and the models with records, of a new database.
    fn try_launch(&mut self, fresh: bool) -> Result<Option<(Vec<Person>, Vec<String>)>> {
        let (d, runs) = check(&self.dir)?;
        self.runs = None;
        self.tell(Event::Database(reset::describe(&self.dir, d)));
        // Atom holds the database: stop it before touching that.
        self.server = None;
        let (mut c, filled) = match fresh {
            true => reset::reset(&self.dir, d).map(|(c, filled)| (c, Some(filled)))?,
            false => reset::open(&self.dir, d)?,
        };
        // Before Atom starts, the records are those of the seeds alone.
        let models = match project::load(&self.dir)?.schema {
            Some(schema) if filled.is_some() => Some(look::filled(&schema, &mut c)?),
            _ => None,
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
        Ok(models.filter(|m| !m.is_empty()).map(|m| (people, m)))
    }

    /// Where Atom finds the database.
    fn database_url(&self, d: Dialect) -> Result<String> {
        Ok(match d {
            Dialect::Sqlite => format!("sqlite://{}", self.dir.join(reset::SQLITE).display()),
            Dialect::Postgres => format!(
                "{}?application_name={}",
                docker_pg::start(&docker_pg::database(&self.dir))?,
                docker_pg::ATOM
            ),
        })
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.ports[0])
    }

    /// Start Atom and wait until it answers.
    fn serve(&self, d: Dialect) -> Result<Process> {
        let [http, grpc] = self.ports;
        let local = self.dir.join(".proton");
        let (listen, database) = match &self.atom {
            // A container on the host's network but on macOS and Windows,
            // whose Docker reaches the host by name, and publishes the ports.
            Atom::Image(_) if !cfg!(target_os = "linux") => (
                "0.0.0.0",
                self.database_url(d)?
                    .replace("127.0.0.1", "host.docker.internal"),
            ),
            _ => ("127.0.0.1", self.database_url(d)?),
        };
        let settings: Vec<(&str, std::ffi::OsString)> = vec![
            ("ATOM_APP_DIR", self.dir.clone().into()),
            ("ATOM_APP_STRICT", "false".into()),
            ("DATABASE_URL", database.into()),
            ("LISTEN_ADDR", format!("{listen}:{http}").into()),
            ("GRPC_ADDR", format!("{listen}:{grpc}").into()),
            ("ATOM_PUBLIC_BASE_URL", self.address().into()),
            (
                "ATOM_CORS_ALLOWED_ORIGINS",
                format!("{},{}", self.address(), self.web.address()).into(),
            ),
            ("ADMIN_SECRET", database::PASSWORD.into()),
            ("ATOM_RATE_LIMIT_ENABLED", "false".into()),
            // One person develops on it: two workers, not one per core.
            ("TOKIO_WORKER_THREADS", "2".into()),
            // Its database is there to be looked around in.
            ("ATOM_SQL_CONSOLE_ENABLED", "true".into()),
            // The UI renews a session that ran out by its cookie.
            ("ATOM_REFRESH_TOKENS_ENABLED", "true".into()),
            ("ATOM_STORAGE_BACKEND", "local".into()),
            ("ATOM_STORAGE_LOCAL_PATH", local.join("files").into()),
            // The development keys of Atom's .env.example.
            (
                "ATOM_KEY_ENCRYPTION_KEY",
                "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=".into(),
            ),
            (
                "ATOM_PKI_CA_KEY_ENCRYPTION_KEY",
                "YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODk=".into(),
            ),
        ];
        let keep = |c: &mut std::process::Command, names: &[&str]| {
            // Only these settings: not this shell's, nor a `.env` further up.
            c.env_clear()
                .envs(names.iter().filter_map(|k| Some((k, std::env::var_os(k)?))));
        };
        let c = match &self.atom {
            Atom::Program(program) => {
                let mut c = process::command(program);
                keep(&mut c, &["PATH", "HOME"]);
                c.current_dir(std::env::temp_dir()).envs(settings);
                if let Some(dir) = &self.console {
                    c.env("ATOM_UI_DIR", dir);
                }
                c
            }
            Atom::Image(image) => {
                let name = self.container();
                remove(&name);
                let mut c = std::process::Command::new("docker");
                keep(
                    &mut c,
                    &[
                        "PATH",
                        "HOME",
                        "DOCKER_HOST",
                        "DOCKER_CONFIG",
                        "DOCKER_CONTEXT",
                    ],
                );
                c.args(["run", "--rm", "-i", "--name", &name]);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt as _;
                    let owner = self.dir.metadata()?;
                    // What it writes in the project is the project's owner's.
                    c.arg("--user")
                        .arg(format!("{}:{}", owner.uid(), owner.gid()));
                }
                if cfg!(target_os = "linux") {
                    c.args(["--network", "host"]);
                } else {
                    for port in [http, grpc] {
                        c.arg("-p").arg(format!("127.0.0.1:{port}:{port}"));
                    }
                }
                // The project where it is here, so that its paths hold there.
                let at = self.dir.display();
                c.arg("-v").arg(format!("{at}:{at}"));
                // Named only: the values stay out of the command line.
                for (k, v) in settings {
                    c.arg("-e").arg(k).env(k, v);
                }
                c.arg(image);
                c
            }
        };
        std::fs::create_dir_all(local.join("files"))?;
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
                "this Atom does not run Proton apps: it is older than they are ({})",
                match &self.atom {
                    Atom::Image(i) => format!("pull a newer {i}, or name another in ATOM_IMAGE"),
                    Atom::Program(p) => format!("build {} again", p.display()),
                }
            )
        };
        let mut p = Process::start(c, &log)?;
        let ready = p.ready(
            http,
            "/health/ready",
            Duration::from_secs(60),
            &self.stopping,
        );
        match ready {
            Ok(()) if took.load(Ordering::Relaxed) => Ok(p),
            Ok(()) => bail!("{}", older()),
            Err(e) if took.load(Ordering::Relaxed) => Err(e),
            Err(e) => Err(e.context(older())),
        }
    }

    /// The name of the container Atom runs in, when it runs from an image:
    /// one per run, by its port.
    fn container(&self) -> String {
        format!("proton-atom-{}", self.ports[0])
    }

    /// Have Atom serve its console, where there is one.
    fn find_console(&mut self) {
        if let Atom::Image(_) = self.atom {
            // The image serves its own.
            self.tell(Event::Console(format!("{}/console", self.address())));
            return;
        }
        match process::console() {
            Ok(dir) => {
                self.console = Some(dir);
                self.tell(Event::Console(format!("{}/console", self.address())));
            }
            Err(e) => self.tell(Event::NoConsole(format!("{e:#}"))),
        }
    }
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

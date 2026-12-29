//! The open project: its sources compiled by Proton, and read again whenever
//! a file in the folder changes (an edit in Studio, an agent, an editor
//! elsewhere).

use crate::operations;
use crate::studio::outside;
use notify::{RecursiveMode, Watcher};
use proton_core::project::{read_sources, Project};
use proton_core::schema::{Schema, Source};
use proton_core::screens::{Screens, FILE};
use proton_core::sql::Dialect;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Marks a project that wants no UI of the app's own, or not now.
const UI_SKIPPED: &str = ".proton/ui-skipped";
/// How long a burst of changes may go on before the project is read.
const BURST: Duration = Duration::from_millis(150);

/// One input file of the project, with what it is for.
#[derive(Clone, serde::Serialize)]
pub struct InputFile {
    /// Relative to the project: `schema/app.cedarschema`.
    pub name: String,
    pub label: String,
    pub text: String,
    /// Written from the others: only to read.
    pub generated: bool,
}

#[derive(Clone)]
pub struct Open {
    pub dir: PathBuf,
    pub project: Option<Project>,
    pub error: Option<String>,
    /// Bumped on every reload, so views can tell their data is stale.
    pub version: u64,
}

/// What changed in a project's folder.
pub enum News {
    /// Only the app's own UI: its plan, its look or its last check.
    Screens,
    /// The notes on the canvas.
    Notes,
    /// What waits for an agent outside Studio, or what one said of it.
    Tasks,
    /// An agent outside Studio came or went.
    Outside,
    /// An agent changed the database.
    Database,
    /// What only a check before a release reads: a client of the app, or what
    /// a person agreed to.
    Release,
    /// The project. Whoever keeps it reads it again: read here, it could be
    /// older than what was saved meanwhile.
    Project,
}

/// The project in `dir`, or why it could not be read.
fn read(dir: &Path) -> Result<Project, String> {
    crate::operations::open(dir).map_err(|e| format!("{e:#}"))
}

/// What of a project's folder is watched, and how: only Proton's inputs and
/// the files about the app's UI, so that its `node_modules`, a running app's
/// database and the agents' files take no watch of their own. inotify takes
/// one per folder, and a user has a few thousand at most.
const WATCHED: [(&str, RecursiveMode); 7] = [
    ("", RecursiveMode::NonRecursive),
    ("schema", RecursiveMode::Recursive),
    ("migrations", RecursiveMode::Recursive),
    ("operations", RecursiveMode::Recursive),
    ("seeds", RecursiveMode::Recursive),
    ("ui", RecursiveMode::NonRecursive),
    (".proton", RecursiveMode::NonRecursive),
];
/// Where the UI's last check is, and the notes on the canvas.
const LATER: [&str; 2] = [".proton/ui", ".proton/canvas"];

/// A project's folder, watched until this is dropped: the thread that tells
/// holds the watcher only weakly.
pub struct Watching {
    _watcher: Arc<Mutex<notify::RecommendedWatcher>>,
    #[cfg(test)]
    watched: Arc<Mutex<Vec<PathBuf>>>,
}

/// The files of the app's clients, wherever `proton.toml` has them.
fn clients(dir: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let all = crate::clients::declared(dir).unwrap_or_default();
    all.into_iter().map(|(_, file)| dir.join(file))
}

/// Watch each of the folders that are there and not watched yet.
fn cover(dir: &Path, watcher: &Mutex<notify::RecommendedWatcher>, watched: &Mutex<Vec<PathBuf>>) {
    let mut watcher = watcher.lock().unwrap_or_else(|e| e.into_inner());
    let mut watched = watched.lock().unwrap_or_else(|e| e.into_inner());
    let ours = WATCHED.map(|(name, mode)| (dir.join(name), mode));
    let later = LATER.map(|name| dir.join(name)).into_iter();
    let clients = clients(dir).filter_map(|f| Some(f.parent()?.to_path_buf()));
    let alone = later
        .chain(clients)
        .map(|p| (p, RecursiveMode::NonRecursive));
    for (path, mode) in ours.into_iter().chain(alone) {
        if !watched.contains(&path) && path.is_dir() && watcher.watch(&path, mode).is_ok() {
            watched.push(path);
        }
    }
    // A folder that went takes its watch along, and may come back.
    watched.retain(|p| p.is_dir());
}

/// Whether `p` is a client of the app. Asked of each file that is nothing else,
/// so `proton.toml` is read for the few that can be one.
fn is_client(dir: &Path, p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "ts" || x == "go") && clients(dir).any(|c| c == p)
}

/// Tell of each change in `dir` until what this gives is dropped; `None`
/// when the folder cannot be watched. Bursts of changes are told once.
pub fn watch(dir: &Path, tell: impl Fn(News) + Send + 'static) -> Option<Watching> {
    let (tx, rx) = mpsc::channel::<Seen>();
    let ui = dir.join("ui");
    let ours = [
        FILE,
        crate::ui::settings::FILE,
        crate::ui::GUIDE,
        crate::ui::test::REPORT,
    ]
    .map(|f| dir.join(f));
    let inputs = [
        "schema",
        "migrations",
        "operations",
        "seeds",
        "proton.toml",
        "access.props.cedar",
        "access.tests.toml",
    ]
    .map(|f| dir.join(f));
    let folders: Vec<PathBuf> = WATCHED
        .iter()
        .map(|w| w.0)
        .chain(LATER)
        .filter(|n| !n.is_empty())
        .map(|n| dir.join(n))
        .collect();
    let notes = dir.join(crate::ui::notes::FILE);
    let tasks = dir.join(crate::studio::tasks::FILE);
    let database = dir.join(crate::mcp::TOUCHED);
    let approved = dir.join(crate::release::APPROVED);
    // Reading the project writes it.
    let types = dir.join(proton_script::TYPES_FILE);
    let root = dir.to_path_buf();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if !(ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove()) {
            return;
        }
        if ev.paths.iter().any(|p| folders.contains(p)) {
            let _ = tx.send(Seen::Folder);
        }
        // Only Proton's inputs and `ours`: a running app's database, the
        // agents' files and the rest change often, and a reload checks and
        // proves everything again.
        let input = |p: &Path| {
            let cedar = |x: &std::ffi::OsStr| x == "cedarschema" || x == "cedar";
            inputs.iter().any(|i| p.starts_with(i)) && *p != types
                || p.extension().is_some_and(cedar) && p.parent() == Some(root.as_path())
        };
        if ev.paths.iter().any(|p| input(p)) {
            let _ = tx.send(Seen::Input);
        } else if ev.paths.iter().any(|p| ours.contains(p) || *p == ui) {
            let _ = tx.send(Seen::Ui);
        } else if ev.paths.contains(&notes) {
            let _ = tx.send(Seen::Notes);
        } else if ev.paths.contains(&tasks) {
            let _ = tx.send(Seen::Tasks);
        } else if ev.paths.contains(&database) {
            let _ = tx.send(Seen::Database);
        } else if ev.paths.iter().any(|p| outside::is_one(&root, p)) {
            let _ = tx.send(Seen::Outside);
        } else if ev
            .paths
            .iter()
            .any(|p| *p == approved || is_client(&root, p))
        {
            let _ = tx.send(Seen::Release);
        }
    })
    .ok()?;
    let watcher = Arc::new(Mutex::new(watcher));
    let watched = Arc::new(Mutex::new(Vec::new()));
    cover(dir, &watcher, &watched);
    if watched.lock().ok()?.is_empty() {
        return None;
    }
    let dir = dir.to_path_buf();
    let (held, list) = (Arc::downgrade(&watcher), watched.clone());
    std::thread::spawn(move || {
        let cover = || {
            let watcher = held.upgrade()?;
            cover(&dir, &watcher, &list);
            Some(())
        };
        while let Ok(first) = rx.recv() {
            std::thread::sleep(BURST);
            let all: Vec<Seen> = std::iter::once(first).chain(rx.try_iter()).collect();
            if all.contains(&Seen::Folder) && cover().is_none() {
                return;
            }
            if all.contains(&Seen::Input) {
                tell(News::Project);
                // Reading it may have written a client in a folder of its own.
                if cover().is_none() {
                    return;
                }
            } else if all.contains(&Seen::Ui) {
                tell(News::Screens);
            }
            if all.contains(&Seen::Release) {
                tell(News::Release);
            }
            if all.contains(&Seen::Notes) {
                tell(News::Notes);
            }
            if all.contains(&Seen::Tasks) {
                tell(News::Tasks);
            }
            if all.contains(&Seen::Outside) {
                tell(News::Outside);
            }
            if all.contains(&Seen::Database) {
                tell(News::Database);
            }
        }
    });
    Some(Watching {
        _watcher: watcher,
        #[cfg(test)]
        watched,
    })
}

/// What a change in the folder was about.
#[derive(PartialEq)]
enum Seen {
    /// One of Proton's inputs.
    Input,
    /// Only the app's own UI: its plan, its look or its last check.
    Ui,
    Notes,
    Tasks,
    Outside,
    Database,
    /// Only what a check before a release reads.
    Release,
    /// A folder that is watched came or went.
    Folder,
}

/// Whether the folder has an app, or a project that cannot be read: not one
/// for a new app. Only looks: opening a project writes its types and clients.
pub fn has_app(dir: &Path) -> bool {
    read_sources(dir).map_or(true, |all| has_schema(&all))
}

fn has_schema(sources: &[Source]) -> bool {
    sources.iter().any(|s| s.name.ends_with(".cedarschema"))
}

impl Open {
    pub fn new(dir: PathBuf) -> Self {
        let dir = dir.canonicalize().unwrap_or(dir);
        let mut open = Self {
            dir,
            project: None,
            error: None,
            version: 0,
        };
        open.set(read(&open.dir));
        open
    }

    /// Read the project again now, not when its watcher tells.
    pub fn reload(&mut self) {
        self.set(read(&self.dir));
    }

    /// The compiled schema, when the sources compile.
    pub fn schema(&self) -> Option<&Schema> {
        self.project.as_ref()?.schema.as_ref()
    }

    /// Take the project as read again; one that cannot be read keeps the last.
    fn set(&mut self, loaded: Result<Project, String>) {
        match loaded {
            Ok(p) => {
                self.project = Some(p);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.version += 1;
    }

    /// Whether there is no app here yet: no schema file.
    pub fn is_empty(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| !has_schema(&p.sources))
    }

    /// The kind of database the project runs on (`proton.toml`).
    pub fn database(&self) -> Dialect {
        self.project
            .as_ref()
            .map_or(Dialect::Postgres, |p| p.database)
    }

    /// Name another kind of database in `proton.toml`.
    pub fn set_database(&self, d: Dialect) -> std::io::Result<()> {
        let text = match std::fs::read_to_string(self.dir.join("proton.toml")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            text => text.unwrap_or_default(),
        };
        self.save("proton.toml", &with_database(&text, d))
    }

    /// The input files, by role: schema, access policies, properties, tests.
    pub fn inputs(&self) -> Vec<InputFile> {
        let Some(p) = &self.project else {
            return Vec::new();
        };
        let read = |name: &str| std::fs::read_to_string(self.dir.join(name)).unwrap_or_default();
        let mut all: Vec<(String, String)> = p
            .sources
            .iter()
            .map(|s| (s.name.clone(), s.text.clone()))
            .collect();
        all.push(("access.props.cedar".into(), read("access.props.cedar")));
        all.push(("access.tests.toml".into(), read("access.tests.toml")));
        type InputKind = (&'static str, fn(&str) -> bool);
        let kinds: [InputKind; 4] = [
            ("Schema", |n| n.ends_with(".cedarschema")),
            ("Access policies", |n| {
                n.ends_with(".cedar") && !n.ends_with("access.props.cedar")
            }),
            ("Properties", |n| n == "access.props.cedar"),
            ("Tests", |n| n == "access.tests.toml"),
        ];
        let mut out: Vec<InputFile> = Vec::new();
        for (label, test) in kinds {
            let of: Vec<_> = all.iter().filter(|(n, _)| test(n)).collect();
            for (name, text) in &of {
                let short = Path::new(name)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                out.push(InputFile {
                    name: name.clone(),
                    label: if of.len() > 1 {
                        format!("{label} · {short}")
                    } else {
                        label.to_string()
                    },
                    text: text.clone(),
                    generated: false,
                });
            }
        }
        let mut more = |name: &str, label: String, text: String, generated: bool| {
            let name = name.into();
            out.push(InputFile {
                name,
                label,
                text,
                generated,
            });
        };
        let code = operations::scripts(&self.dir);
        let any = !code.is_empty();
        for (name, text) in code {
            let short = name.trim_start_matches("operations/");
            more(&name, format!("Code · {short}"), text, false);
        }
        if any {
            let types = proton_script::TYPES_FILE;
            more(types, "Types for the code".into(), read(types), true);
        }
        if self.dir.join("proton.toml").is_file() {
            let settings = read("proton.toml");
            more("proton.toml", "Settings".into(), settings, false);
        }
        out
    }

    /// Write `name` while it says `was`: what the change was worked out from.
    pub fn save_over(&self, name: &str, was: &str, text: &str) -> anyhow::Result<()> {
        crate::kept::swap(&self.dir.join(name), name, text, Some(was))
    }

    pub fn save(&self, name: &str, text: &str) -> std::io::Result<()> {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)
    }

    /// The `.cedarschema` source declaring `entity <name>`, if one does: its
    /// name and text.
    pub fn declaring(&self, name: &str) -> Option<(String, String)> {
        (self.schema_files())
            .find(|s| crate::studio::schema_edit::find_entity(&s.1, name).is_some())
    }

    /// The `.cedarschema` sources: their names and texts.
    pub fn schema_files(&self) -> impl Iterator<Item = (String, String)> + '_ {
        (self.project.iter())
            .flat_map(|p| &p.sources)
            .filter(|s| s.name.ends_with(".cedarschema"))
            .map(|s| (s.name.clone(), s.text.clone()))
    }

    /// The screens planned for the app's own UI; `None` when there is no plan.
    pub fn screens(&self) -> Result<Option<Screens>, String> {
        match std::fs::read_to_string(self.dir.join(FILE)) {
            Ok(text) => {
                (Screens::parse(&text).map(Some)).map_err(|e| format!("{FILE} cannot be read: {e}"))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("reading {FILE}: {e}")),
        }
    }

    /// Whether the app is to have no UI of its own, or not now.
    pub fn skips_ui(&self) -> bool {
        self.dir.join(UI_SKIPPED).exists()
    }

    /// Remember [`Self::skips_ui`]; a plan or a UI already there stays.
    pub fn skip_ui(&self, skip: bool) -> Result<(), String> {
        let saved = match skip {
            true => self.save(UI_SKIPPED, ""),
            false => std::fs::remove_file(self.dir.join(UI_SKIPPED)),
        };
        match saved {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(format!("cannot save {UI_SKIPPED}: {e}"))
            }
            _ => Ok(()),
        }
    }
}

/// `text`, a `proton.toml`, with `database` set to `d` and the rest as it is.
fn with_database(text: &str, d: Dialect) -> String {
    let setting = format!("database = \"{}\"", crate::db::dialect_dir(d));
    let mut lines: Vec<&str> = text.lines().collect();
    // Only what stands before the first table is a setting of its own.
    let top = lines
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let at = |key: &str| {
        lines[..top]
            .iter()
            .position(|l| l.split('=').next().is_some_and(|k| k.trim() == key))
    };
    match (at("database"), at("runtime")) {
        (Some(i), _) => lines[i] = &setting,
        (None, Some(i)) => lines.insert(i + 1, &setting),
        (None, None) => lines.insert(0, &setting),
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::{has_app, watch, with_database, Dialect, News};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_change_of_an_input_is_told() {
        let dir = std::env::temp_dir().join(format!("proton-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ui/node_modules/react/cjs")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = watch(&dir, move |n| drop(tx.send(n))).unwrap();
        let watched = |w: &super::Watching| -> Vec<String> {
            let all = w.watched.lock().unwrap();
            let all = all
                .iter()
                .map(|p| p.strip_prefix(&dir).unwrap().display().to_string());
            all.collect()
        };
        // No watch for what an app installs, nor for folders not there yet.
        assert_eq!(watched(&watcher), ["", "ui"]);
        let next = || rx.recv_timeout(Duration::from_secs(20)).unwrap();
        // A busy machine may tell of one change twice.
        let settle = || while rx.recv_timeout(Duration::from_millis(500)).is_ok() {};
        // A folder made later is watched, and what is in it seen.
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        std::fs::write(dir.join("schema/app.cedarschema"), "entity Note {};").unwrap();
        assert!(matches!(next(), News::Project));
        assert!(watched(&watcher).contains(&"schema".to_string()));
        settle();
        std::fs::create_dir_all(dir.join(".proton/ui")).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        std::fs::write(dir.join(crate::ui::test::REPORT), "{}").unwrap();
        assert!(matches!(next(), News::Screens));
        settle();
        std::fs::write(dir.join(proton_core::screens::FILE), "").unwrap();
        assert!(matches!(next(), News::Screens));
        settle();
        // The code of an operation is the project's, the types beside it are
        // written for it.
        std::fs::create_dir_all(dir.join("operations")).unwrap();
        assert!(matches!(next(), News::Project));
        settle();
        std::fs::write(dir.join("operations/lend.ts"), "").unwrap();
        assert!(matches!(next(), News::Project));
        settle();
        std::fs::write(dir.join(proton_script::TYPES_FILE), "").unwrap();
        // A client is wherever the project says.
        std::fs::create_dir_all(dir.join("web/src")).unwrap();
        let client = "[clients]\ntypescript = \"web/src/atom.ts\"\n";
        std::fs::write(dir.join("proton.toml"), client).unwrap();
        assert!(matches!(next(), News::Project));
        settle();
        std::fs::write(dir.join("web/src/app.ts"), "").unwrap();
        std::fs::write(dir.join("web/src/atom.ts"), "").unwrap();
        assert!(matches!(next(), News::Release));
        settle();
        std::fs::write(dir.join(crate::release::APPROVED), "").unwrap();
        assert!(matches!(next(), News::Release));
        settle();
        std::fs::write(dir.join("ui/node_modules/react/cjs/x.js"), "").unwrap();
        std::fs::write(dir.join("notes.txt"), "no input").unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "nothing else"
        );
        drop(watcher);
        // Its thread ends with it.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_app_goes_where_there_is_none() {
        let dir = std::env::temp_dir().join(format!("proton-has-app-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        assert!(!has_app(&dir));
        std::fs::write(dir.join("notes.txt"), "a help desk").unwrap();
        assert!(!has_app(&dir), "other files are no app");
        std::fs::write(dir.join("schema/app.cedarschema"), "entity Note {};").unwrap();
        assert!(has_app(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn asking_whether_there_is_an_app_writes_nothing() {
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let dir = std::env::temp_dir().join(format!("proton-asks-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["proton.toml", "schema", "operations/reserve.ts"] {
            let from = shop.join(file);
            let files = match from.is_dir() {
                true => std::fs::read_dir(&from)
                    .unwrap()
                    .map(|f| f.unwrap().path())
                    .collect(),
                false => vec![from],
            };
            for from in files {
                let to = dir.join(from.strip_prefix(&shop).unwrap());
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::copy(from, to).unwrap();
            }
        }
        assert!(has_app(&dir));
        // What Studio keeps for whoever works on the project.
        for kept in [proton_script::TYPES_FILE, "clients"] {
            assert!(!dir.join(kept).exists(), "{kept}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn naming_a_database_leaves_the_other_settings() {
        let set = |text| with_database(text, Dialect::Sqlite);
        let one = "runtime = \"atom\"\ndatabase = \"sqlite\"\n";
        assert_eq!(set(""), "database = \"sqlite\"\n");
        assert_eq!(set("runtime = \"atom\"\n"), one);
        assert_eq!(set("runtime = \"atom\"\ndatabase = \"postgres\"\n"), one);
        assert_eq!(
            set("# mine\n[x]\ndatabase = \"y\"\n"),
            "database = \"sqlite\"\n# mine\n[x]\ndatabase = \"y\"\n"
        );
    }
}

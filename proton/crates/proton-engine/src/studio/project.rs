//! The open project: its sources compiled by Proton, and read again whenever
//! a file in the folder changes (an edit in Studio, an agent, an editor
//! elsewhere).

use notify::{RecursiveMode, Watcher};
use proton_core::project::{self, Project};
use proton_core::schema::Schema;
use proton_core::screens::{Screens, FILE};
use proton_core::sql::Dialect;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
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
    /// The project, read again.
    Project(Box<Result<Project, String>>),
}

/// The project in `dir`, or why it could not be read.
fn read(dir: &Path) -> Result<Project, String> {
    project::load(dir).map_err(|e| format!("reading {}: {e}", dir.display()))
}

/// Tell of each change in `dir` until the watcher is dropped; `None` when the
/// folder cannot be watched. Bursts of changes are told once.
pub fn watch(
    dir: &Path,
    tell: impl Fn(News) + Send + 'static,
) -> Option<notify::RecommendedWatcher> {
    let (tx, rx) = mpsc::channel::<bool>();
    let ui = dir.join("ui");
    let ours = [
        FILE,
        crate::ui::settings::FILE,
        crate::ui::CONTRACT,
        crate::ui::test::REPORT,
    ]
    .map(|f| dir.join(f));
    let inputs = [
        "schema",
        "migrations",
        "seeds",
        "proton.toml",
        "access.props.cedar",
        "access.tests.toml",
    ]
    .map(|f| dir.join(f));
    let root = dir.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if !(ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove()) {
            return;
        }
        // Only Proton's inputs and `ours`: a running app's database, the
        // agents' files and the rest change often, and a reload checks and
        // proves everything again.
        let input = |p: &Path| {
            let cedar = |x: &std::ffi::OsStr| x == "cedarschema" || x == "cedar";
            inputs.iter().any(|i| p.starts_with(i))
                || p.extension().is_some_and(cedar) && p.parent() == Some(root.as_path())
        };
        if ev.paths.iter().any(|p| input(p)) {
            let _ = tx.send(false);
        } else if ev.paths.iter().any(|p| ours.contains(p) || *p == ui) {
            let _ = tx.send(true);
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::Recursive).ok()?;
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            std::thread::sleep(BURST);
            // Whether all that changed is the app's UI.
            tell(match rx.try_iter().fold(first, |a, b| a && b) {
                true => News::Screens,
                false => News::Project(Box::new(read(&dir))),
            });
        }
    });
    Some(watcher)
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
    pub fn set(&mut self, loaded: Result<Project, String>) {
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
            .is_some_and(|p| !p.sources.iter().any(|s| s.name.ends_with(".cedarschema")))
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
        let mut out = Vec::new();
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
                });
            }
        }
        out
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
    use super::{watch, with_database, Dialect, News};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_change_of_an_input_is_told_with_the_project_read_again() {
        let dir = std::env::temp_dir().join(format!("proton-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::create_dir_all(dir.join("ui")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = watch(&dir, move |n| drop(tx.send(n))).unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(20)).unwrap();
        std::fs::write(dir.join("notes.txt"), "no input").unwrap();
        std::fs::write(dir.join("schema/app.cedarschema"), "entity Note {};").unwrap();
        let News::Project(p) = next() else {
            panic!("the project changed")
        };
        assert_eq!(p.unwrap().sources.len(), 1);
        std::fs::write(dir.join(proton_core::screens::FILE), "").unwrap();
        assert!(matches!(next(), News::Screens));
        drop(watcher);
        // Its thread ends with it.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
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

//! The open project: its sources compiled by Proton, reloaded whenever a
//! file in the folder changes (an edit here, an agent, an editor elsewhere).

use gpui_kit::*;
use notify::{RecursiveMode, Watcher};
use proton_core::project::{self, Project};
use proton_core::sql::Dialect;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// One input file of the project, with what it is for.
#[derive(Clone)]
pub struct InputFile {
    /// Relative to the project: `schema/app.cedarschema`.
    pub name: String,
    pub label: String,
    pub text: String,
}

pub struct Workspace {
    pub dir: PathBuf,
    pub project: Option<Project>,
    pub error: Option<String>,
    /// Bumped on every reload, so views can tell their data is stale.
    pub version: u64,
    _watcher: Option<notify::RecommendedWatcher>,
}

/// The project in `dir`, or why it could not be read.
fn read(dir: &Path) -> Result<Project, String> {
    project::load(dir).map_err(|e| format!("reading {}: {e}", dir.display()))
}

pub enum WorkspaceEvent {
    Reloaded,
    /// Only the app's own UI changed: its plan, its look or its last check.
    Screens,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    pub fn new(dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let dir = dir.canonicalize().unwrap_or(dir);
        let (tx, rx) = mpsc::channel::<bool>();
        let ui = dir.join("ui");
        let ours = [
            proton_core::screens::FILE,
            proton_cli::ui::settings::FILE,
            proton_cli::ui::CONTRACT,
            proton_cli::ui::test::REPORT,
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
        let dir_ = dir.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove() {
                    // The app's UI is no input of Proton's, but for `ours`.
                    // Proton's inputs: a running app's database, the
                    // agents' files and the rest change often, and a reload
                    // checks and proves everything again.
                    let input = |p: &Path| {
                        inputs.iter().any(|i| p.starts_with(i))
                            || p.extension()
                                .is_some_and(|x| x == "cedarschema" || x == "cedar")
                                && p.parent() == Some(dir_.as_path())
                    };
                    if ev.paths.iter().any(|p| input(p)) {
                        let _ = tx.send(false);
                    } else if ev.paths.iter().any(|p| ours.contains(p) || *p == ui) {
                        let _ = tx.send(true);
                    }
                }
            }
        })
        .and_then(|mut w| w.watch(&dir, RecursiveMode::Recursive).map(|_| w))
        .ok();
        let dir_of_loop = dir.clone();
        // Poll the watcher's channel; coalesce bursts of changes into one reload.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            // Whether all that changed is the app's UI.
            if let Some(first) = rx.try_iter().reduce(|a, b| a && b) {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let only_ui = rx.try_iter().fold(first, |a, b| a && b);
                // Compiling the project takes a while: not on the UI thread.
                let loaded = if only_ui {
                    None
                } else {
                    let dir = dir_of_loop.clone();
                    Some(cx.background_spawn(async move { read(&dir) }).await)
                };
                let told = this.update(cx, |w, cx| match loaded {
                    None => cx.emit(WorkspaceEvent::Screens),
                    Some(loaded) => {
                        w.set(loaded);
                        cx.emit(WorkspaceEvent::Reloaded);
                        cx.notify();
                    }
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut w = Self {
            dir,
            project: None,
            error: None,
            version: 0,
            _watcher: watcher,
        };
        w.set(read(&w.dir));
        w
    }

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
}

/// `text`, a `proton.toml`, with `database` set to `d` and the rest as it is.
fn with_database(text: &str, d: Dialect) -> String {
    let setting = format!("database = \"{}\"", proton_cli::db::dialect_dir(d));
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
    use super::{with_database, Dialect};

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

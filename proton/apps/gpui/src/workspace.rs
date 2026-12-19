//! The open project: its sources compiled by Proton, reloaded whenever a
//! file in the folder changes (an edit here, an agent, an editor elsewhere).

use gpui_kit::*;
use notify::{RecursiveMode, Watcher};
use proton_core::project::{self, Project};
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
        // What a run and a check of the UI write for themselves.
        let beside = [".proton/ui", ".proton/browser", ".proton/files"].map(|f| dir.join(f));
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove() {
                    // The app's UI is no input of Proton's, but for these.
                    let of_ui =
                        |p: &Path| p.starts_with(&ui) || beside.iter().any(|b| p.starts_with(b));
                    let only_ui = ev.paths.iter().all(|p| of_ui(p));
                    if !only_ui || ev.paths.iter().any(|p| ours.contains(p) || *p == ui) {
                        let _ = tx.send(only_ui);
                    }
                }
            }
        })
        .and_then(|mut w| w.watch(&dir, RecursiveMode::Recursive).map(|_| w))
        .ok();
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
                let told = this.update(cx, |w, cx| {
                    if only_ui {
                        cx.emit(WorkspaceEvent::Screens);
                    } else {
                        w.reload(cx);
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
        w.load();
        w
    }

    fn load(&mut self) {
        match project::load(&self.dir) {
            Ok(p) => {
                self.project = Some(p);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("reading {}: {e}", self.dir.display())),
        }
        self.version += 1;
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load();
        cx.emit(WorkspaceEvent::Reloaded);
        cx.notify();
    }

    /// Whether there is no app here yet: no schema file.
    pub fn is_empty(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| !p.sources.iter().any(|s| s.name.ends_with(".cedarschema")))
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
        let kinds: [(&str, fn(&str) -> bool); 4] = [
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

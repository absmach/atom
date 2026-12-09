//! The open project: the folder the window shows and the agent runs in, and
//! the Studio server for it. Opening another project binds a new server,
//! stops the old one and moves the window to it.

use crate::agent::Agents;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager, State, Url};
use tauri_plugin_dialog::DialogExt;

pub struct Current {
    ui: PathBuf,
    /// The Claude Code plugin given to Claude Code agents.
    pub plugin: PathBuf,
    dir: Mutex<PathBuf>,
    server: Mutex<Option<JoinHandle<()>>>,
}

impl Current {
    pub fn new(ui: PathBuf, plugin: PathBuf) -> Self {
        Self {
            ui,
            plugin,
            dir: Mutex::new(PathBuf::new()),
            server: Mutex::new(None),
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.dir.lock().expect("project lock").clone()
    }

    /// Serve `dir` and stop the server of the previous project. Returns the
    /// address of the new one.
    pub async fn serve(&self, dir: PathBuf) -> Result<Url> {
        let server = neutron_cli::studio::bind(dir, 0, self.ui.clone()).await?;
        let url = format!("http://{}/", server.addr).parse()?;
        *self.dir.lock().expect("project lock") = server.dir.clone();
        let task = tauri::async_runtime::spawn(async move {
            if let Err(e) = server.run().await {
                eprintln!("Studio server stopped: {e:#}");
            }
        });
        if let Some(old) = self.server.lock().expect("project lock").replace(task) {
            old.abort();
        }
        Ok(url)
    }
}

pub fn title(dir: &Path) -> String {
    format!("Neutron Studio · {}", dir.display())
}

/// Ask for a project folder and open it in the window. `false` when the
/// dialog was cancelled.
#[tauri::command]
pub async fn open_project(
    app: AppHandle,
    current: State<'_, Current>,
    agents: State<'_, Agents>,
) -> Result<bool, String> {
    let picked = app
        .dialog()
        .file()
        .set_title("Open a Neutron project")
        .set_directory(current.dir())
        .blocking_pick_folder();
    let Some(picked) = picked else {
        return Ok(false);
    };
    let dir = picked.into_path().map_err(|e| e.to_string())?;
    agents.stop();
    let url = current.serve(dir).await.map_err(|e| format!("{e:#}"))?;
    let window = app.get_webview_window("main").ok_or("no window")?;
    window
        .set_title(&title(&current.dir()))
        .map_err(|e| e.to_string())?;
    window.navigate(url).map_err(|e| e.to_string())?;
    Ok(true)
}

/// The window's settings (where the agent pane sits, whether it is
/// collapsed), kept in the app's config folder: the page's own storage is
/// tied to the server's port, which changes on every start.
fn prefs_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("prefs.json"))
}

#[tauri::command]
pub fn prefs_load(app: AppHandle) -> serde_json::Value {
    prefs_file(&app)
        .ok()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

#[tauri::command]
pub fn prefs_save(app: AppHandle, prefs: serde_json::Value) -> Result<(), String> {
    let f = prefs_file(&app)?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(f, prefs.to_string()).map_err(|e| e.to_string())
}

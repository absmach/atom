//! Atom Studio in windows of its own: `atom-studio [project]`.
//!
//! Each project has a window, and a server in this process that the window
//! shows. The pages reach nothing but that server: they are given none of
//! Tauri's commands.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod pinch;

use anyhow::{Context as _, Result};
use proton_engine::studio::recent;
use proton_server::{Server, Windows};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::async_runtime::{block_on, spawn, JoinHandle};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager as _, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt as _, MessageDialogKind};
use tokio::sync::oneshot;

/// The server of a window, by the window's label.
struct Shown {
    dir: PathBuf,
    stop: oneshot::Sender<()>,
    ended: JoinHandle<()>,
}

#[derive(Default)]
struct Projects {
    shown: Mutex<HashMap<String, Shown>>,
    /// The windows a project's window opened, such as a terminal of its own,
    /// by the label of that window: they close with it.
    popped: Mutex<HashMap<String, Vec<String>>>,
    /// Those whose window is closed, until what they ran has ended.
    ending: Mutex<Vec<JoinHandle<()>>>,
    opened: std::sync::atomic::AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a page may ask of this program.
struct Host(AppHandle);

impl Windows for Host {
    fn open(&self, dir: PathBuf) {
        let app = self.0.clone();
        // Not on the thread of the page's own server.
        std::thread::spawn(move || say(&app, open(&app, &dir)));
    }

    fn choose(&self) {
        choose(&self.0);
    }
}

fn say(app: &AppHandle, done: Result<()>) {
    if let Err(e) = done {
        app.dialog()
            .message(format!("{e:#}"))
            .title("Atom Studio")
            .kind(MessageDialogKind::Error)
            .show(|_| {});
    }
}

/// Ask for a folder and open it. Without any window, there is nothing left
/// to do when none is chosen.
fn choose(app: &AppHandle) {
    let of = app.clone();
    app.dialog()
        .file()
        .set_title("Open a project, or an empty folder for a new app")
        .pick_folder(move |chosen| {
            std::thread::spawn(move || {
                if let Some(dir) = chosen.and_then(|c| c.into_path().ok()) {
                    say(&of, open(&of, &dir));
                }
                if of.webview_windows().is_empty() {
                    of.exit(0);
                }
            });
        });
}

/// Show the project in `dir`: the window it is open in, else a new one.
fn open(app: &AppHandle, dir: &Path) -> Result<()> {
    // A folder that is not there yet is where a new app goes.
    std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    let dir = dir.canonicalize()?;
    let projects = app.state::<Projects>();
    let label = lock(&projects.shown)
        .iter()
        .find(|(_, s)| s.dir == dir)
        .map(|(label, _)| label.clone());
    if let Some(window) = label.and_then(|l| app.get_webview_window(&l)) {
        window.unminimize()?;
        return Ok(window.set_focus()?);
    }
    let host: Arc<dyn Windows> = Arc::new(Host(app.clone()));
    let server = block_on(Server::within(dir.clone(), 0, Some(host)))?;
    let (url, own) = (server.url(), format!("http://{}/", server.addr()));
    let canvas = server.canvas();
    let (stop, stopped) = oneshot::channel();
    let ended = spawn(async move {
        let stopped = async {
            let _ = stopped.await;
        };
        if let Err(e) = server.run(stopped).await {
            eprintln!("error: {e:#}");
        }
    });
    let next = &projects.opened;
    let label = format!(
        "project-{}",
        next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let shown = Shown {
        dir: dir.clone(),
        stop,
        ended,
    };
    lock(&projects.shown).insert(label.clone(), shown);
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
    let (width, height, maximized) = size();
    let (of, parent, mine) = (app.clone(), label.clone(), own.clone());
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url.parse()?))
        .title(format!("{name} · Atom Studio"))
        .inner_size(width, height)
        .min_inner_size(720., 480.)
        .maximized(maximized)
        // The window shows its own server, and the app's screens that are
        // framed on the canvas: the webview asks about frames too, and does
        // not say which it asks about. Any other address is for the person's
        // browser.
        .on_navigation(move |to| {
            let ours = to.as_str().starts_with(&own)
                || canvas()
                    .and_then(|c| tauri::Url::parse(&c).ok())
                    .is_some_and(|c| c.origin() == to.origin());
            if !ours {
                browse(to.as_str());
            }
            ours
        })
        // A page of its own server, such as a terminal popped out, in a
        // window of its own; any other address in the person's browser.
        .on_new_window(move |to, features| {
            if !to.as_str().starts_with(&mine) {
                browse(to.as_str());
                return NewWindowResponse::Deny;
            }
            match pop(&of, &parent, to, features, &mine) {
                Ok(window) => NewWindowResponse::Create { window },
                Err(e) => {
                    say(&of, Err(e));
                    NewWindowResponse::Deny
                }
            }
        })
        .build();
    match built {
        Ok(window) => own_pinch(&window)?,
        Err(e) => {
            close(app, &label);
            return Err(e.into());
        }
    }
    recent::remember(&dir);
    Ok(())
}

/// A window a project's window opened on its own server, which closes with it.
fn pop(
    app: &AppHandle,
    parent: &str,
    to: tauri::Url,
    features: tauri::webview::NewWindowFeatures,
    own: &str,
) -> Result<tauri::WebviewWindow> {
    let projects = app.state::<Projects>();
    let n = projects
        .opened
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let label = format!("{parent}-pop-{n}");
    let own = own.to_string();
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(to))
        // Its size, and on Linux the web context it shares with its opener.
        .window_features(features)
        .title("Atom Studio")
        .on_navigation(move |to| {
            let ours = to.as_str().starts_with(&own);
            if !ours {
                browse(to.as_str());
            }
            ours
        })
        .on_new_window(|to, _| {
            browse(to.as_str());
            NewWindowResponse::Deny
        })
        .build()?;
    own_pinch(&window)?;
    lock(&projects.popped)
        .entry(parent.to_string())
        .or_default()
        .push(label);
    Ok(window)
}

/// A pinch is for the page to zoom what it zooms, not for the webview to make
/// the whole page larger.
fn own_pinch(_window: &tauri::WebviewWindow) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    _window.with_webview(|view| pinch::to_page(&view.inner()))?;
    Ok(())
}

fn browse(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = open::that_detached(url);
    }
}

/// End the server of a window, and what it ran, and close the windows it
/// opened.
fn close(app: &AppHandle, label: &str) {
    let projects = app.state::<Projects>();
    let popped = lock(&projects.popped).remove(label).unwrap_or_default();
    for window in popped.iter().filter_map(|l| app.get_webview_window(l)) {
        let _ = window.close();
    }
    let shown = lock(&projects.shown).remove(label);
    if let Some(shown) = shown {
        let _ = shown.stop.send(());
        lock(&projects.ending).push(shown.ended);
    }
}

const SIZE: &str = "studio-window";

/// The size the last window had, and whether it filled the screen.
fn size() -> (f64, f64, bool) {
    let text = recent::setting(SIZE).and_then(|f| std::fs::read_to_string(f).ok());
    let text = text.unwrap_or_default();
    let mut each = text.split_whitespace();
    let mut number = |or: f64| {
        let n = each.next().and_then(|n| n.parse().ok());
        n.filter(|n| (400. ..=10_000.).contains(n)).unwrap_or(or)
    };
    let (width, height) = (number(1480.), number(920.));
    (width, height, each.next() == Some("maximized"))
}

fn keep_size(window: &tauri::Window) -> Option<()> {
    let file = recent::setting(SIZE)?;
    let maximized = window.is_maximized().ok()?;
    let (mut width, mut height, _) = size();
    // What it goes back to when it no longer fills the screen.
    if !maximized {
        let now = window.inner_size().ok()?;
        let now = now.to_logical::<f64>(window.scale_factor().ok()?);
        (width, height) = (now.width, now.height);
    }
    let how = if maximized { " maximized" } else { "" };
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(file, format!("{width:.0} {height:.0}{how}\n")).ok()
}

/// Told to end, as when the person logs out: as if every window were closed.
#[cfg(unix)]
async fn ended(app: AppHandle) {
    use tokio::signal::unix::{signal, SignalKind};
    if let Ok(mut told) = signal(SignalKind::terminate()) {
        told.recv().await;
        app.exit(0);
    }
}

fn main() {
    // The servers of the windows run on this, not on a worker per core.
    let runtime = match proton_server::runtime() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
    };
    tauri::async_runtime::set(runtime.handle().clone());
    let first = std::env::args_os().nth(1).map(PathBuf::from);
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Projects::default())
        .on_window_event(|window, event| match event {
            // The size of a project's window, not of one it opened.
            WindowEvent::CloseRequested { .. } if !window.label().contains("-pop-") => {
                keep_size(window);
            }
            WindowEvent::Destroyed => close(window.app_handle(), window.label()),
            _ => {}
        })
        .setup(move |app| {
            #[cfg(unix)]
            spawn(ended(app.handle().clone()));
            match first.or_else(recent::last) {
                Some(dir) => open(app.handle(), &dir)?,
                None => choose(app.handle()),
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(2);
        }
    };
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            let labels: Vec<String> = {
                let projects = app.state::<Projects>();
                let shown = lock(&projects.shown);
                shown.keys().cloned().collect()
            };
            for label in labels {
                close(app, &label);
            }
            // A run stops its Atom, which must not outlive the window.
            let ending = std::mem::take(&mut *lock(&app.state::<Projects>().ending));
            for ended in ending {
                let _ = block_on(ended);
            }
        }
    });
}

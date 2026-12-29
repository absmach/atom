//! Atom Studio in windows of its own: `atom-studio [project]`.
//!
//! A window shows a project from a server in this process, and goes from one
//! project to another by way of their servers. The pages reach nothing but
//! that server: they are given none of Tauri's commands.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod pinch;

use anyhow::{ensure, Context as _, Result};
use proton_engine::studio::{project, recent};
use proton_server::{Server, Windows};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::async_runtime::{block_on, spawn, JoinHandle};
use tauri::webview::{Color, NewWindowResponse};
use tauri::{
    AppHandle, Manager as _, RunEvent, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::{DialogExt as _, MessageDialogKind};
use tokio::sync::oneshot;

/// A project's server.
struct Shown {
    dir: PathBuf,
    /// What the addresses of its pages begin with.
    own: String,
    /// Where the app's screens on its canvas come from.
    canvas: Box<dyn Fn() -> Option<String> + Send>,
    stop: oneshot::Sender<()>,
    ended: JoinHandle<()>,
}

/// The servers of a window.
#[derive(Default)]
struct Servers {
    /// The one it shows, and after it the one it was told to go to. Until
    /// that has come, the person may still choose to stay.
    all: Vec<Shown>,
    /// What the pages of those it left began with.
    left: Vec<String>,
}

#[derive(Default)]
struct Projects {
    /// By the window's label.
    shown: Mutex<HashMap<String, Servers>>,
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

/// What the pages of a window may ask of this program.
struct Host {
    app: AppHandle,
    window: String,
}

impl Host {
    /// The window to show another project in.
    fn window(&self, beside: bool) -> Option<String> {
        (!beside).then(|| self.window.clone())
    }
}

impl Windows for Host {
    fn open(&self, dir: PathBuf, beside: bool) {
        let (app, window) = (self.app.clone(), self.window(beside));
        // Not on the thread of the page's own server.
        std::thread::spawn(move || say(&app, open(&app, &dir, window)));
    }

    fn choose(&self, beside: bool) {
        choose(&self.app, self.window(beside));
    }

    fn create(&self, beside: bool) {
        create(&self.app, self.window(beside), &self.window);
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

/// Ask for a folder and open it, in `window` if one is given. Without any
/// window, there is nothing left to do when none is chosen.
fn choose(app: &AppHandle, window: Option<String>) {
    let of = app.clone();
    app.dialog()
        .file()
        .set_title("Open a project, or an empty folder for a new app")
        .pick_folder(move |chosen| {
            std::thread::spawn(move || {
                if let Some(dir) = chosen.and_then(|c| c.into_path().ok()) {
                    say(&of, open(&of, &dir, window));
                }
                if of.webview_windows().is_empty() {
                    of.exit(0);
                }
            });
        });
}

/// Ask for a folder for a new app, or let one be made, and open it: Studio
/// asks there what to build. The dialog begins beside the project that the
/// window `from` shows.
fn create(app: &AppHandle, window: Option<String>, from: &str) {
    let beside = lock(&app.state::<Projects>().shown)
        .get(from)
        .and_then(|s| Some(s.all.first()?.dir.parent()?.to_path_buf()));
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Choose or create a folder for the new project");
    if let Some(dir) = beside {
        dialog = dialog.set_directory(dir);
    }
    let of = app.clone();
    dialog.pick_folder(move |chosen| {
        std::thread::spawn(move || {
            if let Some(dir) = chosen.and_then(|c| c.into_path().ok()) {
                say(&of, open_new(&of, &dir, window));
            }
        });
    });
}

/// Open `dir` for a new app, unless it has one.
fn open_new(app: &AppHandle, dir: &Path, window: Option<String>) -> Result<()> {
    ensure!(
        !project::has_app(dir),
        "{} already has a project. Choose another folder for the new one, or \
         open this one with “Open a folder…”.",
        dir.display()
    );
    open(app, dir, window)
}

/// Show the project in `dir`: the window it is open in, else `window`, else
/// a new one.
fn open(app: &AppHandle, dir: &Path, window: Option<String>) -> Result<()> {
    // A folder that is not there yet is where a new app goes.
    std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    let dir = dir.canonicalize()?;
    let projects = app.state::<Projects>();
    let label = lock(&projects.shown)
        .iter()
        .find(|(_, s)| s.all.first().is_some_and(|s| s.dir == dir))
        .map(|(label, _)| label.clone());
    if let Some(window) = label.and_then(|l| app.get_webview_window(&l)) {
        window.unminimize()?;
        return Ok(window.set_focus()?);
    }
    let window = window.and_then(|l| app.get_webview_window(&l));
    let label = match &window {
        Some(window) => window.label().to_string(),
        None => {
            let next = &projects.opened;
            let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format!("project-{n}")
        }
    };
    let host: Arc<dyn Windows> = Arc::new(Host {
        app: app.clone(),
        window: label.clone(),
    });
    let server = block_on(Server::within(dir.clone(), 0, Some(host)))?;
    let (url, own) = (server.url(), format!("http://{}/", server.addr()));
    let canvas = Box::new(server.canvas());
    let (stop, stopped) = oneshot::channel();
    let ended = spawn(async move {
        let stopped = async {
            let _ = stopped.await;
        };
        if let Err(e) = server.run(stopped).await {
            eprintln!("error: {e:#}");
        }
    });
    let shown = Shown {
        dir: dir.clone(),
        own,
        canvas,
        stop,
        ended,
    };
    // One it was to go to before, and did not.
    let given_up = {
        let mut all = lock(&projects.shown);
        let servers = all.entry(label.clone()).or_default();
        let given_up = servers.all.split_off(servers.all.len().min(1));
        servers.all.push(shown);
        given_up
    };
    end(app, given_up);
    match window {
        Some(window) => window.navigate(url.parse()?)?,
        // It begins with the logo, which the page shows for `new`.
        None => new_window(app, &label, format!("{url}&new").parse()?)
            .inspect_err(|_| close(app, &label))?,
    }
    recent::remember(&dir);
    Ok(())
}

/// A window for projects, which shows the one at `url` first.
fn new_window(app: &AppHandle, label: &str, url: tauri::Url) -> Result<()> {
    let (width, height, maximized) = size();
    let (of, here) = (app.clone(), label.to_string());
    let (parent, goes) = (app.clone(), here.clone());
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title("Atom Studio")
        .inner_size(width, height)
        .min_inner_size(720., 480.)
        .maximized(maximized)
        // The window shows its own server, and the app's screens that are
        // framed on the canvas: the webview asks about frames too, and does
        // not say which it asks about. Any other address is for the person's
        // browser, but for a page of a project it left.
        .on_navigation(move |to| {
            let ours = ours(&of, &here, to, true);
            if !ours && !left(&of, &here, to) {
                browse(to.as_str());
            }
            ours
        })
        // A page of its own server, such as a terminal popped out, in a
        // window of its own; any other address in the person's browser.
        .on_new_window(move |to, features| {
            if !ours(&parent, &goes, &to, false) {
                browse(to.as_str());
                return NewWindowResponse::Deny;
            }
            match pop(&parent, &goes, to, features) {
                Ok(window) => NewWindowResponse::Create { window },
                Err(e) => {
                    say(&parent, Err(e));
                    NewWindowResponse::Deny
                }
            }
        })
        .on_page_load(|window, load| came(&window, load.url()))
        // Until it has its color, which takes a window to know.
        .visible(false)
        .build()?;
    let _ = window.set_background_color(Some(background(window.theme()?)));
    window.show()?;
    Ok(own_pinch(&window)?)
}

/// What the page begins with, `--background` in its styles, so that no empty
/// window of another color comes before it.
fn background(theme: Theme) -> Color {
    match theme {
        Theme::Dark => Color(0x0b, 0x0a, 0x12, 0xff),
        _ => Color(0xf9, 0xf8, 0xfd, 0xff),
    }
}

/// Whether `to` is of a server of this window, or, with `framed`, of the
/// app's screens on its canvas.
fn ours(app: &AppHandle, label: &str, to: &tauri::Url, framed: bool) -> bool {
    let projects = app.state::<Projects>();
    let shown = lock(&projects.shown);
    let mut all = shown.get(label).into_iter().flat_map(|s| &s.all);
    all.any(|s| {
        let canvas = || tauri::Url::parse(&(s.canvas)()?).ok();
        to.as_str().starts_with(&s.own)
            || framed && canvas().is_some_and(|c| c.origin() == to.origin())
    })
}

/// Whether `to` is a page of a project this window no longer shows, which
/// going back leads to: nothing answers there.
fn left(app: &AppHandle, label: &str, to: &tauri::Url) -> bool {
    let projects = app.state::<Projects>();
    let shown = lock(&projects.shown);
    let mut left = shown.get(label).into_iter().flat_map(|s| &s.left);
    left.any(|own| to.as_str().starts_with(own))
}

/// A page has come in a window. When it is of the project the window was told
/// to go to, the one it showed is left: its server ends, with what it ran.
fn came(window: &tauri::WebviewWindow, at: &tauri::Url) {
    let (app, label) = (window.app_handle(), window.label());
    let (gone, dir) = {
        let projects = app.state::<Projects>();
        let mut shown = lock(&projects.shown);
        let Some(servers) = shown.get_mut(label) else {
            return;
        };
        let here = |s: &Shown| at.as_str().starts_with(&s.own);
        let Some(i) = servers.all.iter().position(here) else {
            return;
        };
        let gone: Vec<Shown> = servers.all.drain(..i).collect();
        servers.left.extend(gone.iter().map(|s| s.own.clone()));
        (gone, servers.all[0].dir.clone())
    };
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
    let _ = window.set_title(&format!("{name} · Atom Studio"));
    if !gone.is_empty() {
        close_popped(app, label);
        end(app, gone);
    }
}

/// A window a project's window opened on its own server, which closes with it.
fn pop(
    app: &AppHandle,
    parent: &str,
    to: tauri::Url,
    features: tauri::webview::NewWindowFeatures,
) -> Result<tauri::WebviewWindow> {
    let projects = app.state::<Projects>();
    let n = projects
        .opened
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let label = format!("{parent}-pop-{n}");
    let (of, opener) = (app.clone(), parent.to_string());
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(to))
        // Its size, and on Linux the web context it shares with its opener.
        .window_features(features)
        .title("Atom Studio")
        .on_navigation(move |to| {
            let ours = ours(&of, &opener, to, false);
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

/// A project's window is closed: end its server, and what that ran, and close
/// the windows it opened.
fn close(app: &AppHandle, label: &str) {
    close_popped(app, label);
    let servers = lock(&app.state::<Projects>().shown).remove(label);
    end(app, servers.unwrap_or_default().all);
}

fn close_popped(app: &AppHandle, label: &str) {
    let popped = lock(&app.state::<Projects>().popped).remove(label);
    let labels = popped.unwrap_or_default();
    for window in labels.iter().filter_map(|l| app.get_webview_window(l)) {
        let _ = window.close();
    }
}

fn end(app: &AppHandle, servers: Vec<Shown>) {
    for shown in servers {
        let _ = shown.stop.send(());
        lock(&app.state::<Projects>().ending).push(shown.ended);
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

const USAGE: &str = "\
Atom Studio, in a window of its own.

Usage: atom-studio [project]

  project        its folder, made when it is not there; the last one without it
  -h, --help     this text
  -V, --version  the version";

/// The folder to open, or what to print, and whether that was asked for.
fn asked(first: Option<OsString>) -> Result<Option<PathBuf>, (String, bool)> {
    let Some(first) = first else { return Ok(None) };
    match first.to_str() {
        Some("-h" | "--help") => Err((USAGE.into(), true)),
        Some("-V" | "--version") => Err((
            concat!("atom-studio ", env!("CARGO_PKG_VERSION")).into(),
            true,
        )),
        Some(o) if o.starts_with('-') => Err((format!("no option {o}\n\n{USAGE}"), false)),
        _ => Ok(Some(first.into())),
    }
}

fn main() {
    let first = match asked(std::env::args_os().nth(1)) {
        Ok(first) => first,
        Err((text, true)) => return println!("{text}"),
        Err((text, false)) => {
            eprintln!("{text}");
            std::process::exit(2);
        }
    };
    // The servers of the windows run on this, not on a worker per core.
    let runtime = match proton_server::runtime() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
    };
    tauri::async_runtime::set(runtime.handle().clone());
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
                Some(dir) => open(app.handle(), &dir, None)?,
                None => choose(app.handle(), None),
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

#[cfg(test)]
mod tests {
    use super::asked;
    use std::path::PathBuf;

    #[test]
    fn an_option_is_not_a_folder() {
        let asked = |a: &str| asked(Some(a.into()));
        for (option, known) in [("--help", true), ("-V", true), ("--fresh", false)] {
            assert_eq!(asked(option).unwrap_err().1, known, "{option}");
        }
        assert_eq!(asked("./--help"), Ok(Some(PathBuf::from("./--help"))));
        assert_eq!(super::asked(None), Ok(None));
    }
}

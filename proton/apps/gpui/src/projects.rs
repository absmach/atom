//! The projects Studio knows: a window for each one open, and the ones
//! opened lately, kept in `~/.config/proton/studio-recent`, newest first.

use crate::studio::Studio;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    Sizable as _, WindowExt as _,
};
use gpui_kit::*;
use proton_studio::recent::{label, recent};
use std::path::{Path, PathBuf};

/// The windows open now, by the project each shows.
#[derive(Default)]
struct Windows(Vec<(PathBuf, AnyWindowHandle)>);

impl Global for Windows {}

/// Show the project in `dir`: the window it is open in, else a new one.
pub fn open(dir: PathBuf, cx: &mut App) -> anyhow::Result<()> {
    let dir = dir.canonicalize().unwrap_or(dir);
    let windows = &mut cx.default_global::<Windows>().0;
    if let Some(at) = windows.iter().position(|(d, _)| *d == dir) {
        let handle = windows[at].1;
        if handle.update(cx, |_, w, _| w.activate_window()).is_ok() {
            return Ok(());
        }
        // That window is closed.
        cx.default_global::<Windows>().0.remove(at);
    }
    let workspace = cx.new(|cx| Workspace::new(dir.clone(), cx));
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(format!("Proton Studio · {}", dir.display()).into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::centered(None, size(px(1480.), px(920.)), cx)),
        // The desktop's entry of the same name gives the window its icon.
        app_id: Some("proton-studio".into()),
        ..Default::default()
    };
    let (handle, _) = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| Studio::new(workspace, window, cx))
    })?;
    cx.default_global::<Windows>().0.push((dir, handle));
    Ok(())
}

/// Open `dir` from `window`, which says so when it cannot.
fn open_from(dir: PathBuf, window: &mut Window, cx: &mut App) {
    if let Err(e) = open(dir, cx) {
        window.push_notification(Notification::error(format!("{e:#}")), cx);
    }
}

/// Ask for a folder with the system's own dialog, and open it.
fn pick(window: &mut Window, cx: &mut App) {
    let answer = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open".into()),
    });
    window
        .spawn(cx, async move |cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| match answer {
                Ok(Ok(Some(paths))) => {
                    for dir in paths {
                        open_from(dir, window, cx);
                    }
                }
                Ok(Err(e)) => {
                    let note = format!(
                        "The system's folder dialog did not open ({e}). \
                         Run `proton-studio <folder>` instead."
                    );
                    window.push_notification(Notification::error(note), cx);
                }
                Ok(Ok(None)) | Err(_) => {}
            });
        })
        .detach();
}

/// The open project's name, with a menu of the others.
pub fn menu(dir: &Path) -> impl IntoElement {
    let dir = dir.to_path_buf();
    let name = dir.file_name().unwrap_or(dir.as_os_str());
    Button::new("project")
        .ghost()
        .small()
        .label(name.to_string_lossy().into_owned())
        .dropdown_caret(true)
        .tooltip(format!("{}: open another project", dir.display()))
        .dropdown_menu(move |menu, _, _| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let others: Vec<PathBuf> = recent().into_iter().filter(|p| *p != dir).collect();
            let mut menu = menu.item(
                PopupMenuItem::new("Open a folder…").on_click(|_, window, cx| pick(window, cx)),
            );
            if !others.is_empty() {
                menu = menu.separator().label("Recent projects");
            }
            for p in others {
                let text = label(&p, home.as_deref());
                menu = menu.item(
                    PopupMenuItem::new(text)
                        .on_click(move |_, window, cx| open_from(p.clone(), window, cx)),
                );
            }
            menu
        })
}

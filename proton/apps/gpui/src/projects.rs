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
use std::path::{Path, PathBuf};

const KEPT: usize = 10;

/// The windows open now, by the project each shows.
#[derive(Default)]
struct Windows(Vec<(PathBuf, AnyWindowHandle)>);

impl Global for Windows {}

/// Studio's own file `name`, in the user's settings.
pub fn setting(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("proton").join(name))
}

/// The projects in `text`, one a line, with `dir` put first when given.
fn with(text: &str, dir: Option<&Path>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = dir.map(Path::to_path_buf).into_iter().collect();
    for p in text.lines().filter(|l| !l.is_empty()).map(PathBuf::from) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    all.truncate(KEPT);
    all
}

/// The projects opened lately that are still there.
fn recent() -> Vec<PathBuf> {
    let text = setting("studio-recent")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    let mut all = with(&text, None);
    all.retain(|p| p.is_dir());
    all
}

/// The project opened last that is still there.
pub fn last() -> Option<PathBuf> {
    recent().into_iter().next()
}

/// Put `dir` first among the recent projects.
pub fn remember(dir: &Path) {
    let Some(file) = setting("studio-recent") else {
        return;
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let lines: Vec<String> = with(&text, Some(dir))
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, lines.join("\n") + "\n");
}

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

/// `webshop · ~/work`: the folder, and where it is.
fn label(dir: &Path, home: Option<&Path>) -> String {
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
    let parent = dir.parent().unwrap_or(dir);
    match home.and_then(|h| parent.strip_prefix(h).ok()) {
        Some(p) if p.as_os_str().is_empty() => format!("{name} · ~"),
        Some(p) => format!("{name} · ~/{}", p.display()),
        None => format!("{name} · {}", parent.display()),
    }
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

#[cfg(test)]
mod tests {
    use super::{label, with, KEPT};
    use std::path::{Path, PathBuf};

    #[test]
    fn a_project_opened_again_moves_to_the_front() {
        let all = with("/a\n/b\n\n/c\n", Some(Path::new("/b")));
        assert_eq!(all, ["/b", "/a", "/c"].map(PathBuf::from));
    }

    #[test]
    fn only_the_latest_are_kept() {
        let text: String = (0..20).map(|i| format!("/p{i}\n")).collect();
        let all = with(&text, Some(Path::new("/new")));
        assert_eq!(all.len(), KEPT);
        assert_eq!(all[0], Path::new("/new"));
    }

    #[test]
    fn a_label_says_where_the_folder_is() {
        let home = Some(Path::new("/home/ana"));
        assert_eq!(
            label(Path::new("/home/ana/work/shop"), home),
            "shop · ~/work"
        );
        assert_eq!(label(Path::new("/home/ana/shop"), home), "shop · ~");
        assert_eq!(label(Path::new("/srv/shop"), home), "shop · /srv");
    }
}

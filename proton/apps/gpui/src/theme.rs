//! Studio's look: black and yellow, or white and yellow. The choice is kept
//! between launches in `~/.config/proton/studio-theme`.

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeSet};
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;

const THEMES: &str = include_str!("proton-theme.json");

fn saved() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("proton/studio-theme"))
}

/// Install both themes and switch to the one chosen last (dark at first).
pub fn init(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(THEMES).expect("the bundled theme parses");
    Theme::update(cx, |t| {
        for config in set.themes {
            if config.mode.is_dark() {
                t.dark_theme = Rc::new(config);
            } else {
                t.light_theme = Rc::new(config);
            }
        }
    });
    let light = saved()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| s.trim() == "light");
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
}

/// Switch between the dark and the light theme, and remember the choice.
pub fn toggle(window: &mut Window, cx: &mut App) {
    let mode = if cx.global::<Theme>().is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, Some(window), cx);
    if let Some(p) = saved() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, if mode.is_dark() { "dark" } else { "light" });
    }
    window.refresh();
}

//! The files that come with Proton.

use std::path::{Path, PathBuf};

/// The folder that holds `marker`: what `var` names; next to an installed
/// program, `<prefix>/share/proton/<installed>`; or `repo` in this repository.
pub fn folder(var: &str, installed: &str, repo: &str, marker: &str) -> PathBuf {
    if let Some(d) = std::env::var_os(var) {
        return PathBuf::from(d);
    }
    let installed = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.join("share/proton").join(installed)));
    match installed {
        Some(d) if d.join(marker).exists() => d,
        _ => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(repo),
    }
}

/// Where the Claude Code plugin (the Cedar skill and the MCP server) is.
pub fn plugin_dir() -> PathBuf {
    folder(
        "PROTON_PLUGIN_DIR",
        "plugin",
        "plugin",
        ".claude-plugin/plugin.json",
    )
}

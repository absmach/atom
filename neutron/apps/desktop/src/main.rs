//! Neutron Studio as a desktop app. It runs the Studio server in process on
//! a free port of 127.0.0.1 and opens a window on it; beside the proofs, an
//! agent pane runs the developer's own Claude Code or Codex in a terminal,
//! with Neutron's MCP tools already configured.
//!
//! `neutron-studio [project]` opens the project (default: the current
//! folder); **Open project** in the window switches to another. `neutron-studio mcp [project]` is the MCP server the agents are
//! given; it is the same binary, so the app needs nothing else installed.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod project;

use std::path::PathBuf;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("mcp") {
        let dir = args
            .get(1)
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        if let Err(e) = neutron_cli::mcp::serve(dir) {
            eprintln!("error: {e:#}");
            std::process::exit(2);
        }
        return;
    }
    let project = args
        .first()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(agent::Agents::default())
        .invoke_handler(tauri::generate_handler![
            project::open_project,
            project::prefs_load,
            project::prefs_save,
            agent::agent_start,
            agent::agent_write,
            agent::agent_resize,
            agent::agent_stop
        ])
        .setup(move |app| {
            // The repository's build in development (the copy among the
            // resources is taken at compile time and goes stale); the
            // bundled one when installed.
            let resources = app.path().resource_dir().ok();
            let bundled = |name: &str, marker: &str| {
                let d = resources.as_ref()?.join(name);
                (!cfg!(debug_assertions) && d.join(marker).exists()).then_some(d)
            };
            let ui = bundled("studio", "index.html").unwrap_or_else(neutron_cli::studio::ui_dir);
            let plugin = bundled("plugin", ".claude-plugin/plugin.json")
                .unwrap_or_else(neutron_cli::studio::plugin_dir);
            let current = project::Current::new(ui, plugin);
            let url = tauri::async_runtime::block_on(current.serve(project.clone()))?;
            let title = project::title(&current.dir());
            app.manage(current);
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title(title)
                .inner_size(1480.0, 920.0)
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Neutron Studio failed to start")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<agent::Agents>().stop();
            }
        });
}

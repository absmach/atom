//! Neutron Studio as a desktop app. It runs the Studio server in process on
//! a free port of 127.0.0.1 and opens a window on it; beside the proofs, an
//! agent pane runs the developer's own Claude Code or Codex in a terminal,
//! with Neutron's MCP tools already configured.
//!
//! `neutron-studio [project]` opens the project (default: the current
//! folder). `neutron-studio mcp [project]` is the MCP server the agents are
//! given; it is the same binary, so the app needs nothing else installed.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;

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
        .manage(agent::Agents::default())
        .invoke_handler(tauri::generate_handler![
            agent::agent_start,
            agent::agent_write,
            agent::agent_resize,
            agent::agent_stop
        ])
        .setup(move |app| {
            // The repository's build in development (the copy among the
            // resources is taken at compile time and goes stale); the
            // bundled one when installed.
            let bundled = app.path().resource_dir().map(|d| d.join("studio")).ok();
            let ui = match bundled {
                Some(d) if !cfg!(debug_assertions) && d.join("index.html").exists() => d,
                _ => neutron_cli::studio::ui_dir(),
            };
            let server =
                tauri::async_runtime::block_on(neutron_cli::studio::bind(project.clone(), 0, ui))?;
            let url = format!("http://{}/", server.addr);
            let title = format!("Neutron Studio · {}", server.dir.display());
            app.manage(agent::Project(server.dir.clone()));
            tauri::async_runtime::spawn(async move {
                if let Err(e) = server.run().await {
                    eprintln!("Studio server stopped: {e:#}");
                }
            });
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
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

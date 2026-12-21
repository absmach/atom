//! Proton Studio, native (GPUI). `proton-gpui [project]` opens the project
//! (default: the current folder; made when missing); `proton-gpui mcp [project]` is Proton's
//! MCP server, so agents started from the app need nothing else installed.

mod agent;
mod agent_context;
mod answers;
mod build;
mod database;
mod db_dialog;
mod docs;
mod explorer;
mod graph;
mod inspect;
mod layout;
mod matrix;
mod model_edit;
mod new_app;
mod next;
mod projects;
mod proofs;
mod query;
mod run;
mod sandbox;
mod schema_edit;
mod schema_view;
mod screens;
mod source;
mod spec;
mod split;
mod sql;
mod studio;
mod syntax;
mod terminal;
mod tests;
mod theme;
mod ui;
mod workspace;

use proton_cli::{db, docker_pg};
use std::path::PathBuf;

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,gpui::text_system=error"),
    )
    .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("mcp") {
        let dir = args
            .get(1)
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        if let Err(e) = proton_cli::mcp::serve(dir) {
            eprintln!("error: {e:#}");
            std::process::exit(2);
        }
        return;
    }
    let dir = match args.first().map(String::as_str) {
        // From the desktop's menu: the project opened last, if any is left.
        Some("--recent") => projects::last().unwrap_or_else(|| PathBuf::from(".")),
        Some(d) => PathBuf::from(d),
        None => PathBuf::from("."),
    };
    // A folder that is not there yet is where a new app goes.
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("error: {}: {e}", dir.display());
        std::process::exit(2);
    }

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            source::init(cx);
            projects::open(dir, cx).expect("failed to open window");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}

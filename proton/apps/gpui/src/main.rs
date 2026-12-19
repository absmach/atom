//! Proton Studio, native (GPUI). `proton-gpui [project]` opens the project
//! (default: the current folder; made when missing); `proton-gpui mcp [project]` is Proton's
//! MCP server, so agents started from the app need nothing else installed.

mod agent;
mod agent_context;
mod answers;
mod condition;
mod database;
mod db_dialog;
mod graph;
mod inspect;
mod layout;
mod matrix;
mod model_edit;
mod new_app;
mod next;
mod proofs;
mod query;
mod run;
mod sandbox;
mod schema_edit;
mod schema_view;
mod source;
mod split;
mod sql;
mod studio;
mod syntax;
mod terminal;
mod tests;
mod theme;
mod ui;
mod workspace;

use gpui_kit::*;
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
    let dir = args
        .first()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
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
            let workspace = cx.new(|cx| workspace::Workspace::new(dir, cx));
            let title = format!("Proton Studio · {}", workspace.read(cx).dir.display());
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::centered(None, size(px(1480.), px(920.)), cx)),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| studio::Studio::new(workspace, window, cx))
            })
            .expect("failed to open window");
            cx.on_window_closed(|cx, _| cx.quit()).detach();
        });
}

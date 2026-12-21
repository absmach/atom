//! The coding agents installed on this machine, with Proton's tools.

pub use proton_harness::launch::{at_work, installed, Begin, Command, AGENTS};

use std::path::Path;

/// The agent's command line, for a terminal.
pub fn command(kind: &str, dir: &Path, begin: Begin) -> Result<Command, String> {
    let tools = proton_cli::agent::tools().map_err(|e| e.to_string())?;
    proton_harness::launch::command(kind, dir, &tools, begin)
}

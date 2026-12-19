//! The app's own UI: its screens, how it should look and what it is built with.

pub mod contract;
pub mod guide;
pub mod plan;
pub mod settings;

/// What the agent that builds the UI works by.
pub const GUIDE: &str = "ui/AGENTS.md";
/// The app's API with its own models, for a typed client.
pub const CONTRACT: &str = "ui/app.openapi.json";

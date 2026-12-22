//! `ui/ui.toml`: how the UI should look and what it is built with, which a
//! person chooses, and the commands that install, run and check it, which
//! whoever builds it fills in.

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE: &str = "ui/ui.toml";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub technology: String,
    /// One of [`STYLES`], or words of the person's own.
    pub style: String,
    /// The main color, `#2563eb`, and those beside it.
    pub color: String,
    pub accent: String,
    pub background: String,
    pub text: String,
    /// The label of one of [`super::looks::FONTS`], or a font by name.
    pub font: String,
    /// The label of one of [`super::looks::LAYOUTS`], or words.
    pub layout: String,
    /// `desktop` or `phone`: what it is designed for first.
    pub device: String,
    pub notes: String,
    /// Run in `ui/`, by a shell.
    pub install: String,
    /// Serves the UI on `$PORT`, following changes.
    pub dev: String,
    /// The project's own checks: types, lint, tests.
    pub check: String,
    pub build: String,
}

/// What to build it with, and when; the first fits most apps.
pub const TECHNOLOGIES: [(&str, &str); 4] = [
    (
        "React, Vite and TypeScript",
        "Most apps: anything behind a sign-in",
    ),
    (
        "Next.js and TypeScript",
        "Public pages that search engines must find, or code on the server",
    ),
    ("SvelteKit and TypeScript", "Smaller, with less code"),
    (
        "Server-rendered HTML with htmx",
        "Simple forms and lists, with little JavaScript",
    ),
];

/// The style for people who work in the app all day.
pub const COMPACT: &str = "Compact";

pub const STYLES: [(&str, &str); 3] = [
    (
        "Calm",
        "Plenty of space, few lines, one accent colour; for people who visit now and then",
    ),
    (
        COMPACT,
        "Dense tables and small controls; for people who work in it all day",
    ),
    (
        "Friendly",
        "Rounded, larger text and clear pictures; for customers and the public",
    ),
];

pub const DEVICES: [&str; 2] = ["desktop", "phone"];

impl Settings {
    /// The project's settings; empty ones when there is no file.
    pub fn load(dir: &Path) -> Result<Self> {
        let file = dir.join(FILE);
        match std::fs::read_to_string(&file) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("in {}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let file = dir.join(FILE);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text = format!(
            "# The app's UI: its look and technology, and the commands that run it in\n\
             # ui/. `dev` serves it on $PORT.\n{}",
            toml::to_string(self)?
        );
        std::fs::write(&file, text).with_context(|| format!("writing {}", file.display()))
    }
}

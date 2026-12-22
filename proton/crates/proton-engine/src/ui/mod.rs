//! The app's own UI: its screens, how it should look and what it is built
//! with, what an agent gets before it writes any of it, and the check of the
//! result in a browser.

pub mod browser;
pub mod canvas;
pub mod contract;
pub mod edit;
pub mod guide;
pub mod ideas;
pub mod looks;
pub mod notes;
pub mod plan;
pub mod settings;
mod tab;
pub mod test;

use anyhow::{bail, Context as _, Result};
use proton_core::schema::Schema;
use proton_core::screens::{self, Finding, Level, Rules, Screens};
use proton_core::verify::Matrix;
use settings::Settings;
use std::fs;
use std::path::{Path, PathBuf};

/// The app's API with its own models, for a typed client.
pub const CONTRACT: &str = "ui/app.openapi.json";
/// What the agent that builds the UI works by.
pub const GUIDE: &str = "ui/AGENTS.md";
/// What the person said the app is for, as Studio kept it.
pub const ASKED: &str = ".proton/new-app.md";

pub fn screens(dir: &Path) -> Result<Screens> {
    let file = dir.join(screens::FILE);
    let text = fs::read_to_string(&file).with_context(|| {
        format!(
            "reading {} (`proton ui plan` writes a first one)",
            file.display()
        )
    })?;
    Screens::parse(&text)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("in {}", file.display()))
}

/// Write what an agent needs before it builds the UI: the app's API and the
/// guide. Refused while the screens break the rules. Returns the files.
pub fn prepare(dir: &Path, schema: &Schema, matrix: &Matrix) -> Result<Vec<PathBuf>> {
    let plan = screens(dir)?;
    let rules = Rules::new(schema, matrix);
    let found = found(dir, &plan, schema, &rules);
    if let Some(f) = found.iter().find(|f| f.level == Level::Problem) {
        bail!(
            "the rules do not allow the screens as planned: {}: {} (`proton ui check` lists all)",
            f.screen.as_deref().unwrap_or(screens::FILE),
            f.message
        );
    }
    let mut settings = Settings::load(dir)?;
    if settings.technology.is_empty() {
        settings.technology = settings::TECHNOLOGIES[0].0.into();
        settings.save(dir)?;
    }
    let contract = dir.join(CONTRACT);
    fs::write(&contract, contract::text(schema, &rules))
        .with_context(|| format!("writing {}", contract.display()))?;
    let guide = dir.join(GUIDE);
    let before = fs::read_to_string(&guide).unwrap_or_default();
    let asked = fs::read_to_string(dir.join(ASKED)).unwrap_or_default();
    let text = guide::text(&plan, &settings, &rules, &asked);
    fs::write(&guide, guide::into_file(&before, &text))
        .with_context(|| format!("writing {}", guide.display()))?;
    // Claude Code reads its own file, which points at the shared one.
    let claude = dir.join("ui/CLAUDE.md");
    if !claude.exists() {
        fs::write(&claude, "@AGENTS.md\n")
            .with_context(|| format!("writing {}", claude.display()))?;
    }
    Ok(vec![contract, guide])
}

/// What is wrong with the screens, for the rules and for a UI to be built.
pub fn found(dir: &Path, plan: &Screens, schema: &Schema, rules: &Rules) -> Vec<Finding> {
    let mut found = screens::check(plan, rules);
    let mut add = |level, message| {
        found.push(Finding {
            level,
            screen: None,
            message,
            fix: None,
        });
    };
    // A UI learns the person's tenants and roles from the tenant itself.
    if let Some(t) = &schema.tenant {
        let mut blind: Vec<&str> = Vec::new();
        for r in plan.screens.iter().flat_map(|s| &s.roles) {
            if !rules.can(t, "read", r) && !blind.contains(&r.as_str()) {
                blind.push(r);
            }
        }
        if !blind.is_empty() {
            add(
                Level::Problem,
                format!(
                    "{} may not read their {t}, so the UI cannot learn where they are nor their \
                     roles. The rule that lets them: permit (principal, action == \
                     Action::\"read\", resource is {t});",
                    blind.join(", ")
                ),
            );
        }
    }
    if behind(dir, schema, rules) {
        add(
            Level::Note,
            format!("the models changed since {CONTRACT} was written: run `proton ui prepare`"),
        );
    }
    found
}

/// Whether the API file says what the models do: they may have changed since.
pub fn behind(dir: &Path, schema: &Schema, rules: &Rules) -> bool {
    fs::read_to_string(dir.join(CONTRACT)).is_ok_and(|t| t != contract::text(schema, rules))
}

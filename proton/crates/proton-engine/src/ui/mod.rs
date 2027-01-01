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
mod pages;
pub mod plan;
pub mod settings;
mod shape;
mod starter;
mod tab;
pub mod test;
pub mod theme;

use crate::clients::{self, Language};
use crate::operations;
use crate::CLI;
use anyhow::{bail, Context as _, Result};
use proton_core::schema::Schema;
use proton_core::screens::{self, Finding, Level, Rules, Screens};
use proton_core::verify::Matrix;
use settings::Settings;
use std::fs;
use std::path::{Path, PathBuf};

/// The planned screens as the UI reads them, and the client it asks Atom with.
const SHAPE: &str = "ui/src/plan.json";
const CLIENT: &str = "ui/src/atom.ts";
/// What the agent that builds the UI works by.
pub const GUIDE: &str = "ui/AGENTS.md";
/// What the person said the app is for, as Studio kept it.
pub const ASKED: &str = ".proton/new-app.md";

/// Whether the UI is styled with Tailwind, by what it is made of: a class
/// written into it then has a style.
pub fn tailwind(dir: &Path) -> bool {
    let text = fs::read(dir.join("ui/package.json")).unwrap_or_default();
    let made: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
    ["dependencies", "devDependencies"]
        .iter()
        .any(|of| made[of].get("tailwindcss").is_some())
}

pub fn screens(dir: &Path) -> Result<Screens> {
    let file = dir.join(screens::FILE);
    let text = fs::read_to_string(&file).with_context(|| {
        format!(
            "reading {} (`{CLI} ui plan` writes a first one)",
            file.display()
        )
    })?;
    Screens::parse(&text)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("in {}", file.display()))
}

/// Give the app a UI that runs, where it has none, and bring what the UI is
/// made from up to date with the models: the plan, the client and the guide.
/// Refused while the screens break the rules. Returns the files.
pub fn prepare(dir: &Path, schema: &Schema, matrix: &Matrix) -> Result<Vec<PathBuf>> {
    let operations = operations::of(dir, schema);
    let rules = Rules::new(schema, matrix);
    if !dir.join(screens::FILE).exists() {
        plan::write(dir, &rules, &operations)?;
    }
    let plan = screens(dir)?;
    let found = found(dir, &plan, schema, &rules);
    if let Some(f) = found.iter().find(|f| f.level == Level::Problem) {
        bail!(
            "the rules do not allow the screens as planned: {}: {} (`{CLI} ui check` lists all)",
            f.screen.as_deref().unwrap_or(screens::FILE),
            f.message
        );
    }
    let mut settings = Settings::load(dir)?;
    if settings.dev.trim().is_empty() {
        starter::write(dir, &mut settings)?;
    }
    let (shape, client) = (dir.join(SHAPE), dir.join(CLIENT));
    let jobs = operations::jobs_of(dir, schema, &operations);
    let api = clients::text(schema, &operations, &jobs, Language::TypeScript, &client);
    fs::create_dir_all(dir.join("ui/src"))?;
    for (file, text) in [
        (&shape, shape::text(&plan, schema, &rules, &operations)),
        (&client, api),
    ] {
        fs::write(file, text).with_context(|| format!("writing {}", file.display()))?;
    }
    let guide = dir.join(GUIDE);
    let before = fs::read_to_string(&guide).unwrap_or_default();
    let asked = fs::read_to_string(dir.join(ASKED)).unwrap_or_default();
    let asked = asked + &ideas::Ideas::load(dir).answers();
    let text = guide::text(&plan, &settings, &rules, &asked);
    fs::write(&guide, guide::into_file(&before, &text))
        .with_context(|| format!("writing {}", guide.display()))?;
    // Claude Code reads its own file, which points at the shared one.
    let claude = dir.join("ui/CLAUDE.md");
    if !claude.exists() {
        fs::write(&claude, "@AGENTS.md\n")
            .with_context(|| format!("writing {}", claude.display()))?;
    }
    Ok(vec![shape, client, guide])
}

/// The roles with screens that may not read their own tenant.
pub fn blind(plan: &Screens, schema: &Schema, rules: &Rules) -> Vec<String> {
    let mut blind: Vec<String> = Vec::new();
    let Some(t) = &schema.tenant else {
        return blind;
    };
    for r in plan.screens.iter().flat_map(|s| &s.roles) {
        if !rules.can(t, "read", r) && !blind.contains(r) {
            blind.push(r.clone());
        }
    }
    blind
}

/// The rule that lets everyone in a tenant see it: a tenant's record is only
/// ever open to its own members.
fn see_tenant(tenant: &str) -> String {
    format!("permit (principal, action == Action::\"read\", resource is {tenant});")
}

/// Add that rule to the project's own rules. Returns the file.
pub fn add_see_tenant(dir: &Path, schema: &Schema) -> Result<String> {
    let tenant = schema.tenant.as_ref().context("the app has no tenant")?;
    let file = "schema/app.cedar";
    let path = dir.join(file);
    let was = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {file}")),
    };
    let rule = see_tenant(tenant);
    let gap = if was.is_empty() { "" } else { "\n" };
    let text = format!(
        "{}{gap}// Whoever is in a {tenant} sees it: the UI shows where they are.\n{rule}\n",
        was
    );
    fs::write(&path, text).with_context(|| format!("writing {file}"))?;
    Ok(file.into())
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
    if let (Some(t), blind @ [_, ..]) = (&schema.tenant, &blind(plan, schema, rules)[..]) {
        add(
            Level::Problem,
            format!(
                "{} may not read their {t}, so the UI cannot learn where they are nor their \
                 roles. The rule that lets them: {}",
                blind.join(", "),
                see_tenant(t)
            ),
        );
    }
    if behind(dir, plan, schema, rules) {
        add(
            Level::Note,
            format!(
                "the models or screens changed since {SHAPE} was written: run `{CLI} ui prepare`"
            ),
        );
    }
    found
}

/// Whether the models or the screens changed since the UI was given them.
pub fn behind(dir: &Path, plan: &Screens, schema: &Schema, rules: &Rules) -> bool {
    fs::read_to_string(dir.join(SHAPE))
        .is_ok_and(|t| t != shape::text(plan, schema, rules, &operations::of(dir, schema)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_that_shows_a_tenant_is_added_where_it_is_missing() {
        let dir = std::env::temp_dir().join(format!("proton-see-tenant-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\n");
        write(
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\n\
             entity Note in [Shop] { shop: Shop, owner: Human, title: String };",
        );
        write(
            "schema/app.cedar",
            "permit (principal, action == Action::\"read\", resource is Note) \
             when { resource.owner == principal };\n",
        );
        let blind = || {
            let p = proton_core::project::load(&dir).unwrap();
            assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
            let schema = p.schema.unwrap();
            let matrix = crate::studio::checks::matrix(&schema);
            let rules = Rules::new(&schema, &matrix);
            let who = blind(&screens::suggest(&rules, &[]), &schema, &rules);
            (who, schema)
        };
        let (who, schema) = blind();
        assert!(!who.is_empty());
        assert_eq!(add_see_tenant(&dir, &schema).unwrap(), "schema/app.cedar");
        assert!(blind().0.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}

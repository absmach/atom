//! The app's screens on the command line: suggested from its models and rules
//! and checked against them.

use crate::operations;
use crate::CLI;
use anyhow::{bail, Context, Result};
use proton_core::operations::Operation;
use proton_core::schema::Schema;
use proton_core::screens::{self, Access, Finding, Level, Rules, Screens};
use proton_core::verify::{Matrix, Verifier};
use proton_z3::Z3;
use std::fs;
use std::path::Path;

pub fn matrix(schema: &Schema) -> Matrix {
    Verifier::new(schema, &Z3::default()).matrix()
}

/// Write the suggested screens. A file already there is someone's work: it
/// stays unless `force`.
pub fn plan(dir: &Path, schema: &Schema, force: bool, json: bool) -> Result<bool> {
    let file = dir.join(screens::FILE);
    if file.exists() && !force {
        bail!(
            "{} is there already; `{CLI} ui check` checks it, --force replaces it",
            file.display()
        );
    }
    let matrix = matrix(schema);
    let rules = Rules::new(schema, &matrix);
    let plan = write(dir, &rules, &operations::of(dir, schema))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else {
        print_plan(&plan, &rules);
        println!("\nwrote {}", file.display());
    }
    Ok(true)
}

/// Suggest the screens and keep them in their file.
pub fn write(dir: &Path, rules: &Rules, operations: &[Operation]) -> Result<Screens> {
    let plan = screens::suggest(rules, operations);
    if plan.screens.is_empty() {
        bail!("no screens to suggest: the rules let no person read a model of the app");
    }
    let file = dir.join(screens::FILE);
    let folder = file.parent().context("the screens file has a folder")?;
    fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    fs::write(&file, plan.to_toml()).with_context(|| format!("writing {}", file.display()))?;
    Ok(plan)
}

/// Check the project's screens. Notes do not fail it.
pub fn check(dir: &Path, schema: &Schema, json: bool) -> Result<bool> {
    let plan = super::screens(dir)?;
    let matrix = matrix(schema);
    let rules = Rules::new(schema, &matrix);
    let found = super::found(dir, &plan, schema, &rules);
    let ok = found.iter().all(|f| f.level != Level::Problem);
    if json {
        println!("{}", serde_json::to_string_pretty(&found)?);
    } else {
        print_findings(&plan, &found);
    }
    Ok(ok)
}

fn print_plan(plan: &Screens, rules: &Rules) {
    for s in &plan.screens {
        println!("{}  ({}, {})", s.title, s.kind.as_str(), s.roles.join(", "));
        if !s.fields.is_empty() {
            println!("  {:<8} {}", "fields", s.fields.join(", "));
        }
        for (action, roles) in &s.actions {
            println!("  {action:<8} {}", roles.join(", "));
        }
        if !s.parts.is_empty() {
            println!("  {:<8} {}", "lists", s.parts.join(", "));
        }
        let action = screens::needs(s.kind);
        for r in &s.roles {
            if let Access::When(ways) = rules.access(&s.model, action, r) {
                let ways: Vec<String> = ways.iter().map(|w| w.join(" and ")).collect();
                println!("  {r}: where {}", ways.join(", or "));
            }
        }
    }
}

fn print_findings(plan: &Screens, found: &[Finding]) {
    for f in found {
        let mark = match f.level {
            Level::Problem => "\x1b[31m✗\x1b[0m",
            Level::Note => "\x1b[33m!\x1b[0m",
        };
        match &f.screen {
            Some(s) => println!("{mark} {s}: {}", f.message),
            None => println!("{mark} {}", f.message),
        }
    }
    let problems = found.iter().filter(|f| f.level == Level::Problem).count();
    println!(
        "{} screens, {problems} problems, {} notes",
        plan.screens.len(),
        found.len() - problems
    );
}

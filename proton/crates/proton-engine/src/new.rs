//! `studio new`: a project to start from. Without a tenant it is the example
//! `first-app` with a UI, which runs as it is; with one, only what every app
//! needs.

use crate::ui;
use anyhow::{ensure, Context as _, Result};
use proton_core::project;
use regex::Regex;
use std::fs;
use std::path::Path;

macro_rules! example {
    ($($file:literal),* $(,)?) => {
        [$(($file, include_str!(concat!("../../../../examples/first-app/", $file)))),*]
    };
}

const EXAMPLE: [(&str, &str); 10] = example!(
    "proton.toml",
    "schema/core.cedarschema",
    "schema/core.cedar",
    "schema/app.cedarschema",
    "schema/access.cedar",
    "access.tests.toml",
    "access.props.cedar",
    "seeds/0001_team.toml",
    "migrations/sqlite/0001_init.sql",
    "migrations/sqlite/schema.json",
);
/// How many of them every app needs.
const CORE: usize = 3;
/// The tenant of the example.
const TENANT: &str = "Team";

/// For any coding agent, whether it has Proton's plugin or not.
const AGENTS: &str = include_str!("new.md");

/// Write a project into `dir`. A file that is there already stays as it is.
/// Returns what was written.
pub fn new(dir: &Path, tenant: Option<&str>) -> Result<Vec<&'static str>> {
    ensure!(
        !dir.join("proton.toml").exists() && !dir.join("schema").exists(),
        "{} holds a project already",
        dir.display()
    );
    let name = Regex::new("^[A-Z][A-Za-z0-9]*$")?;
    if let Some(t) = tenant {
        ensure!(name.is_match(t), "`{t}` is no name for a model: `Library`");
    }
    let word = Regex::new(&format!(r"\b{TENANT}\b"))?;
    let files = match tenant {
        Some(_) => &EXAMPLE[..CORE],
        None => &EXAMPLE[..],
    };
    let agents = [
        ("AGENTS.md", AGENTS),
        ("CLAUDE.md", "@AGENTS.md\n"),
        (".gitignore", ".proton/\nnode_modules/\ndist/\n"),
    ];
    let mut wrote = Vec::new();
    for (file, text) in files.iter().chain(&agents) {
        let path = dir.join(file);
        if path.exists() {
            continue;
        }
        let text = word.replace_all(text, tenant.unwrap_or(TENANT));
        fs::create_dir_all(path.parent().context("a file is in a folder")?)?;
        fs::write(&path, text.as_bytes()).with_context(|| format!("writing {file}"))?;
        wrote.push(*file);
    }
    if tenant.is_none() {
        let p = project::load(dir)?;
        let schema = p.schema.context("the example does not compile")?;
        ui::prepare(dir, &schema, &ui::plan::matrix(&schema))?;
    }
    Ok(wrote)
}

/// The guides for whoever writes a project, by name.
pub const GUIDES: [(&str, &str); 4] = [
    (
        "new-app",
        include_str!("../../../plugin/skills/proton-new-app/SKILL.md"),
    ),
    (
        "cedar",
        include_str!("../../../plugin/skills/proton-cedar/SKILL.md"),
    ),
    (
        "operations",
        include_str!("../../../plugin/skills/proton-operations/SKILL.md"),
    ),
    (
        "backend",
        include_str!("../../../plugin/skills/proton-backend/SKILL.md"),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CLI;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn folder(tag: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("proton-new-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Folder(dir)
    }

    #[test]
    fn the_example_is_whole() {
        let at = folder("example");
        assert_eq!(new(&at.0, None).unwrap().len(), EXAMPLE.len() + 3);
        let p = crate::operations::load(&at.0).unwrap();
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        let schema = p.schema.unwrap();
        let m = crate::migrations::load(&at.0, &schema, p.database).unwrap();
        assert!(m.up_to_date() && m.draft.is_none());
        let again = new(&at.0, None).unwrap_err().to_string();
        assert!(again.contains("holds a project already"), "{again}");
    }

    #[test]
    fn a_tenant_of_its_own_is_named_in_what_every_app_needs() {
        let at = folder("tenant");
        fs::create_dir_all(&at.0).unwrap();
        fs::write(at.0.join("AGENTS.md"), "Mine.\n").unwrap();
        assert!(new(&at.0, Some("my library")).is_err());
        new(&at.0, Some("Library")).unwrap();
        assert_eq!(
            fs::read_to_string(at.0.join("AGENTS.md")).unwrap(),
            "Mine.\n"
        );
        fs::write(
            at.0.join("schema/app.cedarschema"),
            "@tenant entity Library { admin: Role };\n",
        )
        .unwrap();
        let p = crate::operations::load(&at.0).unwrap();
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        assert_eq!(p.schema.unwrap().tenant.as_deref(), Some("Library"));
    }

    #[test]
    fn agents_are_told_of_guides_that_are_there() {
        for (name, _) in GUIDES {
            assert!(AGENTS.contains(&format!("`{CLI} guide {name}`")), "{name}");
        }
    }
}

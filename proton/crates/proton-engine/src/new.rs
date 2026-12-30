//! `atom new`: a project to start from. Without a tenant it is the example
//! `first-app` with a UI, which runs as it is; with one, only what every app
//! needs.

use crate::ui;
use anyhow::{ensure, Context as _, Result};
use proton_core::{project, screens};
use regex::Regex;
use std::fs;
use std::path::Path;

macro_rules! example {
    ($($file:literal),* $(,)?) => {
        [$(($file, include_str!(concat!("../../../../examples/first-app/", $file)))),*]
    };
}

const EXAMPLE: [(&str, &str); 11] = example!(
    "proton.toml",
    "schema/core.cedarschema",
    "schema/core.cedar",
    "schema/app.cedarschema",
    "schema/access.cedar",
    "access.tests.toml",
    "access.props.cedar",
    "seeds/0001_team.toml",
    "migrations/sqlite/0001_init.sql",
    "migrations/sqlite/0002_one_index_a_tenant.sql",
    "migrations/sqlite/schema.json",
);
/// How many of them every app needs.
const CORE: usize = 3;
/// The tenant of the example.
const TENANT: &str = "Team";

/// For any coding agent, whether it has Proton's plugin or not.
const AGENTS: &str = include_str!("new.md");

/// Whether `dir` holds the example as it was written, and no other model.
fn is_example(dir: &Path) -> bool {
    let same = |(file, text): &(&str, &str)| {
        fs::read_to_string(dir.join(file)).is_ok_and(|there| there == *text)
    };
    let models = EXAMPLE.iter().filter(|(f, _)| f.starts_with("schema/"));
    EXAMPLE.iter().all(same)
        && fs::read_dir(dir.join("schema")).is_ok_and(|all| all.count() == models.count())
}

/// Write a project into `dir`. A file that is there already stays as it is,
/// but an app with a tenant of its own takes the place of an example that
/// nobody changed: that is how most begin. Returns what was written.
pub fn new(dir: &Path, tenant: Option<&str>) -> Result<Vec<&'static str>> {
    let name = Regex::new("^[A-Z][A-Za-z0-9]*$")?;
    if let Some(t) = tenant {
        ensure!(name.is_match(t), "`{t}` is no name for a model: `Library`");
    }
    if tenant.is_some() && is_example(dir) {
        for (file, _) in &EXAMPLE {
            fs::remove_file(dir.join(file))?;
        }
        // It plans screens of models that are gone. The UI's code stays: it
        // shows whatever is planned.
        fs::remove_file(dir.join(screens::FILE)).ok();
    } else {
        ensure!(
            !dir.join("proton.toml").exists() && !dir.join("schema").exists(),
            "{} holds a project already",
            dir.display()
        );
    }
    let word = Regex::new(&format!(r"\b{TENANT}\b"))?;
    let files = match tenant {
        Some(_) => &EXAMPLE[..CORE],
        None => &EXAMPLE[..],
    };
    let agents = [
        ("AGENTS.md", AGENTS),
        ("CLAUDE.md", "@AGENTS.md\n"),
        (".gitignore", ".proton/\nnode_modules/\ndist/\n.env\n"),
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

/// The guides for whoever writes a project, by name: `guide` prints them, and
/// the plugin's skills say to read them there, so that they are always those of
/// the program that does the work.
pub const GUIDES: [(&str, &str); 5] = [
    ("new-app", include_str!("guides/new-app.md")),
    ("cedar", include_str!("guides/cedar.md")),
    ("operations", include_str!("guides/operations.md")),
    ("backend", include_str!("guides/backend.md")),
    ("cloud", include_str!("guides/cloud.md")),
];

pub fn guide(name: &str) -> Result<&'static str> {
    let found = GUIDES.iter().find(|g| g.0 == name);
    let names = GUIDES.map(|g| g.0).join(", ");
    Ok(found
        .with_context(|| format!("no guide `{name}`: there is {names}"))?
        .1)
}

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
    fn a_tenant_of_its_own_takes_the_place_of_an_example_nobody_changed() {
        let at = folder("instead");
        let there = |file: &str| at.0.join(file).exists();
        new(&at.0, None).unwrap();
        new(&at.0, Some("Library")).unwrap();
        assert!(!there("schema/access.cedar") && !there("seeds/0001_team.toml"));
        assert!(!there("ui/screens.toml") && there("ui/src/main.tsx"));
        let schema = fs::read_to_string(at.0.join("schema/core.cedarschema")).unwrap();
        assert!(schema.contains("Library") && !schema.contains("Team"));

        // Whatever a person did to it is theirs.
        for (file, text) in [
            ("schema/access.cedar", "// mine\n"),
            ("schema/more.cedar", ""),
        ] {
            let at = folder("changed");
            new(&at.0, None).unwrap();
            fs::write(at.0.join(file), text).unwrap();
            let no = new(&at.0, Some("Library")).unwrap_err().to_string();
            assert!(no.contains("holds a project already"), "{no}");
            assert!(at.0.join("access.tests.toml").exists());
        }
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

    #[test]
    fn each_skill_says_to_read_its_guide() {
        let skills = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/skills");
        assert_eq!(fs::read_dir(&skills).unwrap().count(), GUIDES.len());
        for (name, _) in GUIDES {
            let skill = skills.join(format!("proton-{name}/SKILL.md"));
            let text = fs::read_to_string(skill).unwrap();
            assert!(text.contains(&format!("\nname: proton-{name}\n")), "{name}");
            assert!(text.contains(&format!("`{CLI} guide {name}`")), "{name}");
            assert!(text.contains(&format!(r#"{{"name": "{name}"}}"#)), "{name}");
        }
    }
}

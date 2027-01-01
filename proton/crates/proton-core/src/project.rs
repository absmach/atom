//! A Proton project on disk:
//!
//! ```text
//! schema/*.cedarschema  models, tenant and roles (Cedar schema)
//! schema/*.cedar        access policies (Cedar)
//! access.props.cedar    properties to prove, as tagged Cedar policies (optional)
//! access.tests.toml     fixtures and expected decisions (optional)
//! proton.toml          settings: `runtime = "atom"` compiles for Atom, `database`
//!                      is what it runs on, "postgres" (as without it) or "sqlite",
//!                      `[operations."Item.reserve"]` declares an operation,
//!                      `[jobs.release_hold]` one that Atom runs later, and
//!                      `[clients]` the files of the app's typed clients
//! operations/*.ts      the code of operations, functions and hooks (optional)
//! ```

use crate::calls;
use crate::cases::{self, Suite};
use crate::diag::Diagnostic;
use crate::functions::{self, Hook, Outside};
use crate::jobs::{self, Job};
use crate::operations::{self, Operation};
use crate::schema::{compile_for, Runtime, Schema, Source};
use crate::settings::{self, Setting};
use crate::sql::Dialect;
use crate::verify::{parse_props, Props};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Project {
    pub root: PathBuf,
    /// What the project is compiled for (`proton.toml`).
    pub runtime: Runtime,
    /// What it runs on, while it is made too (`proton.toml`).
    pub database: Dialect,
    pub sources: Vec<Source>,
    pub schema: Option<Schema>,
    pub props: Props,
    pub suite: Option<Suite>,
    /// The operations and functions it declares (`proton.toml`).
    pub operations: Vec<Operation>,
    /// What other services call (`proton.toml`).
    pub hooks: Vec<Hook>,
    /// The jobs that run them (`proton.toml`).
    pub jobs: Vec<Job>,
    /// The settings of their code (`proton.toml`).
    pub settings: Vec<Setting>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Project {
    /// What the functions and hooks may use outside of Atom, by their names.
    pub fn outside(&self) -> impl Iterator<Item = (&str, &Outside)> {
        let functions = (self.operations.iter())
            .filter_map(|of| Some((of.name.as_str(), of.outside.as_ref()?)));
        functions.chain((self.hooks.iter()).map(|of| (of.name.as_str(), &of.outside)))
    }

    /// What the app's code reads of the environment, its settings and its
    /// secrets, by name: whether Atom does not start without it.
    pub fn environment(&self) -> BTreeMap<&str, bool> {
        let settings = (self.settings.iter()).map(|of| (of.name.as_str(), of.default.is_none()));
        let secrets = self.outside().flat_map(|(_, of)| &of.secrets);
        settings
            .chain(secrets.map(|name| (name.as_str(), true)))
            .collect()
    }
}

/// Read every `.cedarschema` and `.cedar` file under `dir/schema` (or `dir` itself when it has
/// no `schema` folder), sorted by name.
pub fn read_sources(dir: &Path) -> std::io::Result<Vec<Source>> {
    let schema_dir = if dir.join("schema").is_dir() {
        dir.join("schema")
    } else {
        dir.to_path_buf()
    };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&schema_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "cedarschema" || e == "cedar")
        })
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            !n.starts_with("access.props.") && !n.starts_with("access.tests.")
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            Ok(Source {
                name: p
                    .strip_prefix(dir)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned(),
                text: std::fs::read_to_string(&p)?,
            })
        })
        .collect()
}

/// The runtime and the database `proton.toml` names (`runtime = "atom"`,
/// `database = "sqlite"`); Proton's own runtime and PostgreSQL when there is
/// no such file or it names none.
pub fn settings(dir: &Path) -> Result<(Runtime, Dialect), Diagnostic> {
    let Ok(text) = std::fs::read_to_string(dir.join("proton.toml")) else {
        return Ok((Runtime::Proton, Dialect::Postgres));
    };
    let bad = |msg: String| Diagnostic::new("P0004", msg).in_file("proton.toml");
    let settings: toml::Table = text.parse().map_err(|e| bad(format!("proton.toml: {e}")))?;
    let runtime = match settings.get("runtime").map(|v| v.as_str()) {
        None | Some(Some("proton")) => Runtime::Proton,
        Some(Some("atom")) => Runtime::Atom,
        _ => return Err(bad("runtime is \"proton\" or \"atom\"".into()).at("runtime")),
    };
    let database = match settings.get("database").map(|v| v.as_str()) {
        None | Some(Some("postgres")) => Dialect::Postgres,
        Some(Some("sqlite")) => Dialect::Sqlite,
        _ => return Err(bad("database is \"postgres\" or \"sqlite\"".into()).at("database")),
    };
    Ok((runtime, database))
}

pub fn load(dir: &Path) -> std::io::Result<Project> {
    let sources = read_sources(dir)?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let (runtime, database) = match settings(dir) {
        Ok(r) => r,
        Err(d) => {
            return Ok(Project {
                root: dir.to_path_buf(),
                runtime: Runtime::Proton,
                database: Dialect::Postgres,
                sources,
                schema: None,
                props: Props::default(),
                suite: None,
                operations: Vec::new(),
                hooks: Vec::new(),
                jobs: Vec::new(),
                settings: Vec::new(),
                diagnostics: vec![d],
            })
        }
    };
    let mut p = load_for(
        dir.to_path_buf(),
        sources,
        read("access.props.cedar"),
        read("access.tests.toml"),
        runtime,
    );
    p.database = database;
    let text = read("proton.toml").unwrap_or_default();
    if let Some(schema) = &p.schema {
        match operations::parse(schema, &text) {
            Ok(all) => p.operations = all,
            Err(d) => p.diagnostics.extend(d),
        }
        match functions::parse(schema, &text) {
            Ok(all) => p.hooks = all,
            Err(d) => p.diagnostics.extend(d),
        }
        match jobs::parse(schema, &p.operations, &text) {
            Ok(all) => p.jobs = all,
            Err(d) => p.diagnostics.extend(d),
        }
        let tests = read("access.tests.toml").unwrap_or_default();
        let world = p.suite.as_ref().map(|suite| &suite.world);
        match calls::parse(schema, world, &p.operations, &tests) {
            Ok(all) => {
                if let Some(suite) = &mut p.suite {
                    suite.calls = all;
                }
            }
            Err(d) => p.diagnostics.extend(d),
        }
    }
    match settings::parse(runtime, &text) {
        Ok(all) => p.settings = all,
        Err(d) => p.diagnostics.extend(d),
    }
    (p.diagnostics).extend(functions::told(&p.settings, p.outside().map(|(_, of)| of)));
    Ok(p)
}

/// Which app the project in `dir` is: a digest of what Atom reads as it
/// starts, which is its models, rules, settings, code and migrations. The same
/// for a deployment and for the Atom that runs it.
pub fn digest(dir: &Path) -> std::io::Result<String> {
    fn add(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
        let entries = match std::fs::read_dir(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        for entry in entries {
            let path = entry?.path();
            let kind = path.extension().and_then(|x| x.to_str());
            if path.is_dir() {
                add(root, &path, out)?;
            } else if matches!(kind, Some("ts" | "js" | "sql" | "json")) {
                let name = path.strip_prefix(root).unwrap_or(&path);
                out.insert(name.display().to_string(), std::fs::read(&path)?);
            }
        }
        Ok(())
    }
    let mut files: BTreeMap<String, Vec<u8>> = (read_sources(dir)?.into_iter())
        .map(|s| (s.name, s.text.into_bytes()))
        .collect();
    files.extend(
        std::fs::read(dir.join("proton.toml"))
            .ok()
            .map(|text| ("proton.toml".into(), text)),
    );
    for folder in ["operations", "migrations"] {
        add(dir, &dir.join(folder), &mut files)?;
    }
    let mut all = Sha256::new();
    for part in files
        .iter()
        .flat_map(|(name, text)| [name.as_bytes(), text])
    {
        all.update((part.len() as u64).to_le_bytes());
        all.update(part);
    }
    Ok(format!("{:x}", all.finalize())[..12].into())
}

/// The project's seeds written as fixtures, by name, in the order they load.
fn seed_files(root: &Path) -> Vec<(String, String)> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join("seeds"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let name = format!("seeds/{}", p.file_name()?.to_string_lossy());
            Some((name, std::fs::read_to_string(&p).ok()?))
        })
        .collect()
}

/// The tests that `text` says, for the project in `root`: with `seeds = true`
/// the records of its seed files are fixtures too.
pub fn suite(root: &Path, schema: &Schema, text: &str) -> Result<Suite, Vec<Diagnostic>> {
    let (text, clash) = cases::with_seeds(text, &seed_files(root));
    let suite = cases::parse(schema, "access.tests.toml", &text);
    match suite {
        Ok(s) if clash.is_empty() => Ok(s),
        Ok(_) => Err(clash),
        Err(d) => Err(clash.into_iter().chain(d).collect()),
    }
}

/// The project of these files, for a given runtime.
pub fn load_for(
    root: PathBuf,
    sources: Vec<Source>,
    props: Option<String>,
    tests: Option<String>,
    runtime: Runtime,
) -> Project {
    if !sources.iter().any(|s| s.name.ends_with(".cedarschema")) {
        let d = Diagnostic::new("P0003", "no Cedar schema in this folder")
            .in_file(root.join("schema").display().to_string())
            .help("models go in schema/*.cedarschema and policies in schema/*.cedar");
        return Project {
            root,
            runtime,
            database: Dialect::Postgres,
            sources,
            schema: None,
            props: Props::default(),
            suite: None,
            operations: Vec::new(),
            hooks: Vec::new(),
            jobs: Vec::new(),
            settings: Vec::new(),
            diagnostics: vec![d],
        };
    }
    let compiled = compile_for(&sources, runtime);
    let mut diagnostics = compiled.diagnostics;
    let mut p = Project {
        root,
        runtime,
        database: Dialect::Postgres,
        sources,
        schema: None,
        props: Props::default(),
        suite: None,
        operations: Vec::new(),
        hooks: Vec::new(),
        jobs: Vec::new(),
        settings: Vec::new(),
        diagnostics: Vec::new(),
    };
    if let Some(schema) = compiled.schema {
        if let Some(text) = props {
            match parse_props(&schema, "access.props.cedar", &text) {
                Ok(pr) => p.props = pr,
                Err(d) => diagnostics.extend(d),
            }
        }
        if let Some(text) = tests {
            match suite(&p.root, &schema, &text) {
                Ok(s) => p.suite = Some(s),
                Err(d) => diagnostics.extend(d),
            }
        }
        p.schema = Some(schema);
    }
    p.diagnostics = diagnostics;
    p
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    /// Loads a throwaway project made of the given files.
    fn project(files: &[(&str, &str)]) -> Project {
        let dir = std::env::temp_dir().join(format!(
            "proton-runtime-{}-{}",
            std::process::id(),
            files.len()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let p = load(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        p
    }

    #[test]
    fn the_digest_is_of_what_atom_reads() {
        let dir = std::env::temp_dir().join(format!("proton-digest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            digest(&dir).unwrap()
        };
        let mut last = write("schema/app.cedarschema", "entity Shop;");
        for name in [
            "schema/access.cedar",
            "proton.toml",
            "operations/shared/price.ts",
            "migrations/postgres/0001_init.sql",
        ] {
            let now = write(name, "one");
            assert_ne!(now, last, "{name} is new");
            last = write(name, "two");
            assert_ne!(now, last, "{name} changed");
        }
        for name in [
            "access.tests.toml",
            "seeds/0001.toml",
            "deploy/.env",
            "ui/a.ts",
        ] {
            assert_eq!(write(name, "one"), last, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn proton_toml_picks_the_runtime() {
        let schema = (
            "schema/app.cedarschema",
            "@tenant entity Shop { name: String, @creator admin: Role, member: Role };",
        );
        let atom = project(&[schema, ("proton.toml", "runtime = \"atom\"\n")]);
        assert_eq!(atom.runtime, Runtime::Atom);
        let kinds: Vec<String> = atom
            .schema
            .unwrap()
            .principal_kinds()
            .iter()
            .map(|k| k.as_str().to_string())
            .collect();
        assert_eq!(
            kinds,
            [
                "agent",
                "application",
                "device",
                "human",
                "service",
                "workload"
            ],
            "Atom's callers"
        );

        let plain = project(&[schema]);
        assert_eq!(plain.runtime, Runtime::Proton);

        let bad = project(&[schema, ("proton.toml", "runtime = \"mars\"\n"), ("x", "")]);
        assert_eq!(
            bad.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["P0004"]
        );
    }
}

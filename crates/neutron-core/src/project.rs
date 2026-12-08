//! A Neutron project on disk:
//!
//! ```text
//! schema/*.cedarschema  models, tenant and roles (Cedar schema)
//! schema/*.cedar        access policies (Cedar)
//! access.props.cedar    properties to prove, as tagged Cedar policies (optional)
//! access.tests.toml     fixtures and expected decisions (optional)
//! ```

use crate::cases::{self, Suite};
use crate::diag::Diagnostic;
use crate::schema::{compile, Schema, Source};
use crate::verify::{parse_props, Props};
use std::path::{Path, PathBuf};

pub struct Project {
    pub root: PathBuf,
    pub sources: Vec<Source>,
    pub schema: Option<Schema>,
    pub props: Props,
    pub suite: Option<Suite>,
    pub diagnostics: Vec<Diagnostic>,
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

pub fn load(dir: &Path) -> std::io::Result<Project> {
    let sources = read_sources(dir)?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    Ok(load_from(
        dir.to_path_buf(),
        sources,
        read("access.props.cedar"),
        read("access.tests.toml"),
    ))
}

pub fn load_from(
    root: PathBuf,
    sources: Vec<Source>,
    props: Option<String>,
    tests: Option<String>,
) -> Project {
    if !sources.iter().any(|s| s.name.ends_with(".cedarschema")) {
        let d = Diagnostic::new("N0003", "no Cedar schema in this folder")
            .in_file(root.join("schema").display().to_string())
            .help("models go in schema/*.cedarschema and policies in schema/*.cedar");
        return Project {
            root,
            sources,
            schema: None,
            props: Props::default(),
            suite: None,
            diagnostics: vec![d],
        };
    }
    let compiled = compile(&sources);
    let mut diagnostics = compiled.diagnostics;
    let mut p = Project {
        root,
        sources,
        schema: None,
        props: Props::default(),
        suite: None,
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
            match cases::parse(&schema, "access.tests.toml", &text) {
                Ok(s) => p.suite = Some(s),
                Err(d) => diagnostics.extend(d),
            }
        }
        p.schema = Some(schema);
    }
    p.diagnostics = diagnostics;
    p
}

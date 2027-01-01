//! Clients of the app's API with its own models, one file for each language
//! that `proton.toml` names:
//!
//! ```toml
//! [clients]
//! typescript = "ui/src/atom.ts"
//! go = "server/atom/atom.go"
//! ```
//!
//! A file needs nothing else. Its first part is written from the models, the
//! rest is the same for every app.

mod go;
mod ts;

use anyhow::{bail, Context as _, Result};
use proton_core::api::{shapes, Shape};
use proton_core::diag::Diagnostic;
use proton_core::jobs::Job;
use proton_core::operations::Operation;
use proton_core::project::Project;
use proton_core::schema::Schema;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    Go,
}

impl Language {
    const ALL: [Self; 2] = [Self::TypeScript, Self::Go];

    /// As `proton.toml` names it, and the end of its files' names.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::TypeScript => ("typescript", "ts"),
            Self::Go => ("go", "go"),
        }
    }

    /// How a file that Proton wrote begins.
    fn mark(self) -> &'static str {
        match self {
            Self::TypeScript => "// Written from the app's models: do not edit it.",
            // As Go's tools know it.
            Self::Go => "// Code generated from the app's models; DO NOT EDIT.",
        }
    }
}

/// The clients `proton.toml` names, each with its place in the project.
pub fn declared(dir: &Path) -> Result<Vec<(Language, PathBuf)>, Diagnostic> {
    const FILE: &str = "proton.toml";
    let text = fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    // What is wrong with the file as a whole is said where it is read first.
    let settings: toml::Table = text.parse().unwrap_or_default();
    let bad = |message: String, at: &str| {
        let help = "[clients] has a file for each language: typescript = \"ui/src/atom.ts\", go = \"server/atom/atom.go\"";
        Err(Diagnostic::new("P0197", message)
            .in_file(FILE)
            .at(at)
            .help(help))
    };
    let all = match settings.get("clients") {
        None => return Ok(Vec::new()),
        Some(toml::Value::Table(all)) => all,
        Some(_) => return bad("clients is a table".into(), "clients"),
    };
    let mut out = Vec::new();
    for (name, file) in all {
        let at = format!("clients.{name}");
        let Some(of) = Language::ALL.into_iter().find(|l| l.names().0 == name) else {
            return bad(format!("there is no client in `{name}`"), &at);
        };
        // Not out of the folder: whoever may change the project, such as an
        // agent, may not write beside it.
        let inside = |p: &&Path| p.components().all(|c| matches!(c, Component::Normal(_)));
        let path = file.as_str().map(Path::new).filter(inside);
        match path.filter(|p| p.extension().is_some_and(|e| e == of.names().1)) {
            Some(path) => out.push((of, path.to_path_buf())),
            None => {
                let ends = of.names().1;
                return bad(
                    format!("a client in {name} is a .{ends} file in the project's folder"),
                    &at,
                );
            }
        }
    }
    Ok(out)
}

/// The client in `language`, for the package that its file `at` is in.
pub fn text(
    schema: &Schema,
    operations: &[Operation],
    jobs: &[Job],
    language: Language,
    at: &Path,
) -> String {
    // Models that no rule is about answer nobody.
    let shapes: Vec<Shape> = (shapes(schema).into_iter())
        .filter(|s| !s.model.access.is_empty())
        .collect();
    // Atom runs the others itself.
    let jobs: Vec<&Job> = jobs.iter().filter(|job| job.run.is_none()).collect();
    let body = match language {
        Language::TypeScript => ts::text(&shapes, operations, &jobs),
        Language::Go => go::text(&shapes, operations, &jobs, &go::package(at)),
    };
    format!("{}\n{body}", language.mark())
}

/// The files of `p`'s clients that say something else than its models do, and
/// what they would say.
pub fn stale(p: &Project) -> Vec<(Language, PathBuf, String)> {
    // The clients of a project that Atom would not run stay as they were.
    let holds = crate::operations::stops(p).is_none();
    let Some(schema) = p.schema.as_ref().filter(|_| holds) else {
        return Vec::new();
    };
    let all = declared(&p.root).unwrap_or_default().into_iter();
    all.map(|(of, path)| {
        let text = text(schema, &p.operations, &p.jobs, of, &p.root.join(&path));
        (of, path, text)
    })
    .filter(|(_, path, text)| !fs::read_to_string(p.root.join(path)).is_ok_and(|t| t == *text))
    .collect()
}

/// Write the clients of `p` that are not as its models are. Answers with their
/// places.
pub fn keep(p: &Project) -> Result<Vec<PathBuf>> {
    let mut wrote = Vec::new();
    for (of, path, text) in stale(p) {
        let at = p.root.join(&path);
        match fs::read_to_string(&at) {
            Ok(was) if !was.starts_with(of.mark()) => bail!(
                "proton.toml has the {} client in {}, and that file is not one: name another, or remove it",
                of.names().0,
                path.display()
            ),
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("reading {}", path.display()))
            }
            _ => {}
        }
        crate::kept::replace(&at, text.as_bytes())?;
        wrote.push(path);
    }
    Ok(wrote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations;

    const MODELS: &str = "@tenant entity Shop { admin: Role };\n\
        entity Size enum [\"s\", \"+1\", \"-1\"];\n\
        entity Error in [Shop] { shop: Shop, @revision version: Long, type?: Size, readers: Set<Human> };\n\
        entity Note in [Shop] { shop: Shop, title: String };";
    const RULES: &str = "permit (principal, action, resource is Error) when { principal in resource.shop.admin };\n\
        permit (principal, action == Action::\"read\", resource is Note) when { principal in resource.shop.admin };";

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = format!("atom-clients-{name}-{}", std::process::id());
            let dir = Self(std::env::temp_dir().join(dir));
            let _ = fs::remove_dir_all(&dir.0);
            dir.write("schema/a.cedarschema", MODELS);
            dir.write("schema/a.cedar", RULES);
            dir
        }

        fn write(&self, name: &str, text: &str) {
            let at = self.0.join(name);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap()
        }

        fn settings(&self, clients: &str) {
            self.write("proton.toml", &format!("runtime = \"atom\"\n{clients}"));
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn clients_follow_the_models() {
        let dir = Folder::new("follow");
        dir.settings("[clients]\ntypescript = \"web/atom.ts\"\ngo = \"srv/shop-api/atom.go\"\n");
        assert_eq!(stale(&operations::load(&dir.0).unwrap()).len(), 2);
        operations::open(&dir.0).unwrap();
        assert!(stale(&operations::load(&dir.0).unwrap()).is_empty());
        let (ts, go) = (dir.read("web/atom.ts"), dir.read("srv/shop-api/atom.go"));
        assert!(ts.contains("type?: \"s\" | \"+1\" | \"-1\" | null"), "{ts}");
        assert!(go.contains("\npackage shopapi\n"), "{go}");

        // A model that does not hold leaves them, and they are not up to date
        // with one that changed, whatever its tests say.
        dir.write("schema/a.cedarschema", "entity");
        operations::open(&dir.0).unwrap();
        assert_eq!(dir.read("web/atom.ts"), ts);
        dir.write("schema/a.cedarschema", &MODELS.replace("title", "heading"));
        dir.write("access.tests.toml", "[fixtures]\nNone = [{ id = 1 }]\n");
        assert_eq!(stale(&operations::load(&dir.0).unwrap()).len(), 2);
        operations::open(&dir.0).unwrap();
        assert!(dir.read("web/atom.ts").contains("heading: string"));
    }

    #[test]
    fn a_file_of_someone_else_stays() {
        let dir = Folder::new("stays");
        dir.settings("[clients]\ntypescript = \"main.ts\"\n");
        dir.write("main.ts", "export {}\n");
        let why = operations::open(&dir.0).err().unwrap().to_string();
        assert!(why.contains("main.ts") && why.contains("not one"), "{why}");
        assert_eq!(dir.read("main.ts"), "export {}\n");
    }

    #[test]
    fn a_wrong_place_is_told() {
        let dir = Folder::new("places");
        for wrong in [
            "clients = 1",
            "[clients]\nrust = \"src/atom.rs\"",
            "[clients]\ngo = \"atom.ts\"",
            "[clients]\ngo = 1",
            "[clients]\ngo = \"/tmp/atom.go\"",
            "[clients]\ngo = \"../atom.go\"",
        ] {
            dir.settings(wrong);
            let p = operations::load(&dir.0).unwrap();
            assert!(p.diagnostics.iter().any(|d| d.code == "P0197"), "{wrong}");
        }
    }

    /// Go has one space for all names of a package, and the runtime's are in
    /// it too.
    #[test]
    fn names_that_are_taken_get_another() {
        let dir = Folder::new("names");
        dir.settings("");
        let p = operations::load(&dir.0).unwrap();
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        let schema = p.schema.as_ref().unwrap();
        let go = text(
            schema,
            &p.operations,
            &p.jobs,
            Language::Go,
            Path::new("atom/atom.go"),
        );
        for has in [
            "\ntype ErrorRecord struct {",
            "\ntype Error struct {",
            "\tSizeX1      Size = \"+1\"",
            "\tSizeX1Value Size = \"-1\"",
            // It counts its changes, so each names the one it was read at.
            "\n\tcountedUpdates[ErrorRecordUpdate]\n",
            "\tReaders SetOf\n",
        ] {
            assert!(go.contains(has), "{has} is not in\n{go}");
        }
        // No rule lets anyone write one.
        assert!(!go.contains("NoteCreate"), "{go}");
        let ts = text(
            schema,
            &p.operations,
            &p.jobs,
            Language::TypeScript,
            Path::new("a.ts"),
        );
        assert!(
            ts.contains("    create: never\n    update: never\n"),
            "{ts}"
        );
    }
}

//! The brief every request from Studio to the agent starts with: where the
//! project is, what its files are for, the data model and access rules as
//! they stand, and how to work on them with Proton.

use crate::reset;
use crate::studio::layout::type_text;
use crate::studio::project::Open;
use crate::CLI;
use proton_core::project::Project;
use proton_core::schema::Scope;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::Path;

/// What of the project goes before a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum About {
    /// The task says it all.
    Nothing,
    /// Where it is.
    Place,
    /// The model, the rules and how to work on them.
    Project,
}

impl About {
    /// The whole request, on the project as it stands.
    pub fn with(self, open: &Open, task: &str) -> String {
        let brief = match self {
            Self::Nothing => return task.into(),
            Self::Place => place(&open.dir),
            Self::Project => {
                let on = reset::describe(open.database());
                brief(&open.dir, open.project.as_ref(), Some(&on))
            }
        };
        request(&brief, task)
    }
}

/// Where the project is, for a task that says itself what to read.
pub fn place(dir: &Path) -> String {
    format!("Context: a Proton project in {}.\n", dir.display())
}

/// The project as the agent should see it before the task.
pub fn brief(dir: &Path, project: Option<&Project>, database: Option<&str>) -> String {
    let mut s = place(dir);
    s.push_str(
        "Proton compiles a Cedar schema and Cedar policies into SQL tables and row filters, and proves \
         what the policies allow. Files: schema/*.cedarschema is the data model (entities with Proton's \
         storage annotations), schema/*.cedar the access policies, access.props.cedar the properties to \
         prove (never weaken them to make a proof pass), access.tests.toml the fixtures and expected \
         decisions, migrations/<dialect>/ the SQL migrations (editable), seeds/NNNN_name.toml seed data as fixtures ([fixtures] and [[grant]], as access.tests.toml has them, \
         for any database, and [[generate]] blocks for many records; the seeds tool checks them), \
         [operations] in proton.toml and operations/*.ts the app's own code, which Atom runs in one transaction under the \
         rules: for a step that reads and decides, or whose writes must all hold or none (`check` writes operations/atom.d.ts, \
         its types); [jobs] there has Atom run an operation later: after another write, by the clock, or when code starts it; [functions] there are code \
         that calls other services, and [hooks] what such services call, each with the hosts and secrets it may use; [settings] there declares what that code takes from the environment (APP_… names, set in .env, no secrets). Any sample data goes there, never in a script or a database directly. \
         Use the proton MCP tools (check, prove, test, explain, matrix, list, advise, migrate, seeds, rls, materialize, cedar; ui_check, ui_prepare and ui_test for the app's own UI in ui/, which \
         ui/AGENTS.md describes) to check \
         your work; the proton-cedar skill describes the format, and proton-operations the code. Access lives in the \
         policies: never put row filters or access checks in SQL.\n",
    );
    let Some(p) = project else {
        return s;
    };
    match &p.schema {
        None => {
            let _ = writeln!(
                s,
                "The project does not compile now ({} problem(s)):",
                p.diagnostics.len()
            );
            for d in p.diagnostics.iter().take(8) {
                let at = d.file.clone().unwrap_or_default();
                let _ = writeln!(s, "- {} {}: {}", d.code, at, d.message);
            }
        }
        Some(schema) => {
            if let Some(t) = &schema.tenant {
                let inc: Vec<String> = schema
                    .role_includes
                    .iter()
                    .map(|(r, i)| format!("{r} includes {}", i.join(", ")))
                    .collect();
                let _ = writeln!(
                    s,
                    "Tenant: {t}; roles {}{}.",
                    schema.roles.join(", "),
                    if inc.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", inc.join("; "))
                    }
                );
            }
            s.push_str("Models (table, scope: fields):\n");
            for m in schema.models.values() {
                let scope = match &m.scope {
                    Scope::Global => "global".to_string(),
                    Scope::TenantRoot => "the tenant".to_string(),
                    Scope::Tenant { field } => format!("in the tenant via {field}"),
                };
                let fields: Vec<String> = m
                    .fields
                    .values()
                    .map(|f| format!("{} {}", f.name, type_text(&f.ty, f.optional)))
                    .collect();
                let rules = m.access.actions.len()
                    + m.access.fields.values().map(|f| f.len()).sum::<usize>();
                let _ = writeln!(
                    s,
                    "- {} ({}, {scope}, {rules} rules): {}",
                    m.name,
                    m.table,
                    fields.join(", ")
                );
            }
            for of in &p.operations {
                let input: Vec<String> = (of.input.iter())
                    .map(|(name, i)| {
                        format!("{name}{}: {}", if i.optional { "?" } else { "" }, i.ty)
                    })
                    .collect();
                let _ = writeln!(
                    s,
                    "{} {}({}) answers with {}: {}",
                    match of.outside {
                        Some(_) => "Function",
                        None => "Operation",
                    },
                    of.name,
                    input.join(", "),
                    of.result,
                    of.handler
                );
            }
            for of in &p.hooks {
                let (name, handler) = (&of.name, &of.handler);
                let _ = writeln!(
                    s,
                    "Hook {name}, called by another service, as {}: {handler}",
                    of.role
                );
            }
            for of in &p.jobs {
                let _ = writeln!(
                    s,
                    "Job {} runs {} as {}, {}",
                    of.name,
                    of.run,
                    of.role,
                    of.when()
                );
            }
            let _ = writeln!(
                s,
                "Declared properties: {}. Test cases: {}.",
                p.props.items.len(),
                p.suite.as_ref().map_or(0, |t| t.cases.len())
            );
            if !p.diagnostics.is_empty() {
                let _ = writeln!(s, "Current problems: {}.", p.diagnostics.len());
            }
        }
    }
    if let Some(db) = database {
        let _ = writeln!(s, "Database in use from Studio: {db}.");
    }
    s
}

/// The request that builds the app a person agreed to in Studio.
pub fn new_app(dir: &Path) -> String {
    format!(
        "Build a new Atom app in {}, which has none yet. I agreed to the plan in {}: do not \
         interview me and do not ask me to confirm it. Build all of it, with its tests, proofs, \
         migrations and seeds, as the guide `new-app` says under \"A plan from Studio\": read it \
         with the `guide` tool of the proton MCP server, or `{CLI} guide new-app`.",
        dir.display(),
        crate::studio::answers::ANSWERS,
    )
}

/// The brief followed by the task.
pub fn request(brief: &str, task: &str) -> String {
    format!("{brief}\nTask: {task}")
}

#[cfg(test)]
mod tests {
    use super::{brief, new_app, place};

    #[test]
    fn a_new_app_names_a_guide_that_is_there() {
        let text = new_app(std::path::Path::new("/tmp/shop"));
        assert!(text.contains("`new-app`"), "{text}");
        let guide = crate::new::guide("new-app").unwrap();
        assert!(guide.contains("\n## A plan from Studio\n"));
    }

    #[test]
    fn briefs_the_model_and_the_rules() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let p = proton_core::project::load(&dir).unwrap();
        let b = brief(&dir, Some(&p), Some("SQLite, .proton/atom.sqlite"));
        assert!(
            b.contains("Tenant: Workspace; roles admin, editor, viewer"),
            "{b}"
        );
        assert!(
            b.contains("- Project (project, in the tenant via workspace"),
            "{b}"
        );
        assert!(b.contains("never weaken them"), "{b}");
        let short = place(&dir);
        assert!(
            b.starts_with(&short) && short.lines().count() == 1,
            "{short}"
        );
        assert!(
            b.ends_with("Database in use from Studio: SQLite, .proton/atom.sqlite.\n"),
            "{b}"
        );
    }
}

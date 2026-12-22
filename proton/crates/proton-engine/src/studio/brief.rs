//! The brief every request from Studio to the agent starts with: where the
//! project is, what its files are for, the data model and access rules as
//! they stand, and how to work on them with Proton.

use crate::studio::layout::type_text;
use proton_core::project::Project;
use proton_core::schema::Scope;
use std::fmt::Write as _;
use std::path::Path;

/// The project as the agent should see it before the task.
pub fn brief(dir: &Path, project: Option<&Project>, database: Option<&str>) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Context: a Proton project in {}.", dir.display());
    s.push_str(
        "Proton compiles a Cedar schema and Cedar policies into SQL tables and row filters, and proves \
         what the policies allow. Files: schema/*.cedarschema is the data model (entities with Proton's \
         storage annotations), schema/*.cedar the access policies, access.props.cedar the properties to \
         prove (never weaken them to make a proof pass), access.tests.toml the fixtures and expected \
         decisions, migrations/<dialect>/ the SQL migrations (editable), seeds/NNNN_name.toml seed data as fixtures ([fixtures] and [[grant]], as access.tests.toml has them, \
         for any database, and [[generate]] blocks for many records; the seeds tool checks them). Any sample data goes there, never in a script or a database directly. \
         Use the proton MCP tools (check, prove, test, explain, matrix, list, advise, migrate, seeds, rls, materialize, cedar; ui_check, ui_prepare and ui_test for the app's own UI in ui/, which \
         ui/AGENTS.md describes) to check \
         your work; in Claude Code the proton-cedar skill describes the format. Access lives in the \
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

/// The request that starts a new app in an empty folder: the agent reads the
/// answers given in Studio, asks about what is open, then writes the app. Codex has no plugins, so it gets the skill by path.
pub fn new_app(dir: &Path, plugin: &Path) -> String {
    format!(
        "Start a new Atom app in {}, which has none yet. My answers to the first questions are in \
         {}: read them, ask me only about what is still open, show me the plan, then build it, as \
         the proton-new-app skill says. If you do not have that skill, read and follow {}.",
        dir.display(),
        crate::studio::answers::ANSWERS,
        plugin.join("skills/proton-new-app/SKILL.md").display()
    )
}

/// The request that starts a new app from the person's documents, taken
/// into the project by [`crate::studio::spec::take`].
pub fn from_spec(dir: &Path, plugin: &Path, spec: &crate::studio::spec::Taken) -> String {
    let mut s = format!(
        "Start a new Atom app in {}, which has none yet, from my documents: {}. Read them \
         (a .txt beside a PDF or Word file is its text), ask me only about what they leave \
         open, show me the plan, then build it, as the proton-new-app skill says under \
         \"Starting from documents\". If you do not have that skill, read and follow {}.",
        dir.display(),
        spec.files.join(", "),
        plugin.join("skills/proton-new-app/SKILL.md").display()
    );
    for note in &spec.notes {
        let _ = write!(s, " Note: {note}.");
    }
    s
}

/// The brief followed by the task.
pub fn request(brief: &str, task: &str) -> String {
    format!("{brief}\nTask: {task}")
}

#[cfg(test)]
mod tests {
    use super::{brief, from_spec, new_app};

    #[test]
    fn a_new_app_names_a_skill_that_is_there() {
        let plugin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin");
        let text = new_app(std::path::Path::new("/tmp/shop"), &plugin);
        let skill = text.split("follow ").nth(1).unwrap().trim_end_matches('.');
        let body = std::fs::read_to_string(skill).unwrap();
        assert!(body.contains("\nname: proton-new-app\n"), "{text}");
    }

    #[test]
    fn a_spec_names_its_files_and_a_section_that_is_there() {
        let plugin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin");
        let spec = crate::studio::spec::Taken {
            files: vec![".proton/spec/a.pdf".into(), ".proton/spec/a.pdf.txt".into()],
            notes: vec!["b.pdf has no text".into()],
        };
        let text = from_spec(std::path::Path::new("/tmp/shop"), &plugin, &spec);
        assert!(
            text.contains(".proton/spec/a.pdf, .proton/spec/a.pdf.txt"),
            "{text}"
        );
        assert!(text.ends_with("Note: b.pdf has no text."), "{text}");
        let skill = plugin.join("skills/proton-new-app/SKILL.md");
        let body = std::fs::read_to_string(skill).unwrap();
        assert!(body.contains("\n## Starting from documents\n"));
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
        assert!(
            b.ends_with("Database in use from Studio: SQLite, .proton/atom.sqlite.\n"),
            "{b}"
        );
    }
}

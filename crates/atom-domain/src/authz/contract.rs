//! What Atom's own APIs ask of the app it runs.
//!
//! Atom decides on its own objects in the app ([`super::proton::Check`]): on
//! the platform's one record, on a tenant, on a caller, on a file. An app
//! that leaves out one of those models or actions still runs: every check on
//! what it left out is refused. That may be meant (an app with no files, no
//! PKI), or a mistake that would otherwise show only as refusals. Atom names
//! at startup what is missing, and with `ATOM_APP_STRICT` refuses to start.

use atom_app::App;

/// One model and action Atom's APIs check, and what they guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub model: String,
    pub action: &'static str,
    pub guards: &'static str,
}

const PLATFORM: [(&str, &str); 6] = [
    ("create_tenant", "creating tenants"),
    (
        "manage_platform",
        "running the platform: every tenant, API endpoints, audit",
    ),
    ("read_platform", "reading how the platform runs"),
    ("rotate_keys", "rotating signing keys"),
    ("check_access", "the check API across the platform"),
    (
        "provision_pki",
        "provisioning certificate authorities across the platform",
    ),
];

const TENANT: [(&str, &str); 6] = [
    ("read", "reading a tenant"),
    ("update", "changing a tenant"),
    ("manage_members", "a tenant's members, invitations, roles"),
    ("check_access", "the check API in a tenant"),
    ("provision_pki", "a tenant's certificate authority"),
    ("call_endpoints", "a tenant's custom API endpoints"),
];

const CALLER: [(&str, &str); 4] = [
    ("read", "reading callers"),
    ("update", "changing callers"),
    ("delete", "deleting callers"),
    ("manage_credentials", "callers' passwords, keys and tokens"),
];

const FILE: [(&str, &str); 3] = [
    ("read", "reading files"),
    ("update", "uploading and replacing files"),
    ("delete", "deleting files"),
];

/// Every model and action Atom's APIs check in `app`. The tenant is the
/// model the app marks `@tenant`; callers are its principal models.
pub fn requirements(app: &App) -> Vec<Requirement> {
    let tenant = app.tenant_model().unwrap_or(atom_app::DEFAULT_TENANT_MODEL);
    let req = |model: &str, (action, guards): &(&'static str, &'static str)| Requirement {
        model: model.to_string(),
        action,
        guards,
    };
    let mut all: Vec<Requirement> = PLATFORM
        .iter()
        .map(|a| req(atom_app::PLATFORM_MODEL, a))
        .collect();
    all.extend(TENANT.iter().map(|a| req(tenant, a)));
    for caller in app.schema().principal_models() {
        all.extend(CALLER.iter().map(|a| req(&caller.name, a)));
    }
    all.extend(FILE.iter().map(|a| req(FILE_MODEL, a)));
    all
}

/// The model files are kept in: `atom-files`' `FILE_MODEL`, named here as
/// that crate depends on this one.
const FILE_MODEL: &str = "File";

/// What of [`requirements`] `app` does not declare.
pub fn missing(app: &App) -> Vec<Requirement> {
    requirements(app)
        .into_iter()
        .filter(|r| app.target(&r.model, r.action).is_err())
        .collect()
}

#[derive(Debug, thiserror::Error)]
#[error("the app lacks what Atom's APIs check ({}); declare it, or unset ATOM_APP_STRICT", list(.0))]
pub struct Incomplete(pub Vec<Requirement>);

fn list(missing: &[Requirement]) -> String {
    missing
        .iter()
        .map(|r| format!("{}:{}", r.model, r.action))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Name what `app` lacks, one warning each; with `strict`, refuse it.
pub fn verify(app: &App, strict: bool) -> Result<(), Incomplete> {
    let missing = missing(app);
    if missing.is_empty() {
        return Ok(());
    }
    if strict {
        return Err(Incomplete(missing));
    }
    for r in &missing {
        tracing::warn!(
            model = %r.model,
            action = r.action,
            "the app does not declare {}:{}: Atom refuses {}",
            r.model,
            r.action,
            r.guards
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_default_app_declares_everything_atom_checks() {
        let app = App::atom().expect("Atom's default app compiles");
        assert_eq!(missing(&app), vec![]);
        assert!(verify(&app, true).is_ok());
    }

    /// Magistrala's app keeps no files; everything else Atom checks, it
    /// declares.
    #[test]
    fn magistrala_app_declares_everything_but_files() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/magistrala");
        let app = App::load(&dir).expect("Magistrala's app compiles");
        assert_eq!(app.tenant_model(), Some("Workspace"));
        let missing: Vec<String> = missing(&app)
            .iter()
            .map(|r| format!("{}:{}", r.model, r.action))
            .collect();
        assert_eq!(missing, ["File:read", "File:update", "File:delete"]);
    }

    #[test]
    fn an_app_without_the_platform_is_named_and_refused_when_strict() {
        let dir = std::env::temp_dir().join(format!("atom-contract-{}", uuid::Uuid::new_v4()));
        let schema = dir.join("schema");
        std::fs::create_dir_all(&schema).unwrap();
        std::fs::write(
            schema.join("app.cedarschema"),
            "@tenant\nentity Workspace { @unique name: String, admin: Role };\n",
        )
        .unwrap();
        let app = App::load(&dir).expect("the app compiles");
        std::fs::remove_dir_all(&dir).unwrap();

        let missing = missing(&app);
        assert!(missing
            .iter()
            .any(|r| r.model == "Platform" && r.action == "create_tenant"));
        assert!(missing
            .iter()
            .any(|r| r.model == "Workspace" && r.action == "manage_members"));
        // Built-in actions on the tenant are there without declaring them.
        assert!(!missing
            .iter()
            .any(|r| r.model == "Workspace" && r.action == "read"));

        assert!(verify(&app, false).is_ok());
        let refused = verify(&app, true).unwrap_err().to_string();
        assert!(refused.contains("Platform:create_tenant"), "{refused}");
    }
}

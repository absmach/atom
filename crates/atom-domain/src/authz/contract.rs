//! What Atom's own APIs ask of the app it runs.
//!
//! Atom decides on its own objects in the app ([`super::proton::Check`]): on
//! the platform's one record, on a tenant, on a caller, on a file, and on
//! whatever the app's grants may point at. Check those declarations before
//! migrating. Explicit warning mode permits incomplete development apps.
//! Omitting a feature from validation never grants access or disables routes.

use atom_app::atom;
use atom_app::App;

pub use atom::{covers, Requirement, FEATURES, FILE_MODEL};

/// Every model and action Atom's APIs check in `app`: Proton's list, which
/// `proton check` and `proton deploy` read too.
pub fn requirements(app: &App) -> Vec<Requirement> {
    atom::requirements(app.schema())
}

/// What of [`requirements`] `app` does not declare.
pub fn missing(app: &App) -> Vec<Requirement> {
    atom::missing(app.schema())
}

#[derive(Debug, thiserror::Error)]
pub enum Incomplete {
    #[error(
        "missing app requirements ({}). Declare them or list intentional optional omissions in \
         ATOM_APP_WITHOUT. For development only, set ATOM_APP_STRICT=false",
        list(.0)
    )]
    Missing(Vec<Requirement>),
    #[error("ATOM_APP_WITHOUT names `{0}`, not one of {FEATURES:?}")]
    UnknownFeature(String),
}

fn list(missing: &[Requirement]) -> String {
    missing
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Return the number of unexpected missing declarations allowed in warning
/// mode. Strict deployments must have none before database initialization.
pub fn verify(app: &App, strict: bool, without: &[String]) -> Result<usize, Incomplete> {
    let missing = atom::refused(app.schema(), without).map_err(Incomplete::UnknownFeature)?;
    if missing.is_empty() {
        return Ok(0);
    }
    if strict {
        return Err(Incomplete::Missing(missing));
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
    Ok(missing.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every capability Atom maps to a check on the platform or a tenant is
    /// one the contract names.
    #[test]
    fn capability_checks_are_in_the_contract() {
        let auth = crate::auth::AuthContext::default();
        let capabilities = [
            "read",
            "rotate",
            "create",
            "authz.check",
            "pki.provision",
            "pki.provision_automated",
            "policy.manage",
            "role.manage",
            "manage",
            "write",
        ];
        for capability in capabilities {
            for (kind, check) in [
                (
                    "platform",
                    super::super::proton::Check::platform_capability(&auth, capability),
                ),
                (
                    "tenant",
                    super::super::proton::Check::tenant_capability(
                        &auth,
                        uuid::Uuid::nil(),
                        capability,
                    ),
                ),
            ] {
                assert_eq!(
                    covers(check.kind, check.action),
                    Some(true),
                    "{kind} {capability} -> {}",
                    check.action
                );
            }
        }
    }

    #[test]
    fn atom_default_app_declares_everything_atom_checks() {
        let app = App::atom().expect("Atom's default app compiles");
        assert_eq!(missing(&app), vec![]);
        assert!(verify(&app, true, &[]).is_ok());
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
        // Left out on purpose, it passes strict.
        assert!(verify(&app, true, &[]).is_err());
        assert_eq!(verify(&app, true, &["files".to_string()]).unwrap(), 0);
        assert_eq!(verify(&app, false, &[]).unwrap(), 3);
        assert!(verify(&app, false, &["typo".into()]).is_err());
        assert!(matches!(
            verify(&app, true, &["file".to_string()]),
            Err(Incomplete::UnknownFeature(f)) if f == "file"
        ));
    }

    /// The files Proton's new-app skill starts every app from, with nothing
    /// but a tenant added, pass strict.
    #[test]
    fn a_new_app_starts_with_everything_atom_checks() {
        let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../proton/plugin/skills/proton-new-app/core");
        let dir = std::env::temp_dir().join(format!("atom-new-app-{}", uuid::Uuid::new_v4()));
        let schema = dir.join("schema");
        std::fs::create_dir_all(&schema).unwrap();
        for file in ["core.cedarschema", "core.cedar"] {
            let text = std::fs::read_to_string(core.join(file)).unwrap();
            std::fs::write(schema.join(file), text.replace("Tenant", "Shop")).unwrap();
        }
        std::fs::write(
            schema.join("app.cedarschema"),
            "@tenant\nentity Shop { @unique name: String, admin: Role };\n",
        )
        .unwrap();
        let app = App::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(verify(&app.unwrap(), true, &[]).unwrap(), 0);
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

        assert_eq!(verify(&app, false, &[]).unwrap(), missing.len());
        let optional = FEATURES.map(String::from);
        assert!(verify(&app, true, &optional).is_err());
        let refused = verify(&app, true, &[]).unwrap_err().to_string();
        assert!(refused.contains("Platform:create_tenant"), "{refused}");
    }
}

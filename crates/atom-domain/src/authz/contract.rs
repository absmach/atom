//! What Atom's own APIs ask of the app it runs.
//!
//! Atom decides on its own objects in the app ([`super::proton::Check`]): on
//! the platform's one record, on a tenant, on a caller, on a file, and on
//! whatever the app's grants may point at. Check those declarations before
//! migrating. Explicit warning mode permits incomplete development apps.
//! Omitting a feature from validation never grants access or disables routes.

use atom_app::App;

pub use atom_app::FILE_MODEL;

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
    let access = (atom_app::MANAGE_ACCESS, "grants and custom roles");
    all.extend(app.grantable().iter().map(|m| req(m, &access)));
    all
}

/// Whether [`requirements`] names `action` for a check of `kind` (see
/// [`super::proton::Check`]); `None` for kinds that are not Atom's own
/// objects, such as the check API's, which ask about whatever the caller names.
pub fn covers(kind: &str, action: &str) -> Option<bool> {
    let actions: &[(&str, &str)] = match kind {
        "platform" => &PLATFORM,
        "tenant" | "membership" => &TENANT,
        "entity" | "credential" => &CALLER,
        "file" => &FILE,
        _ => return None,
    };
    Some(actions.iter().any(|(a, _)| *a == action))
}

/// What an app may leave out on purpose, by name (`ATOM_APP_WITHOUT`): files,
/// certificate authorities, custom API endpoints, the check API.
pub const FEATURES: [&str; 4] = ["files", "pki", "endpoints", "check"];

/// The feature of [`FEATURES`] `r` belongs to, if any: everything else is
/// what any app Atom serves needs.
fn feature(r: &Requirement) -> Option<&'static str> {
    match r.action {
        _ if r.model == FILE_MODEL => Some("files"),
        "provision_pki" => Some("pki"),
        "call_endpoints" => Some("endpoints"),
        "check_access" => Some("check"),
        _ => None,
    }
}

/// What of [`requirements`] `app` does not declare.
pub fn missing(app: &App) -> Vec<Requirement> {
    requirements(app)
        .into_iter()
        .filter(|r| app.target(&r.model, r.action).is_err())
        .collect()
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
        .map(|r| {
            let omission = feature(r)
                .map(|name| format!(", feature {name}"))
                .unwrap_or_default();
            format!("{}:{} ({}{omission})", r.model, r.action, r.guards)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Return the number of unexpected missing declarations allowed in warning
/// mode. Strict deployments must have none before database initialization.
pub fn verify(app: &App, strict: bool, without: &[String]) -> Result<usize, Incomplete> {
    if let Some(unknown) = without.iter().find(|f| !FEATURES.contains(&f.as_str())) {
        return Err(Incomplete::UnknownFeature(unknown.clone()));
    }
    let missing: Vec<Requirement> = missing(app)
        .into_iter()
        .filter(|r| feature(r).is_none_or(|f| !without.iter().any(|w| w == f)))
        .collect();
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

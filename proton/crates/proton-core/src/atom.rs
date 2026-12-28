//! What Atom's own APIs ask of the app it runs.
//!
//! Atom decides on its own objects in the app: on the platform's one record,
//! on a tenant, on a caller, on a file, and on whatever the app's grants may
//! point at. Atom in production refuses to start an app that leaves any of
//! these out, except the optional [`FEATURES`] it names on purpose; Proton
//! reads the same list to say so before a deploy. Leaving a feature out never
//! grants access or disables routes.

use std::collections::BTreeSet;

use crate::policy::Action;
use crate::schema::{FieldType, Model, Runtime, Schema, GRANT};
use crate::write::atoms_own;

/// The model of the platform Atom runs: one record, what is done above any
/// tenant is done to it (`create_tenant`, `rotate_keys`, ...).
pub const PLATFORM_MODEL: &str = "Platform";

/// The model of Atom's app whose records are files.
pub const FILE_MODEL: &str = "File";

/// The model of Atom's tenants in Atom's default app. An app of its own names
/// its tenant model as it likes (`@tenant`).
pub const DEFAULT_TENANT_MODEL: &str = "Tenant";

/// The action that shares a record: updating a record is no right to share it.
pub const MANAGE_ACCESS: &str = "manage_access";

/// One model and action Atom's APIs check, and what they guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub model: String,
    pub action: &'static str,
    pub guards: &'static str,
}

impl Requirement {
    /// The optional feature of [`FEATURES`] this belongs to, if any:
    /// everything else is what any app Atom serves needs.
    pub fn feature(&self) -> Option<&'static str> {
        if self.model == FILE_MODEL {
            return Some("files");
        }
        feature(self.action)
    }
}

/// The optional feature of [`FEATURES`] that a tenant's action is for.
pub fn feature(action: &str) -> Option<&'static str> {
    match action {
        "provision_pki" => Some("pki"),
        "call_endpoints" => Some("endpoints"),
        "check_access" => Some("check"),
        _ => None,
    }
}

impl std::fmt::Display for Requirement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} ({}", self.model, self.action, self.guards)?;
        if let Some(name) = self.feature() {
            write!(f, ", feature {name}")?;
        }
        write!(f, ")")
    }
}

/// What an app may leave out on purpose, by name (`ATOM_APP_WITHOUT`): files,
/// certificate authorities, custom API endpoints, the check API.
pub const FEATURES: [&str; 4] = ["files", "pki", "endpoints", "check"];

pub const PLATFORM: [(&str, &str); 6] = [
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

pub const TENANT: [(&str, &str); 6] = [
    ("read", "reading a tenant"),
    ("update", "changing a tenant"),
    ("manage_members", "a tenant's members, invitations, roles"),
    ("check_access", "the check API in a tenant"),
    ("provision_pki", "a tenant's certificate authority"),
    ("call_endpoints", "a tenant's custom API endpoints"),
];

pub const CALLER: [(&str, &str); 4] = [
    ("read", "reading callers"),
    ("update", "changing callers"),
    ("delete", "deleting callers"),
    ("manage_credentials", "callers' passwords, keys and tokens"),
];

pub const FILE: [(&str, &str); 3] = [
    ("read", "reading files"),
    ("update", "uploading and replacing files"),
    ("delete", "deleting files"),
];

/// The models the app's grants may point at: the values of the generated
/// grant model's `resource_type`. None without `@grant` templates.
pub fn grantable(schema: &Schema) -> &[String] {
    match schema
        .models
        .get(GRANT)
        .and_then(|m| m.fields.get("resource_type"))
        .map(|f| &f.ty)
    {
        Some(FieldType::Enum { values, .. }) => values,
        _ => &[],
    }
}

/// The `@grant` templates that give something when granted on a record of
/// `model`: those of rules on its records, and on what is in them.
pub fn templates_on(schema: &Schema, model: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![model];
    while let Some(name) = stack.pop() {
        let Some(m) = schema.models.get(name).filter(|_| seen.insert(name)) else {
            continue;
        };
        let access = &m.access;
        (access.actions.values().chain(access.custom.values()))
            .chain(access.fields.values().flat_map(|f| f.values()))
            .filter_map(|rule| rule.allow.as_ref())
            .for_each(|p| p.templates(&mut out));
        let within = |child: &&Model| {
            child.parents.iter().any(|f| {
                matches!(&child.fields[f].ty,
                    FieldType::Ref { target } | FieldType::Many { target, .. } if target == name)
            })
        };
        stack.extend(
            schema
                .models
                .values()
                .filter(within)
                .map(|c| c.name.as_str()),
        );
    }
    out
}

/// Every model and action Atom's APIs check in `schema`. The tenant is the
/// model the app marks `@tenant`; callers are its principal models.
pub fn requirements(schema: &Schema) -> Vec<Requirement> {
    let tenant = schema.tenant.as_deref().unwrap_or(DEFAULT_TENANT_MODEL);
    let req = |model: &str, (action, guards): &(&'static str, &'static str)| Requirement {
        model: model.to_string(),
        action,
        guards,
    };
    let mut all: Vec<Requirement> = PLATFORM.iter().map(|a| req(PLATFORM_MODEL, a)).collect();
    all.extend(TENANT.iter().map(|a| req(tenant, a)));
    for caller in schema.principal_models() {
        all.extend(CALLER.iter().map(|a| req(&caller.name, a)));
    }
    all.extend(FILE.iter().map(|a| req(FILE_MODEL, a)));
    let access = (MANAGE_ACCESS, "grants and custom roles");
    all.extend(grantable(schema).iter().map(|m| req(m, &access)));
    all
}

/// Whether `model` has `action`: one of its own, or one of the four every
/// model has.
pub fn declares(schema: &Schema, model: &str, action: &str) -> bool {
    schema
        .models
        .get(model)
        .is_some_and(|m| m.actions.iter().any(|a| a == action) || Action::parse(action).is_some())
}

/// Whether `action` on `model` is one that Atom's own APIs check, such as
/// `manage_access`: not for a scoped token, which would widen itself with it.
pub fn reserves(schema: &Schema, model: &str, action: &str) -> bool {
    Action::parse(action).is_none()
        && (requirements(schema).iter()).any(|r| r.model == model && r.action == action)
}

/// What of [`requirements`] `schema` does not declare.
pub fn missing(schema: &Schema) -> Vec<Requirement> {
    requirements(schema)
        .into_iter()
        .filter(|r| !declares(schema, &r.model, r.action))
        .collect()
}

/// What Atom in production refuses an app on Atom for (`runtime = "atom"`):
/// [`missing`]; nothing for an app on Proton's own runtime.
pub fn for_production(schema: &Schema) -> Vec<Requirement> {
    match schema.runtime {
        Runtime::Atom => missing(schema),
        Runtime::Proton => Vec::new(),
    }
}

/// Where Atom does not do what the rules of an app on it may lead one to
/// expect. None of it keeps the app from starting.
pub fn warnings(schema: &Schema) -> Vec<String> {
    let mut out = Vec::new();
    if schema.runtime != Runtime::Atom {
        return out;
    }
    let permits = |m: &Model, a| m.access.action(a).is_some_and(|r| r.allow.is_some());
    let kept: Vec<&str> = (schema.principal_models())
        .filter(|m| !permits(m, Action::Delete))
        .map(|m| m.name.as_str())
        .collect();
    if !kept.is_empty() {
        out.push(format!(
            "no rule permits `delete` on {}: nobody can delete these callers",
            kept.join(", ")
        ));
    }
    for m in schema.models.values().filter(|m| atoms_own(schema, m)) {
        if m.access.action(Action::Create).is_some() {
            let asked = match m.principal {
                Some(_) => "`update` on the tenant it is made in",
                None => "`create_tenant` on Platform",
            };
            out.push(format!(
                "the rules for `create` on {} do nothing: Atom asks for {asked}",
                m.name
            ));
        }
    }
    out
}

/// What of [`missing`] Atom in production still refuses when the features
/// `without` names are left out on purpose; the error is a name that is not
/// one of [`FEATURES`].
pub fn refused(schema: &Schema, without: &[String]) -> Result<Vec<Requirement>, String> {
    if let Some(unknown) = without.iter().find(|f| !FEATURES.contains(&f.as_str())) {
        return Err(unknown.clone());
    }
    Ok(missing(schema)
        .into_iter()
        .filter(|r| r.feature().is_none_or(|f| !without.iter().any(|w| w == f)))
        .collect())
}

/// Whether [`requirements`] names `action` for a check of `kind`; `None` for
/// kinds that are not Atom's own objects, such as the check API's, which ask
/// about whatever the caller names.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn warned(runtime: Runtime, rules: &str) -> Vec<String> {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let shop = match runtime {
            Runtime::Atom => "@tenant entity Shop { name: String, admin: Role };",
            Runtime::Proton => {
                "@global @principal entity Human { name: String };
                 @tenant entity Shop { name: String, admin: Role };"
            }
        };
        let sources = [
            source("schema/app.cedarschema", shop),
            source("schema/app.cedar", rules),
        ];
        let c = crate::schema::compile_for(&sources, runtime);
        warnings(&c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)))
    }

    const ADMIN: &str = "when { resource has tenant && principal in resource.tenant.admin };";

    #[test]
    fn warns_of_callers_nobody_can_delete() {
        let delete = |kinds: &[&str]| -> String {
            let rule = |k| {
                format!(
                    "permit (principal, action == Action::\"delete\", resource is {k}) {ADMIN}\n"
                )
            };
            kinds.iter().map(rule).collect()
        };
        let all = [
            "Human",
            "Device",
            "ServiceAccount",
            "Workload",
            "Application",
            "Agent",
        ];
        assert_eq!(warned(Runtime::Atom, &delete(&all)), [""; 0]);
        // A rule that only forbids lets nobody do it.
        let forbid = "forbid (principal, action == Action::\"delete\", resource is Agent);";
        assert_eq!(
            warned(Runtime::Atom, &format!("{}{forbid}", delete(&all[..4]))),
            ["no rule permits `delete` on Application, Agent: nobody can delete these callers"]
        );
        assert_eq!(warned(Runtime::Proton, ""), [""; 0]);
    }

    #[test]
    fn warns_of_create_rules_atom_does_not_ask() {
        let create = format!(
            "permit (principal, action == Action::\"create\", resource is Device) {ADMIN}
             permit (principal, action == Action::\"create\", resource is Shop);"
        );
        let found = warned(Runtime::Atom, &create);
        let of = |m: &str| {
            found
                .iter()
                .find(|w| w.contains(&format!("`create` on {m} ")))
        };
        assert!(of("Device")
            .unwrap()
            .ends_with("`update` on the tenant it is made in"));
        assert!(of("Shop").unwrap().ends_with("`create_tenant` on Platform"));
        assert!(of("Human").is_none());
    }
}

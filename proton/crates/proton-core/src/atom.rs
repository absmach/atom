//! What Atom's own APIs ask of the app it runs.
//!
//! Atom decides on its own objects in the app: on the platform's one record,
//! on a tenant, on a caller, on a file, and on whatever the app's grants may
//! point at. Atom in production refuses to start an app that leaves any of
//! these out, except the optional [`FEATURES`] it names on purpose; Proton
//! reads the same list to say so before a deploy. Leaving a feature out never
//! grants access or disables routes.

use std::collections::{BTreeMap, BTreeSet};

use crate::policy::Action;
use crate::schema::{FieldType, Model, Runtime, Schema, GRANT};
use crate::write::atoms_own;
use crate::Diagnostic;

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

/// The action on a tenant that guards its members and invitations. An app that
/// declares [`CHANGE`] and [`ROLE`] on it is told what happens, and to whom:
/// `context: { change: String, role: String }`.
pub const MANAGE_MEMBERS: &str = "manage_members";

/// What happens, by the name of a [`MemberChange`].
pub const CHANGE: &str = "change";

/// A role that the member or the invitation has or would get. A change that is
/// about several is asked for each, and one about none has it empty.
pub const ROLE: &str = "role";

/// What a caller asks of a tenant's members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberChange {
    /// Seeing who is a member, by name and with which roles.
    ListMembers,
    ListInvitations,
    /// Making an invitation, or taking one back.
    Invite,
    /// Making somebody a member without asking them, and finding whom.
    Add,
    SetRoles,
    /// Taking out another member.
    Remove,
    /// Ending the caller's own membership.
    Leave,
}

impl MemberChange {
    pub const ALL: [Self; 7] = [
        Self::ListMembers,
        Self::ListInvitations,
        Self::Invite,
        Self::Add,
        Self::SetRoles,
        Self::Remove,
        Self::Leave,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ListMembers => "list_members",
            Self::ListInvitations => "list_invitations",
            Self::Invite => "invite",
            Self::Add => "add",
            Self::SetRoles => "set_roles",
            Self::Remove => "remove",
            Self::Leave => "leave",
        }
    }
}

/// The request attributes to ask [`MANAGE_MEMBERS`] with for `change`, about
/// `roles`: all of them must be allowed. An app that declares none is asked
/// once, whatever happens.
pub fn member_questions(
    schema: &Schema,
    change: MemberChange,
    roles: &BTreeSet<String>,
) -> Vec<BTreeMap<String, String>> {
    let declared = |name: &str| {
        let names = schema.context.get(MANAGE_MEMBERS);
        names.is_some_and(|names| names.contains(name))
    };
    let mut about: Vec<&str> = match declared(ROLE) {
        true => roles.iter().map(String::as_str).collect(),
        false => Vec::new(),
    };
    if about.is_empty() {
        about.push("");
    }
    let question = |role: &str| {
        [(CHANGE, change.name()), (ROLE, role)]
            .into_iter()
            .filter(|(name, _)| declared(name))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    about.into_iter().map(question).collect()
}

/// What the rules of [`MANAGE_MEMBERS`] read that Atom never says. Such a test
/// is always false, and one with `!=` always true.
pub(crate) fn wrong_member_rules(schema: &Schema) -> Vec<Diagnostic> {
    let tenant = (schema.tenant.as_ref()).and_then(|t| schema.models.get(t));
    let Some(tenant) = tenant.filter(|t| t.actions.iter().any(|a| a == MANAGE_MEMBERS)) else {
        return Vec::new();
    };
    let wrong = |message: String, help: String| {
        Diagnostic::new("P0189", message)
            .at(format!("action {MANAGE_MEMBERS}"))
            .help(help)
    };
    let mut out: Vec<Diagnostic> = (schema.context.get(MANAGE_MEMBERS).into_iter().flatten())
        .filter(|name| ![CHANGE, ROLE].contains(&name.as_str()))
        .map(|name| {
            wrong(
                format!("Atom does not say `context.{name}` of `{MANAGE_MEMBERS}`"),
                format!("it says `{CHANGE}` and `{ROLE}`"),
            )
        })
        .collect();
    let mut tested = BTreeSet::new();
    if let Some(rule) = tenant.access.custom(MANAGE_MEMBERS) {
        for pred in rule.allow.iter().chain(&rule.deny) {
            pred.contexts(&mut tested);
        }
    }
    let changes = MemberChange::ALL.map(MemberChange::name);
    for (name, like, value) in tested {
        let known: Vec<&str> = match name.as_str() {
            CHANGE => changes.to_vec(),
            ROLE => schema.roles.iter().map(String::as_str).collect(),
            _ => continue,
        };
        if !like && !value.is_empty() && !known.contains(&value.as_str()) {
            out.push(wrong(
                format!("`context.{name}` of `{MANAGE_MEMBERS}` is never \"{value}\""),
                format!("it is one of {}", known.join(", ")),
            ));
        }
    }
    out
}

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
/// certificate authorities, the check API.
pub const FEATURES: [&str; 3] = ["files", "pki", "check"];

pub const PLATFORM: [(&str, &str); 6] = [
    ("create_tenant", "creating tenants"),
    (
        "manage_platform",
        "running the platform: every tenant, audit",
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
    ("delete", "deleting a tenant"),
    (MANAGE_MEMBERS, "a tenant's members, invitations, roles"),
    ("check_access", "the check API in a tenant"),
    ("provision_pki", "a tenant's certificate authority"),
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
/// That one is Atom's on every model, also where no grant can be made yet.
pub fn reserves(schema: &Schema, model: &str, action: &str) -> bool {
    action == MANAGE_ACCESS
        || Action::parse(action).is_none()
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

    /// A shop whose `manage_members` has `attributes`, under `rules`.
    fn members(attributes: &str, rules: &str) -> crate::schema::Compiled {
        let models = format!(
            "@tenant entity Shop {{ name: String, @includes(\"clerk\") admin: Role, clerk: Role }};
             action manage_members appliesTo {{
               principal: [Human], resource: [Shop], context: {{ {attributes} }}
             }};"
        );
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            source("schema/app.cedarschema", &models),
            source("schema/app.cedar", rules),
        ];
        crate::schema::compile_for(&sources, Runtime::Atom)
    }

    #[test]
    fn asks_of_members_what_the_app_declares() {
        let asked = |attributes: &str, roles: &[&str]| -> Vec<String> {
            let c = members(attributes, "");
            let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
            let roles = roles.iter().map(|r| r.to_string()).collect();
            (member_questions(&schema, MemberChange::SetRoles, &roles).iter())
                .map(|q| format!("{q:?}"))
                .collect()
        };
        let both = "change: String, role: String";
        assert_eq!(
            asked(both, &["clerk", "admin"]),
            [
                r#"{"change": "set_roles", "role": "admin"}"#,
                r#"{"change": "set_roles", "role": "clerk"}"#
            ]
        );
        assert_eq!(asked(both, &[]), [r#"{"change": "set_roles", "role": ""}"#]);
        // Once, when no rule could tell the roles apart.
        assert_eq!(
            asked("change: String", &["clerk", "admin"]),
            [r#"{"change": "set_roles"}"#]
        );
        assert_eq!(asked("", &["clerk", "admin"]), ["{}"]);
    }

    #[test]
    fn refuses_rules_about_members_that_atom_never_meets() {
        let said = |attributes: &str, test: &str| -> Vec<String> {
            let rule = format!(
                "permit (principal, action == Action::\"manage_members\", resource is Shop)
                 when {{ principal in resource.admin && {test} }};"
            );
            let found = members(attributes, &rule).diagnostics;
            assert!(found.iter().all(|d| d.code == "P0189"), "{found:?}");
            found.into_iter().map(|d| d.message).collect()
        };
        let both = "change: String, role: String";
        for right in [
            r#"context.change == "leave""#,
            r#"!(context.change == "remove" && context.role == "admin")"#,
            r#"context.role == """#,
            r#"context.role like "cl*""#,
        ] {
            assert_eq!(said(both, right), [""; 0], "{right}");
        }
        assert_eq!(
            said(both, r#"context.change != "delete""#),
            [r#"`context.change` of `manage_members` is never "delete""#]
        );
        assert_eq!(
            said(both, r#"!(context.role == "owner")"#),
            [r#"`context.role` of `manage_members` is never "owner""#]
        );
        assert_eq!(
            said("kind: String", r#"context.kind != "remove""#),
            ["Atom does not say `context.kind` of `manage_members`"]
        );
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

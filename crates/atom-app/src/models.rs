//! What the app's models look like, for a client that shows any app's
//! records without knowing the app.

use proton_core::schema::{FieldType, Origin, Scope};
use serde::Serialize;

use crate::{App, PLATFORM_MODEL};

/// A model whose records `/app/list` returns.
#[derive(Clone, Debug, Serialize)]
pub struct ModelInfo {
    pub name: String,
    /// One of Atom's own models, with no field of the app's on it.
    pub built_in: bool,
    /// Its records are callers: people, devices, services.
    pub principal: bool,
    /// The kind of caller they are, as a `principal` field names it: `human`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Its records are Atom's callers or tenants: made and deleted through
    /// Atom's own API.
    pub atoms_own: bool,
    /// Its records belong to a tenant, or are the tenants.
    pub in_tenant: bool,
    /// The grant templates that give something on a record of it.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub grants: std::collections::BTreeSet<String>,
    /// The fields a list returns, in its order.
    pub fields: Vec<FieldInfo>,
    /// The fields that hold many records, read and changed on their own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<SetInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SetInfo {
    pub name: String,
    /// The model of its members.
    pub target: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct FieldInfo {
    pub name: String,
    /// `text`, `int`, `timestamp`, ..., or `enum`, `ref`, `principal`, `roles`.
    #[serde(rename = "type")]
    pub kind: String,
    pub optional: bool,
    /// The model a `ref` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The values of an `enum`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// The field that holds the record's tenant.
    pub tenant: bool,
    /// A new record needs a value for it: it has no default.
    pub required: bool,
    /// Atom sets it; a write may not.
    pub kept: bool,
    /// It counts the writes to the record: a change sends the one it read as
    /// `expected_revision`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub revision: bool,
    /// A change may be an amount to add to it: `{"add": 1}`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub adds: bool,
    /// It can be filled, and then not changed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// A list's `search` looks through it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub searched: bool,
}

impl App {
    /// What an app that somebody lets into their account may be given: each
    /// model and action a scoped token may have, `read` alone or all of them.
    /// Changing people and tenants is left out: that is asked for by name.
    pub fn grantable_actions(&self, change: bool) -> Vec<(String, String)> {
        use proton_core::policy::Action;
        let schema = self.schema();
        let mut all = Vec::new();
        for m in (schema.models.values())
            .filter(|m| !m.join && !m.membership && m.origin != Origin::Generated)
            .filter(|m| m.name != PLATFORM_MODEL)
        {
            let mut add = |action: &str| all.push((m.name.clone(), action.to_string()));
            let ruled = |a| m.access.action(a).is_some_and(|r| r.allow.is_some());
            if ruled(Action::Read) {
                add("read");
            }
            let guarded = m.principal.as_ref().is_some_and(|k| k.as_str() == "human")
                || schema.tenant.as_deref() == Some(m.name.as_str());
            if !change || guarded {
                continue;
            }
            for (action, name) in [
                (Action::Create, "create"),
                (Action::Update, "update"),
                (Action::Delete, "delete"),
            ] {
                if ruled(action) {
                    add(name);
                }
            }
            (m.actions.iter())
                .filter(|a| !a.contains('.') && !crate::atom::reserves(schema, &m.name, a))
                .for_each(|a| add(a));
        }
        all
    }

    /// The app's models, without the tables Proton generates, the
    /// memberships, and the platform, whose one record holds no data.
    pub fn models(&self) -> Vec<ModelInfo> {
        self.schema()
            .models
            .values()
            .filter(|m| {
                !m.join
                    && !m.membership
                    && m.origin != Origin::Generated
                    && m.name != PLATFORM_MODEL
            })
            .map(|m| ModelInfo {
                name: m.name.clone(),
                // The app's rules extend a built-in model too, not only its fields.
                built_in: m.origin == Origin::Prelude
                    || (m.origin == Origin::Extended && m.fields.values().all(|f| f.implicit)),
                principal: m.principal.is_some(),
                kind: m.principal.as_ref().map(|k| k.as_str().to_string()),
                atoms_own: proton_core::write::atoms_own(self.schema(), m),
                in_tenant: m.scope != Scope::Global,
                grants: proton_core::atom::templates_on(self.schema(), &m.name),
                sets: (m.fields.values())
                    .filter_map(|f| match &f.ty {
                        FieldType::Many { target, .. } => Some(SetInfo {
                            name: f.name.clone(),
                            target: target.clone(),
                        }),
                        _ => None,
                    })
                    .collect(),
                fields: m
                    .fields
                    .values()
                    .filter_map(|f| {
                        let (kind, target, values) = match &f.ty {
                            FieldType::Scalar { scalar } => (name(scalar), None, vec![]),
                            FieldType::Enum { values, .. } => {
                                ("enum".to_string(), None, values.clone())
                            }
                            FieldType::Ref { target } => {
                                ("ref".to_string(), Some(target.clone()), vec![])
                            }
                            FieldType::PrincipalRef => ("principal".to_string(), None, vec![]),
                            FieldType::Roles => ("roles".to_string(), None, vec![]),
                            // Kept in a table of its own: see `sets`.
                            FieldType::Many { .. } => return None,
                        };
                        Some(FieldInfo {
                            name: f.name.clone(),
                            kind,
                            optional: f.optional,
                            target,
                            values,
                            tenant: matches!(&m.scope, Scope::Tenant { field } if *field == f.name),
                            required: !f.optional
                                && !f.implicit
                                && f.default.is_none()
                                && f.stamp.is_none(),
                            kept: f.stamp.is_some()
                                || proton_core::write::kept(self.schema(), m, f),
                            revision: f.stamp == Some(proton_core::schema::Stamp::Revision),
                            adds: f.stamp.is_none()
                                && proton_core::write::adds(self.schema(), m, f),
                            once: f.once,
                            searched: m.searched().any(|s| s.name == f.name),
                        })
                    })
                    .collect(),
            })
            .collect()
    }
}

/// A scalar's name, as Proton writes it.
fn name(scalar: &proton_core::schema::Scalar) -> String {
    serde_json::to_value(scalar)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_say_what_a_list_returns() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/magistrala");
        let app = App::load(std::path::Path::new(dir)).expect("the example compiles");
        let models = app.models();
        let model = |name: &str| models.iter().find(|m| m.name == name);

        let channel = model("Channel").expect("the app's own model");
        assert!(!channel.built_in && !channel.principal && channel.in_tenant);
        let field = |name: &str| channel.fields.iter().find(|f| f.name == name);
        assert!(field("workspace").expect("its tenant").tenant);
        let group = field("group").expect("a reference");
        assert_eq!(
            (group.kind.as_str(), group.target.as_deref(), group.tenant),
            ("ref", Some("Group"), false)
        );
        let name = field("name").expect("a text");
        assert_eq!(name.kind, "text");
        assert!(name.required && !name.kept && !group.required);
        assert!(field("publishers").is_none(), "a list leaves sets out");
        let sets: Vec<_> = (channel.sets.iter())
            .map(|s| (s.name.as_str(), s.target.as_str()))
            .collect();
        assert_eq!(sets, [("publishers", "Device"), ("subscribers", "Device")]);
        // A grant on a group reaches what is in it; one on a rule, no channel.
        let grants = |name: &str| &model(name).expect("a model").grants;
        assert!(channel.grants.contains("channel_publisher"));
        assert!(!channel.grants.contains("device_viewer"));
        assert!(grants("Group").is_superset(&channel.grants));
        assert!(!grants("Device").contains("channel_publisher"));

        let device = model("Device").expect("a caller with fields of the app's");
        assert!(device.principal && !device.built_in);
        let status = device.fields.iter().find(|f| f.name == "status");
        assert!(device.atoms_own && !channel.atoms_own);
        assert!(status.expect("a caller's status").kept);
        assert!(model("Agent").expect("a caller with rules only").built_in);
        for hidden in ["Grant", "GrantRole", "Membership", PLATFORM_MODEL] {
            assert!(model(hidden).is_none(), "{hidden}");
        }
        assert!(
            !models.iter().any(|m| m.name.contains("publishers")),
            "join tables are Proton's own"
        );
    }
}

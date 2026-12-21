//! What the app's models look like, for a client that shows any app's
//! records without knowing the app.

use proton_core::schema::{FieldType, Origin, Scope};
use serde::Serialize;
use std::collections::BTreeSet;

use crate::{App, PLATFORM_MODEL};

/// A model whose records `/app/list` returns.
#[derive(Clone, Debug, Serialize)]
pub struct ModelInfo {
    pub name: String,
    /// One of Atom's own models, with no field of the app's on it.
    pub built_in: bool,
    /// Its records are callers: people, devices, services.
    pub principal: bool,
    /// Its records belong to a tenant, or are the tenants.
    pub in_tenant: bool,
    /// The fields a list returns, in its order.
    pub fields: Vec<FieldInfo>,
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
    /// A list's `search` looks through it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub searched: bool,
}

impl App {
    /// The tables that hold the app's own records: its models, those of
    /// Atom's it extends, its sets and the memberships.
    pub fn tables(&self) -> BTreeSet<&str> {
        let models = self.schema().models.values();
        models
            .filter(|m| {
                matches!(m.origin, Origin::Project | Origin::Extended) || m.join || m.membership
            })
            .map(|m| m.table.as_str())
            .collect()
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
                in_tenant: m.scope != Scope::Global,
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
                            // Kept in a table of its own; a list leaves it out.
                            FieldType::Many { .. } => return None,
                        };
                        Some(FieldInfo {
                            name: f.name.clone(),
                            kind,
                            optional: f.optional,
                            target,
                            values,
                            tenant: matches!(&m.scope, Scope::Tenant { field } if *field == f.name),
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
        assert_eq!(field("name").expect("a text").kind, "text");
        assert!(field("publishers").is_none(), "a list leaves sets out");

        let device = model("Device").expect("a caller with fields of the app's");
        assert!(device.principal && !device.built_in);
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

//! What a scoped access token allows on the app's models, as Proton's
//! scopes. A token names app models in its ceiling as `object_type`
//! `app:<Model>` (object kind `app`); `platform` and `tenant` limits cover
//! every model, and an `object_kind` limit of `app` too; an `object` limit
//! reaches the one record of that id. A limit naming another kind of object,
//! or an action a model does not have, allows nothing here: a scoped token
//! fails closed.

use proton_core::contract::{Scope, ScopedRecord};
use proton_core::policy::Action;
use proton_core::schema::Schema;
use std::collections::BTreeSet;
use uuid::Uuid;

/// Who asks: the caller, and the scoped token it presents, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Who {
    pub caller: Uuid,
    /// The credential of a scoped access token; `None` for a session or an
    /// unscoped token.
    pub token: Option<Uuid>,
}

impl From<Uuid> for Who {
    fn from(caller: Uuid) -> Self {
        Who {
            caller,
            token: None,
        }
    }
}

/// One limit row of a token's ceiling, with one of its actions.
pub(crate) struct Limit {
    pub mode: String,
    pub tenant: Option<Uuid>,
    pub kind: Option<String>,
    pub object_type: Option<String>,
    pub object: Option<Uuid>,
    pub action: String,
}

/// The single records `limits` reach.
pub(crate) fn records(limits: &[Limit]) -> Vec<ScopedRecord> {
    limits
        .iter()
        .filter(|l| l.mode == "object")
        .flat_map(|l| {
            let id = l.object;
            actions(&l.action).into_iter().filter_map(move |action| {
                Some(ScopedRecord {
                    action,
                    id: proton_core::list::Value::Text(id?.to_string()),
                })
            })
        })
        .collect()
}

/// Atom's name for an action, as Proton's: Atom changes a record by `write`.
/// Atom's name for an action, as Proton's: Atom changes a record by
/// `write`, and `manage` is the whole of it, reading, changing, removing.
fn actions(name: &str) -> Vec<Action> {
    match name {
        "write" => vec![Action::Update],
        "manage" => vec![Action::Read, Action::Update, Action::Delete],
        a => Action::parse(a).into_iter().collect(),
    }
}

/// The scopes `limits` allow in `tenant`.
pub(crate) fn scopes(schema: &Schema, limits: &[Limit], tenant: Option<Uuid>) -> BTreeSet<Scope> {
    let mut out = BTreeSet::new();
    for l in limits {
        if l.tenant.is_some() && l.tenant != tenant {
            continue;
        }
        // Atom's own objects: its callers by kind, and the tenant.
        let callers = |kind: Option<&str>| -> Vec<&String> {
            schema
                .principal_models()
                .filter(|m| {
                    kind.is_none_or(|k| m.principal.as_ref().is_some_and(|p| p.as_str() == k))
                })
                .map(|m| &m.name)
                .collect()
        };
        let models: Vec<&String> =
            match (l.mode.as_str(), l.kind.as_deref(), l.object_type.as_deref()) {
                ("platform" | "tenant", _, _) | ("object_kind", Some("app"), _) => {
                    schema.models.keys().collect()
                }
                ("object_kind", Some("entity"), _) => callers(None),
                ("object_type", Some("entity"), Some(t)) => callers(t.strip_prefix("entity:")),
                ("object_kind" | "object_type", Some("tenant"), _) => schema
                    .tenant
                    .as_ref()
                    .and_then(|t| schema.models.get_key_value(t))
                    .map(|(k, _)| vec![k])
                    .unwrap_or_default(),
                ("object_type", Some("app"), Some(t)) => t
                    .strip_prefix("app:")
                    .and_then(|m| schema.models.get_key_value(m))
                    .map(|(k, _)| vec![k])
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
        for action in actions(&l.action) {
            out.extend(models.iter().map(|m| Scope {
                model: (*m).clone(),
                action,
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(
        mode: &str,
        tenant: Option<Uuid>,
        kind: Option<&str>,
        ty: Option<&str>,
        action: &str,
    ) -> Limit {
        Limit {
            mode: mode.into(),
            tenant,
            kind: kind.map(Into::into),
            object_type: ty.map(Into::into),
            object: (mode == "object").then(Uuid::new_v4),
            action: action.into(),
        }
    }

    #[test]
    fn a_ceiling_maps_to_scopes_and_fails_closed() {
        let app = crate::atom_project().expect("Atom's project");
        let s = app.schema();
        let t = Uuid::new_v4();
        let other = Uuid::new_v4();
        let has = |set: &BTreeSet<Scope>, m: &str, a: Action| {
            set.contains(&Scope {
                model: m.into(),
                action: a,
            })
        };
        let one = scopes(
            s,
            &[limit(
                "object_type",
                None,
                Some("app"),
                Some("app:Device"),
                "read",
            )],
            Some(t),
        );
        assert_eq!(one.len(), 1);
        assert!(has(&one, "Device", Action::Read));
        // Every model, in the token's tenant only.
        let all = scopes(s, &[limit("tenant", Some(t), None, None, "write")], Some(t));
        assert_eq!(all.len(), s.models.len());
        assert!(has(&all, "Device", Action::Update));
        assert!(scopes(
            s,
            &[limit("tenant", Some(t), None, None, "write")],
            Some(other)
        )
        .is_empty());
        assert_eq!(
            scopes(s, &[limit("platform", None, None, None, "read")], None).len(),
            s.models.len()
        );
        // What names no app model, or no action of one, allows nothing.
        for l in [
            limit("object", None, None, None, "read"),
            limit(
                "object_type",
                None,
                Some("app"),
                Some("app:Nothing"),
                "read",
            ),
            limit("object_kind", None, Some("resource"), None, "read"),
        ] {
            assert!(scopes(s, &[l], Some(t)).is_empty());
        }
        // Atom's own objects are the app's callers and tenant; `manage` is
        // the whole of a record.
        let devices = scopes(
            s,
            &[limit(
                "object_type",
                None,
                Some("entity"),
                Some("entity:device"),
                "read",
            )],
            Some(t),
        );
        assert_eq!(devices.len(), 1);
        assert!(has(&devices, "Device", Action::Read));
        let all = scopes(s, &[limit("platform", None, None, None, "manage")], Some(t));
        assert!(has(&all, "Human", Action::Delete) && has(&all, "Tenant", Action::Read));
        // A limit on one record reaches that record, for the actions it names.
        let one_record = records(&[
            limit("object", None, None, None, "read"),
            limit("object", None, None, None, "write"),
            limit("object", None, None, None, "manage"),
            limit("tenant", Some(t), None, None, "read"),
        ]);
        assert_eq!(
            one_record.iter().map(|r| r.action).collect::<Vec<_>>(),
            [
                Action::Read,
                Action::Update,
                Action::Read,
                Action::Update,
                Action::Delete
            ]
        );
    }
}

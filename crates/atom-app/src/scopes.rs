//! What a scoped access token allows on the app's models, as Neutron's
//! scopes. A token names app models in its ceiling as `object_type`
//! `app:<Model>` (object kind `app`); `platform` and `tenant` limits cover
//! every model, and an `object_kind` limit of `app` too; an `object` limit
//! reaches the one record of that id. A limit naming another kind of object,
//! or an action a model does not have, allows nothing here: a scoped token
//! fails closed.

use neutron_core::contract::{Scope, ScopedRecord};
use neutron_core::policy::Action;
use neutron_core::schema::Schema;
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
        .filter_map(|l| {
            Some(ScopedRecord {
                action: action(&l.action)?,
                id: neutron_core::list::Value::Text(l.object?.to_string()),
            })
        })
        .collect()
}

/// Atom's name for an action, as Neutron's: Atom changes a record by `write`.
fn action(name: &str) -> Option<Action> {
    match name {
        "write" => Some(Action::Update),
        a => Action::parse(a),
    }
}

/// The scopes `limits` allow in `tenant`.
pub(crate) fn scopes(schema: &Schema, limits: &[Limit], tenant: Option<Uuid>) -> BTreeSet<Scope> {
    let mut out = BTreeSet::new();
    for l in limits {
        let Some(action) = action(&l.action) else {
            continue;
        };
        if l.tenant.is_some() && l.tenant != tenant {
            continue;
        }
        let models: Vec<&String> =
            match (l.mode.as_str(), l.kind.as_deref(), l.object_type.as_deref()) {
                ("platform" | "tenant", _, _) | ("object_kind", Some("app"), _) => {
                    schema.models.keys().collect()
                }
                ("object_type", Some("app"), Some(t)) => t
                    .strip_prefix("app:")
                    .and_then(|m| schema.models.get_key_value(m))
                    .map(|(k, _)| vec![k])
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
        out.extend(models.into_iter().map(|m| Scope {
            model: m.clone(),
            action,
        }));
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
                Some("entity"),
                Some("entity:device"),
                "read",
            ),
            limit(
                "object_type",
                None,
                Some("app"),
                Some("app:Nothing"),
                "read",
            ),
            limit("object_kind", None, Some("resource"), None, "read"),
            limit("platform", None, None, None, "manage"),
        ] {
            assert!(scopes(s, &[l], Some(t)).is_empty());
        }
        // A limit on one record reaches that record, for the actions it names.
        let one_record = records(&[
            limit("object", None, None, None, "read"),
            limit("object", None, None, None, "write"),
            limit("object", None, None, None, "manage"),
            limit("tenant", Some(t), None, None, "read"),
        ]);
        assert_eq!(
            one_record.iter().map(|r| r.action).collect::<Vec<_>>(),
            [Action::Read, Action::Update]
        );
    }
}

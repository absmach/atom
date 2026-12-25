//! What a scoped access token allows on the app's models, as Proton's
//! scopes. Each of a token's scopes (`access_token_scopes`) is one action on
//! one model, in every tenant or one, on every record or one. A scope naming
//! no model of the app, or an action it does not have, allows nothing: a
//! scoped token fails closed.

use proton_core::contract::{Scope, ScopedRecord};
use std::collections::BTreeSet;
use uuid::Uuid;

/// Who asks: the caller, and the scoped token it presents, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// One of a token's scopes, as stored.
pub(crate) struct ScopeRow {
    pub model: String,
    pub action: String,
    pub tenant: Option<Uuid>,
    pub record: Option<Uuid>,
}

/// The columns a scope is read from: model, action, tenant, record.
pub(crate) type Row = (String, String, Option<Uuid>, Option<Uuid>);

impl From<Row> for ScopeRow {
    fn from((model, action, tenant, record): Row) -> Self {
        ScopeRow {
            model,
            action,
            tenant,
            record,
        }
    }
}

/// Whether `row` holds in `tenant`.
fn in_tenant(row: &ScopeRow, tenant: Option<Uuid>) -> bool {
    row.tenant.is_none() || row.tenant == tenant
}

/// The models and actions `rows` allow on every record in `tenant`.
pub(crate) fn scopes(rows: &[ScopeRow], tenant: Option<Uuid>) -> BTreeSet<Scope> {
    rows.iter()
        .filter(|r| r.record.is_none() && in_tenant(r, tenant))
        .map(|r| Scope {
            model: r.model.clone(),
            action: Scope::target(&r.action),
        })
        .collect()
}

/// The single records `rows` reach in `tenant`.
pub(crate) fn records(rows: &[ScopeRow], tenant: Option<Uuid>) -> Vec<ScopedRecord> {
    rows.iter()
        .filter(|r| in_tenant(r, tenant))
        .filter_map(|r| {
            Some(ScopedRecord {
                model: r.model.clone(),
                action: Scope::target(&r.action),
                id: proton_core::list::Value::Text(r.record?.to_string()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(model: &str, action: &str, tenant: Option<Uuid>, record: Option<Uuid>) -> ScopeRow {
        ScopeRow {
            model: model.into(),
            action: action.into(),
            tenant,
            record,
        }
    }

    #[test]
    fn scopes_hold_in_their_tenant_and_reach_their_records() {
        let t = Uuid::new_v4();
        let other = Uuid::new_v4();
        let one = Uuid::new_v4();
        let rows = [
            row("Device", "read", None, None),
            row("Device", "update", Some(t), None),
            row("Human", "delete", None, Some(one)),
            row("Device", "restart", Some(other), None),
        ];
        let device = |action: &str| Scope {
            model: "Device".into(),
            action: Scope::target(action),
        };
        assert_eq!(
            scopes(&rows, Some(t)),
            BTreeSet::from([device("read"), device("update")])
        );
        assert_eq!(
            scopes(&rows, Some(other)),
            BTreeSet::from([device("read"), device("restart")]),
            "a tenant's scope holds in that tenant only"
        );
        assert_eq!(
            records(&rows, None),
            vec![ScopedRecord {
                model: "Human".into(),
                action: Scope::target("delete"),
                id: proton_core::list::Value::Text(one.to_string()),
            }]
        );
    }
}

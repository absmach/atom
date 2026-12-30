//! What an app may ask for: `read`, `write`, or one action on one model by
//! name, `Order:read`; and who the person is, with OpenID Connect's `openid`,
//! `profile` and `email`.

use uuid::Uuid;

use crate::{authz::proton, error::AppError, models::token::AccessTokenScope};

/// Reading every record the person may read.
pub const READ: &str = "read";
/// Changing them too, and what else the app does, but for people and tenants
/// themselves.
pub const WRITE: &str = "write";
/// Who the person is: their id alone, without the next two.
pub const OPENID: &str = "openid";
pub const PROFILE: &str = "profile";
pub const EMAIL: &str = "email";
/// Staying connected, for an app that asks for nothing on the records. One
/// that does stays connected anyway.
pub const OFFLINE: &str = "offline_access";

/// The scopes that have a name of their own.
pub const NAMED: [&str; 6] = [READ, WRITE, OPENID, PROFILE, EMAIL, OFFLINE];

/// The most scopes one request names. `read` and `write` are one each.
const MOST: usize = 50;

/// Whether `scope` gives something on the app's records.
pub fn on_records(scope: &str) -> bool {
    scope == READ || scope == WRITE || scope.contains(':')
}

/// The scopes `asked` names, in order and once each. Names Atom does not know
/// are left out, as OAuth wants; an action no scope can give is refused.
/// Nothing asked for is `read`.
pub fn parse(asked: Option<&str>) -> Result<Vec<String>, String> {
    let names: Vec<&str> = asked.unwrap_or_default().split_whitespace().collect();
    if names.is_empty() {
        return Ok(vec![READ.to_string()]);
    }
    let mut known = Vec::new();
    for name in names {
        if let Some((model, action)) = name.split_once(':') {
            proton::scopable(model, action).map_err(|e| e.to_string())?;
        } else if !NAMED.contains(&name) {
            continue;
        }
        known.push(name.to_string());
    }
    known.sort();
    known.dedup();
    match known.len() {
        0 => Err("none of these scopes is known here".into()),
        n if n > MOST => Err(format!("at most {MOST} scopes")),
        _ => Ok(known),
    }
}

/// Whether an app with these scopes gets a refresh token.
pub(crate) fn stays(scopes: &[String]) -> bool {
    scopes.iter().any(|s| on_records(s) || s == OFFLINE)
}

/// The scopes of `agreed` as an access token has them, in `tenant` alone when
/// there is one. What the app no longer has is left out.
pub(crate) fn expand(
    agreed: &[String],
    tenant: Option<Uuid>,
) -> Result<Vec<AccessTokenScope>, AppError> {
    let mut all = Vec::new();
    for name in agreed {
        match name.split_once(':') {
            Some((model, action)) => {
                if proton::scopable(model, action).is_ok() {
                    all.push((model.to_string(), action.to_string()));
                }
            }
            None if name == READ => all.extend(proton::grantable_actions(false)?),
            None if name == WRITE => all.extend(proton::grantable_actions(true)?),
            None => {}
        }
    }
    all.sort();
    all.dedup();
    Ok(all
        .into_iter()
        .map(|(model, action)| AccessTokenScope {
            model,
            action,
            tenant_id: tenant,
            record_id: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(asked: &str) -> Result<Vec<String>, String> {
        parse(Some(asked))
    }

    #[test]
    fn a_request_names_scopes_once_and_nothing_is_read() {
        assert_eq!(parse(None).unwrap(), ["read"]);
        assert_eq!(parsed("  ").unwrap(), ["read"]);
        assert_eq!(
            parsed("write read Device:update read").unwrap(),
            ["Device:update", "read", "write"]
        );
        assert_eq!(parsed("read phone").unwrap(), ["read"], "unknown: left out");
        assert!(parsed("phone").is_err(), "but not all of them");
        assert!(parsed("Nothing:read").is_err());
        assert!(parsed("Device:fly").is_err());
        assert!(parsed("Tenant:manage_members").is_err(), "Atom's own");
    }

    #[test]
    fn read_reads_everything_and_write_leaves_people_and_tenants() {
        let has = |all: &[AccessTokenScope], model: &str, action: &str| {
            all.iter().any(|s| s.model == model && s.action == action)
        };
        let read = expand(&["read".into()], None).unwrap();
        assert!(read.iter().all(|s| s.action == "read"));
        assert!(has(&read, "Human", "read") && has(&read, "Tenant", "read"));

        let tenant = Uuid::new_v4();
        let write = expand(&["write".into()], Some(tenant)).unwrap();
        assert!(write.iter().all(|s| s.tenant_id == Some(tenant)));
        assert!(has(&write, "Device", "read") && has(&write, "Device", "update"));
        for model in ["Human", "Tenant"] {
            assert!(has(&write, model, "read"));
            assert!(!has(&write, model, "update") && !has(&write, model, "delete"));
        }
        let manages = write.iter().find(|s| s.action.contains("manage"));
        assert!(manages.is_none(), "{manages:?}");
        assert!(has(
            &expand(&["Human:update".into()], None).unwrap(),
            "Human",
            "update"
        ));
        for nothing in [
            vec![],
            vec!["openid".into(), "email".into()],
            vec!["Gone:read".into()],
        ] {
            assert!(expand(&nothing, None).unwrap().is_empty(), "{nothing:?}");
        }
    }
}

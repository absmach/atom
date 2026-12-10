//! Proton decides on Atom's own objects.
//!
//! Atom's capability checks become checks in Atom's app ([`Check::of`]): on
//! the platform's one record (`create_tenant`, `manage_platform`, ...), on a
//! tenant (`read`, `update`, `manage_members`, ...), on a caller (`read`,
//! `update`, `delete`, `manage_credentials`). Lifecycle stays Atom's: an
//! inactive caller or tenant is allowed nothing. What the app has no model of,
//! or no rule for, is refused.

use uuid::Uuid;

use crate::{
    auth::AuthContext,
    db::Database,
    error::AppError,
    models::policy::{AuthzRequest, AuthzResponse},
};

/// One check in Atom's app.
pub struct Check<'a> {
    /// What it is about, for the comparison's metric and log: `tenant`,
    /// `entity`, `membership`, `credential`.
    pub kind: &'static str,
    /// Who asks: the caller, or the subject of a delegated check.
    pub subject: Uuid,
    pub model: &'a str,
    pub id: Uuid,
    pub tenant: Option<Uuid>,
    pub action: &'a str,
}

impl Check<'static> {
    /// May the caller manage `tenant`'s members and invitations?
    pub fn members(auth: &AuthContext, tenant: Uuid) -> Self {
        Self {
            kind: "membership",
            subject: auth.entity_id,
            model: "Tenant",
            id: tenant,
            tenant: Some(tenant),
            action: "manage_members",
        }
    }

    /// May the caller do `action` above any tenant: on the platform's one
    /// record (`create_tenant`, `manage_platform`, `rotate_keys`, ...)?
    pub fn platform(auth: &AuthContext, action: &'static str) -> Self {
        Self {
            kind: "platform",
            subject: auth.entity_id,
            model: atom_app::PLATFORM_MODEL,
            id: atom_app::PLATFORM,
            tenant: None,
            action,
        }
    }

    /// May the caller do `action` on `tenant` itself (`read`, `update`,
    /// `check_access`, `provision_pki`)?
    pub fn tenant(auth: &AuthContext, tenant: Uuid, action: &'static str) -> Self {
        Self {
            kind: "tenant",
            subject: auth.entity_id,
            model: "Tenant",
            id: tenant,
            tenant: Some(tenant),
            action,
        }
    }

    /// May the caller do `action` on the caller `id` (`read`, `update`,
    /// `delete`, `manage_credentials`)? Its kind and tenant are looked up;
    /// `None` when there is no such caller.
    pub async fn caller(
        pool: &Database,
        auth: &AuthContext,
        id: Uuid,
        action: &'static str,
    ) -> Result<Option<Self>, AppError> {
        let sql = "SELECT kind, tenant_id FROM entities WHERE id = $1";
        let found: Option<(String, Option<Uuid>)> = match pool {
            Database::Postgres(p) => sqlx::query_as(sql).bind(id).fetch_optional(p).await,
            Database::Sqlite(l) => sqlx::query_as(sql).bind(id).fetch_optional(&l.pool).await,
        }
        .map_err(|e| AppError::Internal(e.into()))?;
        Ok(found.and_then(|(kind, tenant)| {
            Some(Self {
                kind: "entity",
                subject: auth.entity_id,
                model: caller_model(&kind)?,
                id,
                tenant,
                action,
            })
        }))
    }
}

impl Check<'static> {
    /// The check in Atom's app that Atom's capability `capability` at
    /// `scope` is: on the platform's record, on a tenant, or on a caller.
    /// `None` for objects the app has no model of (credentials, certificates,
    /// API endpoints): no capability on those is held.
    pub async fn of(
        pool: &Database,
        auth: &AuthContext,
        capability: &str,
        scope: crate::auth::Scope,
    ) -> Result<Option<Self>, AppError> {
        use crate::auth::Scope;
        Ok(match scope {
            Scope::Platform => Some(Self::platform(
                auth,
                match capability {
                    "read" => "read_platform",
                    "rotate" => "rotate_keys",
                    "create" => "create_tenant",
                    "authz.check" => "check_access",
                    "pki.provision" | "pki.provision_automated" => "provision_pki",
                    _ => "manage_platform",
                },
            )),
            Scope::Tenant(tenant) => Some(Self::tenant(
                auth,
                tenant,
                match capability {
                    "read" => "read",
                    "policy.manage" | "role.manage" => "manage_members",
                    "authz.check" => "check_access",
                    "pki.provision" | "pki.provision_automated" => "provision_pki",
                    _ => "update",
                },
            )),
            Scope::Object(id) => {
                let action = match capability {
                    "read" => "read",
                    "delete" => "delete",
                    "revoke" | "rotate" => "manage_credentials",
                    "manage" | "write" => "update",
                    _ => return Ok(None),
                };
                Self::caller(pool, auth, id, action).await?
            }
        })
    }
}

/// May the caller read the API endpoint `id` (its definition and
/// executions), or, with `call`, execute it? An endpoint in a tenant follows
/// the tenant: reading it is reading the tenant, executing it the tenant's
/// `call_endpoints`; a platform-wide one is `read_platform` and
/// `manage_platform`. A missing endpoint is the platform's: whoever may read
/// the platform learns it is missing, anyone else is refused.
pub async fn require_endpoint(
    pool: &Database,
    auth: &AuthContext,
    id: Uuid,
    call: bool,
) -> Result<(), AppError> {
    let sql = "SELECT tenant_id FROM api_endpoints WHERE id = $1";
    let found: Option<Option<Uuid>> = match pool {
        Database::Postgres(p) => sqlx::query_scalar(sql).bind(id).fetch_optional(p).await,
        Database::Sqlite(l) => {
            sqlx::query_scalar(sql)
                .bind(id)
                .fetch_optional(&l.pool)
                .await
        }
    }
    .map_err(|e| AppError::Internal(e.into()))?;
    let check = match (found, call) {
        (Some(Some(t)), true) => Check::tenant(auth, t, "call_endpoints"),
        (Some(Some(t)), false) => Check::tenant(auth, t, "read"),
        (Some(None), true) => Check::platform(auth, "manage_platform"),
        (None, _) | (Some(None), false) => Check::platform(auth, "read_platform"),
    };
    require(pool, auth, check).await
}

/// Whether the app allows `check`. Not where the app has no rule for it.
pub async fn allowed(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
) -> Result<bool, AppError> {
    allowed_in_context(pool, auth, check, Default::default()).await
}

/// [`allowed`], with the request attributes the app declares on the action.
pub async fn allowed_in_context(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
    context: std::collections::BTreeMap<String, String>,
) -> Result<bool, AppError> {
    match answer(pool, auth, &check, context).await {
        Ok(allowed) => Ok(allowed == Some(true)),
        Err(e) => Err(AppError::Internal(anyhow::anyhow!(
            "Proton on {}: {e}",
            check.kind
        ))),
    }
}

/// Forbidden unless the app allows `check`.
pub async fn require(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
) -> Result<(), AppError> {
    match allowed(pool, auth, check).await? {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

/// Whether the app allows any of Atom's capability `checks` (see
/// [`Check::of`]). A capability on what the app has no model of is not held.
pub async fn allows_any(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, crate::auth::Scope)],
) -> Result<bool, AppError> {
    for (capability, scope) in checks {
        let Some(check) = Check::of(pool, auth, capability, *scope).await? else {
            continue;
        };
        if allowed(pool, auth, check).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Atom's app, or an internal error when it does not load.
fn project() -> Result<&'static atom_app::App, AppError> {
    atom_app::atom_project().map_err(|e| AppError::Internal(anyhow::anyhow!("{e}")))
}

/// Refused, as a bad request, unless the app has `model` and `action` on it.
pub fn known(model: &str, action: &str) -> Result<(), AppError> {
    project()?
        .target(model, action)
        .map(|_| ())
        .map_err(|e| AppError::bad_request(e.to_string()))
}

/// Lifecycle stays Atom's: whether the subject of `check`, and the tenant it
/// is about, are active.
async fn active(pool: &Database, check: &Check<'_>) -> Result<bool, AppError> {
    Ok(crate::auth::actor_is_active(pool, check.subject).await?
        && match (check.model, check.tenant) {
            ("Tenant", Some(t)) => crate::auth::tenant_is_active(pool, t).await?,
            _ => true,
        })
}

/// Who the app is asked about: the caller with its token's scopes, another
/// subject as itself. `None` for a scoped caller whose credential is unknown,
/// which is allowed nothing.
fn who(auth: &AuthContext, subject: Uuid) -> Option<atom_app::Who> {
    let token = match (subject == auth.entity_id && auth.scoped, auth.credential_id) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return None,
    };
    Some(atom_app::Who {
        caller: subject,
        token,
    })
}

/// Proton's answer to `check`: `None` where the app has no rule for it, as an
/// app of the deployment's own may not. Lifecycle stays Atom's: an inactive
/// caller, or tenant, is allowed nothing.
async fn answer(
    pool: &Database,
    auth: &AuthContext,
    check: &Check<'_>,
    context: std::collections::BTreeMap<String, String>,
) -> Result<Option<bool>, String> {
    let app = atom_app::atom_project().map_err(|e| e.to_string())?;
    if app.target(check.model, check.action).is_err() {
        return Ok(None);
    }
    if !active(pool, check).await.map_err(|e| e.to_string())? {
        return Ok(Some(false));
    }
    let Some(who) = who(auth, check.subject) else {
        return Ok(Some(false));
    };
    match app
        .check_in_context(
            pool,
            who,
            check.tenant,
            check.model,
            check.id,
            check.action,
            context,
        )
        .await
    {
        Ok(allowed) => Ok(Some(allowed)),
        Err(atom_app::ListError::UnknownCaller) => Ok(Some(false)),
        Err(e) => Err(e.to_string()),
    }
}

/// Why the app allows `check` or not: the tenant guard, and each allow and
/// deny of the rule with whether it holds, as `{allowed, steps}`. An
/// inactive subject or tenant, or an unknown caller, is a step of its own.
pub async fn explain(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
) -> Result<serde_json::Value, AppError> {
    known(check.model, check.action)?;
    let refused = |kind: &str, rule: &str| {
        serde_json::json!({
            "allowed": false,
            "steps": [{ "kind": kind, "rule": rule, "holds": false }],
        })
    };
    if !active(pool, &check).await? {
        return Ok(refused("active", "the subject and the tenant are active"));
    }
    let Some(who) = who(auth, check.subject) else {
        return Ok(refused("token", "the token's credential is known"));
    };
    match project()?
        .explain(pool, who, check.tenant, check.model, check.id, check.action)
        .await
    {
        Ok(explained) => Ok(explained),
        Err(atom_app::ListError::UnknownCaller) => {
            Ok(refused("caller", "the subject is a registered caller"))
        }
        Err(e) => Err(AppError::Internal(anyhow::anyhow!("Proton: {e}"))),
    }
}

/// The ids of the records of `model` that `subject` may do `action` on in
/// `tenant`, by id, after `after`, `limit` at most. They are found among the
/// records the subject may read; for another action each is checked.
#[allow(clippy::too_many_arguments)]
pub async fn authorized_ids(
    pool: &Database,
    auth: &AuthContext,
    subject: Uuid,
    tenant: Option<Uuid>,
    model: &str,
    action: &str,
    limit: u32,
    mut after: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    known(model, action)?;
    let probe = Check {
        kind: "list",
        subject,
        model,
        id: Uuid::nil(),
        tenant,
        action,
    };
    if !active(pool, &probe).await? {
        return Ok(Vec::new());
    }
    let Some(who) = who(auth, subject) else {
        return Ok(Vec::new());
    };
    let app = project()?;
    let page = limit.clamp(1, 1000);
    let mut ids = Vec::new();
    // A few pages of readable records at most: what one call may scan.
    for _ in 0..10 {
        let query: atom_app::ListQuery = serde_json::from_value(serde_json::json!({
            "model": model,
            "limit": page,
            "after": after.map(|id| serde_json::json!({ "id": id.to_string() })),
        }))
        .map_err(|e| AppError::Internal(e.into()))?;
        let rows = match app.list(pool, who, tenant, &query).await {
            Ok(rows) => rows,
            Err(atom_app::ListError::UnknownCaller) => return Ok(Vec::new()),
            Err(e) => return Err(AppError::Internal(anyhow::anyhow!("Proton: {e}"))),
        };
        let found = rows.len();
        for row in rows {
            let Some(id) = row
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|v| Uuid::parse_str(v).ok())
            else {
                continue;
            };
            after = Some(id);
            let allowed = action == "read"
                || app
                    .check(pool, who, tenant, model, id, action)
                    .await
                    .map_err(|e| AppError::Internal(anyhow::anyhow!("Proton: {e}")))?;
            if allowed {
                ids.push(id);
                if ids.len() == limit as usize {
                    return Ok(ids);
                }
            }
        }
        if found < page as usize {
            break;
        }
    }
    Ok(ids)
}

/// The action in Atom's app that an Atom action on a tenant or a caller is.
fn record_action(action: &str) -> Option<&'static str> {
    match action {
        "read" => Some("read"),
        "manage" => Some("update"),
        _ => None,
    }
}

/// The model of Atom's app whose records callers of `kind` are.
pub fn caller_model(kind: &str) -> Option<&'static str> {
    let app = atom_app::atom_project().ok()?;
    app.schema()
        .principal_models()
        .find(|m| m.principal.as_ref().is_some_and(|k| k.as_str() == kind))
        .map(|m| m.name.as_str())
}

/// Atom's decision `atom` on `req`, replaced by the app's when `req` is on a
/// tenant or a caller.
pub(crate) async fn decide(
    pool: &Database,
    req: &AuthzRequest,
    auth: &AuthContext,
    atom: AuthzResponse,
) -> Result<AuthzResponse, AppError> {
    let (Some(id), Some(action)) = (
        req.object_id.or(req.resource_id),
        record_action(&req.action),
    ) else {
        return Ok(atom);
    };
    if atom.details.is_some() {
        return Ok(atom);
    }
    let (kind, model, tenant) = match req.object_kind.as_deref() {
        Some("tenant") => ("tenant", "Tenant", Some(id)),
        Some("entity") => {
            let sql = "SELECT kind, tenant_id FROM entities WHERE id = $1";
            let found: Option<(String, Option<Uuid>)> = match pool {
                Database::Postgres(p) => sqlx::query_as(sql).bind(id).fetch_optional(p).await,
                Database::Sqlite(l) => sqlx::query_as(sql).bind(id).fetch_optional(&l.pool).await,
            }
            .map_err(|e| AppError::Internal(e.into()))?;
            let Some((model, tenant)) = found.and_then(|(k, t)| Some((caller_model(&k)?, t)))
            else {
                return Ok(atom);
            };
            ("entity", model, tenant)
        }
        _ => return Ok(atom),
    };
    let check = Check {
        kind,
        subject: req.subject_id,
        model,
        id,
        tenant,
        action,
    };
    Ok(match allowed(pool, auth, check).await? {
        true => AuthzResponse::allow(),
        false => AuthzResponse::deny("the app's rules allow no such action"),
    })
}

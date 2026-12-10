//! Proton decides on Atom's own objects ([`Decisions`]): deciding in
//! `proton`, the default; asked beside Atom's engine and compared in
//! `shadow`; not asked in `atom`.
//!
//! Atom's capability checks become checks in Atom's app ([`Check::of`]): on
//! the platform's one record (`create_tenant`, `manage_platform`, ...), on a
//! tenant (`read`, `update`, `manage_members`, ...), on a caller (`read`,
//! `update`, `delete`, `manage_credentials`). Lifecycle stays Atom's: an
//! inactive caller or tenant is allowed nothing. Objects the app has no model
//! of yet (resources, groups, certificates, API endpoints), and actions the
//! app declares no rule for, stay with Atom's engine.

use std::sync::atomic::{AtomicU8, Ordering};

use uuid::Uuid;

use crate::{
    auth::AuthContext,
    config::Decisions,
    db::Database,
    error::AppError,
    models::policy::{AuthzRequest, AuthzResponse},
};

static MODE: AtomicU8 = AtomicU8::new(Decisions::Proton as u8);

/// Set who decides on Atom's own objects, from `ATOM_DECISIONS`.
pub fn set_decisions(mode: Decisions) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

pub fn decisions() -> Decisions {
    match MODE.load(Ordering::Relaxed) {
        m if m == Decisions::Atom as u8 => Decisions::Atom,
        m if m == Decisions::Shadow as u8 => Decisions::Shadow,
        _ => Decisions::Proton,
    }
}

/// One check Proton is asked beside Atom's engine.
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
    /// `None` for objects the app has no model of yet (resources, groups,
    /// certificates, API endpoints): Atom's engine decides those.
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
    let actions: &[&str] = match call {
        true => &["execute", "manage"],
        false => &["read", "manage"],
    };
    let atom = match crate::authz::engine::require_any_on_object_or_platform_if_missing(
        pool,
        auth,
        "api_endpoint",
        id,
        actions,
    )
    .await
    {
        Ok(()) => true,
        Err(AppError::Forbidden) => false,
        Err(e) => return Err(e),
    };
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
    match gate(pool, auth, check, atom).await? {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

/// Proton alone decides `check`, whatever `ATOM_DECISIONS` says: for what
/// Atom's engine has no counterpart of (files). Forbidden where the app has
/// no rule for it.
pub async fn require_app(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
) -> Result<(), AppError> {
    match answer(pool, auth, &check).await {
        Ok(Some(true)) => Ok(()),
        Ok(_) => Err(AppError::Forbidden),
        Err(e) => Err(AppError::Internal(anyhow::anyhow!(
            "Proton on {}: {e}",
            check.kind
        ))),
    }
}

/// [`require`], answering whether rather than refusing.
pub async fn allows(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, crate::auth::Scope)],
    check: Check<'_>,
) -> Result<bool, AppError> {
    match require(pool, auth, checks, check).await {
        Ok(()) => Ok(true),
        Err(AppError::Forbidden) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Atom's capability gate over `checks`, passed through [`gate`] as `check`:
/// forbidden unless whoever decides allows it.
pub async fn require(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, crate::auth::Scope)],
    check: Check<'_>,
) -> Result<(), AppError> {
    let atom = match crate::auth::engine_require_any_capability(pool, auth, checks).await {
        Ok(()) => true,
        Err(AppError::Forbidden) => false,
        Err(e) => return Err(e),
    };
    match gate(pool, auth, check, atom).await? {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

/// Atom's answer `atom` to `check`, compared with Proton's in `shadow` and
/// replaced by it in `proton`.
pub async fn gate(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
    atom: bool,
) -> Result<bool, AppError> {
    let mode = decisions();
    if mode == Decisions::Atom {
        return Ok(atom);
    }
    match answer(pool, auth, &check).await {
        Ok(None) => Ok(atom),
        Ok(Some(proton)) => compare(mode, &check, atom, proton),
        Err(e) => failed(mode, &check, e, atom),
    }
}

/// Atom's answer `atom` to any of its capability `checks`, compared with
/// Proton's, or replaced by it, where Atom's app has a counterpart (see
/// [`Check::of`]): Proton allows when it allows any of them. Without a
/// counterpart for any, Atom's answer stands.
pub async fn gate_any(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, crate::auth::Scope)],
    atom: bool,
) -> Result<bool, AppError> {
    let mode = decisions();
    if mode == Decisions::Atom {
        return Ok(atom);
    }
    let mut first = None;
    let mut proton = false;
    for (capability, scope) in checks {
        let Some(check) = Check::of(pool, auth, capability, *scope).await? else {
            continue;
        };
        match answer(pool, auth, &check).await {
            Ok(None) => continue,
            Ok(Some(allowed)) => proton |= allowed,
            Err(e) => return failed(mode, &check, e, atom),
        }
        first.get_or_insert(check);
    }
    match first {
        None => Ok(atom),
        Some(check) => compare(mode, &check, atom, proton),
    }
}

/// Proton's answer to `check`: `None` where the app has no rule for it, as an
/// app of the deployment's own may not. Lifecycle stays Atom's: an inactive
/// caller, or tenant, is allowed nothing.
async fn answer(
    pool: &Database,
    auth: &AuthContext,
    check: &Check<'_>,
) -> Result<Option<bool>, String> {
    let app = atom_app::atom_project().map_err(|e| e.to_string())?;
    if app.target(check.model, check.action).is_err() {
        return Ok(None);
    }
    let active = crate::auth::actor_is_active(pool, check.subject)
        .await
        .map_err(|e| e.to_string())?
        && match (check.model, check.tenant) {
            ("Tenant", Some(t)) => crate::auth::tenant_is_active(pool, t)
                .await
                .map_err(|e| e.to_string())?,
            _ => true,
        };
    if !active {
        return Ok(Some(false));
    }
    // The caller with its token's scopes; another subject as itself.
    let token = match (
        check.subject == auth.entity_id && auth.scoped,
        auth.credential_id,
    ) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return Ok(Some(false)),
    };
    let who = atom_app::Who {
        caller: check.subject,
        token,
    };
    match app
        .check(pool, who, check.tenant, check.model, check.id, check.action)
        .await
    {
        Ok(allowed) => Ok(Some(allowed)),
        Err(atom_app::ListError::UnknownCaller) => Ok(Some(false)),
        Err(e) => Err(e.to_string()),
    }
}

/// Count how Atom's engine and Proton compare on `check`, and say who
/// decides.
fn compare(mode: Decisions, check: &Check<'_>, atom: bool, proton: bool) -> Result<bool, AppError> {
    let outcome = match (atom, proton) {
        (true, true) | (false, false) => "agree",
        (true, false) => "atom_only",
        (false, true) => "proton_only",
    };
    crate::metrics::record_engine_comparison(check.kind, outcome);
    if outcome != "agree" {
        tracing::warn!(
            target: "atom::authz::compare",
            kind = check.kind,
            subject = %check.subject,
            model = check.model,
            id = %check.id,
            action = check.action,
            atom,
            proton,
            "Atom's engine and Proton disagree"
        );
    }
    Ok(match mode {
        Decisions::Proton => proton,
        _ => atom,
    })
}

fn failed(mode: Decisions, check: &Check<'_>, error: String, atom: bool) -> Result<bool, AppError> {
    if mode == Decisions::Proton {
        return Err(AppError::Internal(anyhow::anyhow!(
            "Proton on {}: {error}",
            check.kind
        )));
    }
    tracing::warn!(target: "atom::authz::compare", kind = check.kind, %error, "Proton could not decide");
    crate::metrics::record_engine_comparison(check.kind, "error");
    Ok(atom)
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

/// Atom's decision `atom` on `req`, compared with Proton's when `req` is on
/// a tenant or a caller, and replaced by it in `proton` mode.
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
    if decisions() == Decisions::Atom || atom.details.is_some() {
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
    let allowed = gate(pool, auth, check, atom.allowed).await?;
    Ok(match (allowed == atom.allowed, allowed) {
        (true, _) => atom,
        (false, true) => AuthzResponse::allow(),
        (false, false) => AuthzResponse::deny("the app's rules allow no such action"),
    })
}

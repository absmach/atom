//! Neutron's say on Atom's own objects, beside Atom's engine, while Atom
//! moves its decisions onto Neutron ([`Decisions`]): asked and compared in
//! `shadow`, deciding in `neutron`.
//!
//! What both decide is compared: on a tenant and on a caller (a person, a
//! device...), `read`, and `manage` as Neutron's `update`; who manages a
//! tenant's members (`manage_members` on `Tenant`) and a caller's credentials
//! (`manage_credentials` on the caller). Anything else, a lifecycle denial
//! (an inactive tenant or caller), a record outside any tenant, an action the
//! app declares no rule for, and SQLite stay with Atom's engine.

use std::sync::atomic::{AtomicU8, Ordering};

use uuid::Uuid;

use crate::{
    auth::AuthContext,
    config::Decisions,
    db::{Database, DatabaseKind},
    error::AppError,
    models::policy::{AuthzRequest, AuthzResponse},
};

static MODE: AtomicU8 = AtomicU8::new(Decisions::Shadow as u8);

/// Set who decides on Atom's own objects, from `ATOM_DECISIONS`.
pub fn set_decisions(mode: Decisions) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

pub fn decisions() -> Decisions {
    match MODE.load(Ordering::Relaxed) {
        m if m == Decisions::Atom as u8 => Decisions::Atom,
        m if m == Decisions::Neutron as u8 => Decisions::Neutron,
        _ => Decisions::Shadow,
    }
}

/// One check Neutron is asked beside Atom's engine.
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
}

/// Atom's capability gate over `checks`, passed through [`gate`] as `check`:
/// forbidden unless whoever decides allows it.
pub async fn require(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, crate::auth::Scope)],
    check: Check<'_>,
) -> Result<(), AppError> {
    let atom = match crate::auth::require_any_capability(pool, auth, checks).await {
        Ok(()) => true,
        Err(AppError::Forbidden) => false,
        Err(e) => return Err(e),
    };
    match gate(pool, auth, check, atom).await? {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

/// Atom's answer `atom` to `check`, compared with Neutron's in `shadow` and
/// replaced by it in `neutron`.
pub async fn gate(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
    atom: bool,
) -> Result<bool, AppError> {
    let mode = decisions();
    if mode == Decisions::Atom || pool.kind() != DatabaseKind::Postgres || check.tenant.is_none() {
        return Ok(atom);
    }
    let app = match atom_app::atom_project() {
        Ok(app) => app,
        Err(e) => return failed(mode, &check, e.to_string(), atom),
    };
    // An app of the deployment's own may not decide this: Atom does.
    if app.target(check.model, check.action).is_err() {
        return Ok(atom);
    }
    // The caller with its token's scopes; another subject as itself.
    let token = match (
        check.subject == auth.entity_id && auth.scoped,
        auth.credential_id,
    ) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return Ok(false),
    };
    let who = atom_app::Who {
        caller: check.subject,
        token,
    };
    let neutron = match app
        .check(
            pool.as_postgres(),
            who,
            check.tenant,
            check.model,
            check.id,
            check.action,
        )
        .await
    {
        Ok(allowed) => allowed,
        Err(atom_app::ListError::UnknownCaller) => false,
        Err(e) => return failed(mode, &check, e.to_string(), atom),
    };
    let outcome = match (atom, neutron) {
        (true, true) | (false, false) => "agree",
        (true, false) => "atom_only",
        (false, true) => "neutron_only",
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
            neutron,
            "Atom's engine and Neutron disagree"
        );
    }
    Ok(match mode {
        Decisions::Neutron => neutron,
        _ => atom,
    })
}

fn failed(mode: Decisions, check: &Check<'_>, error: String, atom: bool) -> Result<bool, AppError> {
    if mode == Decisions::Neutron {
        return Err(AppError::Internal(anyhow::anyhow!(
            "Neutron on {}: {error}",
            check.kind
        )));
    }
    tracing::warn!(target: "atom::authz::compare", kind = check.kind, %error, "Neutron could not decide");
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

/// Atom's decision `atom` on `req`, compared with Neutron's when `req` is on
/// a tenant or a caller, and replaced by it in `neutron` mode.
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
    if decisions() == Decisions::Atom
        || pool.kind() != DatabaseKind::Postgres
        || atom.details.is_some()
    {
        return Ok(atom);
    }
    let (kind, model, tenant) = match req.object_kind.as_deref() {
        Some("tenant") => ("tenant", "Tenant", Some(id)),
        Some("entity") => {
            let found: Option<(String, Option<Uuid>)> =
                sqlx::query_as("SELECT kind, tenant_id FROM entities WHERE id = $1")
                    .bind(id)
                    .fetch_optional(pool.as_postgres())
                    .await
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

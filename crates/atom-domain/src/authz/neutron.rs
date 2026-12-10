//! Neutron's say on tenant objects, beside Atom's engine, while Atom moves
//! its decisions onto Neutron ([`TenantDecisions`]): asked and compared in
//! `shadow`, deciding in `neutron`.
//!
//! Only what both can decide is compared: `read`, and `manage` (how Atom's
//! tenant APIs say changing a tenant) as Neutron's `update`. Other actions on a tenant, a lifecycle denial (an
//! inactive tenant or caller) and SQLite stay with Atom's engine.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::{
    config::TenantDecisions,
    db::{Database, DatabaseKind},
    error::AppError,
    models::policy::{AuthzRequest, AuthzResponse},
};

static MODE: AtomicU8 = AtomicU8::new(TenantDecisions::Shadow as u8);

/// Set who decides on tenant objects, from `ATOM_TENANT_DECISIONS`.
pub fn set_tenant_decisions(mode: TenantDecisions) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

pub fn tenant_decisions() -> TenantDecisions {
    match MODE.load(Ordering::Relaxed) {
        m if m == TenantDecisions::Atom as u8 => TenantDecisions::Atom,
        m if m == TenantDecisions::Neutron as u8 => TenantDecisions::Neutron,
        _ => TenantDecisions::Shadow,
    }
}

/// The action on `Tenant` in Atom's app that an Atom action on a tenant is.
fn tenant_action(action: &str) -> Option<&'static str> {
    match action {
        "read" => Some("read"),
        "manage" => Some("update"),
        _ => None,
    }
}

/// Atom's decision `atom` on `req`, compared with Neutron's when `req` is on
/// a tenant, and replaced by it in `neutron` mode.
pub(crate) async fn decide(
    pool: &Database,
    req: &AuthzRequest,
    auth: &crate::auth::AuthContext,
    atom: AuthzResponse,
) -> Result<AuthzResponse, AppError> {
    let mode = tenant_decisions();
    if mode == TenantDecisions::Atom
        || req.object_kind.as_deref() != Some("tenant")
        || pool.kind() != DatabaseKind::Postgres
        || atom.details.is_some()
    {
        return Ok(atom);
    }
    let (Some(tenant), Some(action)) = (
        req.object_id.or(req.resource_id),
        tenant_action(&req.action),
    ) else {
        return Ok(atom);
    };
    // The caller with its token's scopes; another subject as itself.
    let token = match (
        req.subject_id == auth.entity_id && auth.scoped,
        auth.credential_id,
    ) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return Ok(AuthzResponse::deny("scoped token without a credential")),
    };
    let who = atom_app::Who {
        caller: req.subject_id,
        token,
    };
    let neutron = match atom_app::atom_project() {
        Ok(app) => {
            app.check(
                pool.as_postgres(),
                who,
                Some(tenant),
                "Tenant",
                tenant,
                action,
            )
            .await
        }
        Err(e) => Err(atom_app::ListError::Plan(e.to_string())),
    };
    let neutron = match neutron {
        Ok(allowed) => allowed,
        Err(atom_app::ListError::UnknownCaller) => false,
        Err(e) if mode == TenantDecisions::Shadow => {
            tracing::warn!(target: "atom::authz::compare", error = %e, "Neutron could not decide on a tenant");
            crate::metrics::record_engine_comparison("tenant", "error");
            return Ok(atom);
        }
        Err(e) => {
            return Err(AppError::Internal(anyhow::anyhow!(
                "Neutron on a tenant: {e}"
            )))
        }
    };
    let outcome = match (atom.allowed, neutron) {
        (true, true) | (false, false) => "agree",
        (true, false) => "atom_only",
        (false, true) => "neutron_only",
    };
    crate::metrics::record_engine_comparison("tenant", outcome);
    if outcome != "agree" {
        tracing::warn!(
            target: "atom::authz::compare",
            subject = %req.subject_id,
            %tenant,
            action = %req.action,
            atom = atom.allowed,
            neutron,
            "Atom's engine and Neutron disagree on a tenant"
        );
    }
    Ok(match (mode, neutron) {
        (TenantDecisions::Neutron, true) => AuthzResponse::allow(),
        (TenantDecisions::Neutron, false) => {
            AuthzResponse::deny("the app's rules allow no such action on the tenant")
        }
        _ => atom,
    })
}

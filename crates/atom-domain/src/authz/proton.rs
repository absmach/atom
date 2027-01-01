//! Proton decides on Atom's own objects.
//!
//! Atom's capability checks become checks in Atom's app ([`Check::of`]): on
//! the platform's one record (`create_tenant`, `manage_platform`, ...), on a
//! tenant (`read`, `update`, `manage_members`, ...), on a caller (`read`,
//! `update`, `delete`, `manage_credentials`). Lifecycle stays Atom's: an
//! inactive caller or tenant is allowed nothing, which Atom's app enforces in
//! the access context of every decision (`atom_app::ListError::Inactive`).
//! What the app has no model of, or no rule for, is refused.

use atom_app::atom::{member_questions, MemberChange};
use uuid::Uuid;

use crate::{
    auth::AuthContext,
    db::{on_pool, Database, DbTransaction},
    error::AppError,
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

/// The model of Atom's app whose records are Atom's tenants: the one it marks
/// `@tenant` (Magistrala's `Workspace`, Atom's default `Tenant`).
pub fn tenant_model() -> &'static str {
    atom_app::atom_project()
        .ok()
        .and_then(|app| app.tenant_model())
        .unwrap_or(atom_app::DEFAULT_TENANT_MODEL)
}

impl Check<'static> {
    /// May the caller manage `tenant`'s members and invitations?
    pub fn members(auth: &AuthContext, tenant: Uuid) -> Self {
        Self {
            kind: "membership",
            subject: auth.entity_id,
            model: tenant_model(),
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
    /// `delete`, `check_access`, `provision_pki`)?
    pub fn tenant(auth: &AuthContext, tenant: Uuid, action: &'static str) -> Self {
        Self {
            kind: "tenant",
            subject: auth.entity_id,
            model: tenant_model(),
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
        let found: Option<(String, Option<Uuid>)> = on_pool!(pool, |pool| sqlx::query_as(
            "SELECT kind, tenant_id FROM entities WHERE id = $1"
        )
        .bind(id)
        .fetch_optional(pool)
        .await)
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
    /// The check on the platform's record that Atom's capability
    /// `capability` above any tenant is.
    pub fn platform_capability(auth: &AuthContext, capability: &str) -> Self {
        Self::platform(
            auth,
            match capability {
                "read" => "read_platform",
                "rotate" => "rotate_keys",
                "create" => "create_tenant",
                "authz.check" => "check_access",
                "pki.provision" | "pki.provision_automated" => "provision_pki",
                _ => "manage_platform",
            },
        )
    }

    /// The check on `tenant` that Atom's capability `capability` in it is.
    pub fn tenant_capability(auth: &AuthContext, tenant: Uuid, capability: &str) -> Self {
        Self::tenant(
            auth,
            tenant,
            match capability {
                "read" => "read",
                "policy.manage" | "role.manage" => "manage_members",
                "authz.check" => "check_access",
                "pki.provision" | "pki.provision_automated" => "provision_pki",
                _ => "update",
            },
        )
    }

    /// The check in Atom's app that Atom's capability `capability` at
    /// `scope` is: on the platform's record, on a tenant, or on a caller.
    /// `None` for objects the app has no model of (credentials,
    /// certificates): no capability on those is held.
    pub async fn of(
        pool: &Database,
        auth: &AuthContext,
        capability: &str,
        scope: crate::auth::Scope,
    ) -> Result<Option<Self>, AppError> {
        use crate::auth::Scope;
        Ok(match scope {
            Scope::Platform => Some(Self::platform_capability(auth, capability)),
            Scope::Tenant(tenant) => Some(Self::tenant_capability(auth, tenant, capability)),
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
    decide(DecisionDb::Pool(pool), auth, check, context).await
}

/// [`allowed_in_context`] for several checks, in order and all about one
/// moment: what a subject holds in a tenant is read once.
pub async fn allowed_each(
    pool: &Database,
    auth: &AuthContext,
    checks: Vec<(Check<'_>, std::collections::BTreeMap<String, String>)>,
) -> Result<Vec<bool>, AppError> {
    let mut tx = pool.read_snapshot().await.map_err(crate::error::db_err)?;
    allowed_each_in(&mut tx, auth, checks).await
}

/// Refused unless the app lets the caller make `change` to the members of
/// `tenant`, about each of `roles`. The answer is for `tx`: one that goes on to
/// change them locks the tenant first, so that nobody's roles change between.
pub async fn require_members(
    tx: &mut DbTransaction<'_>,
    auth: &AuthContext,
    tenant: Uuid,
    change: MemberChange,
    roles: impl IntoIterator<Item = String>,
) -> Result<(), AppError> {
    let roles = roles.into_iter().collect();
    let questions = member_questions(project()?.schema(), change, &roles);
    let checks = (questions.into_iter())
        .map(|context| (Check::members(auth, tenant), context))
        .collect();
    let answers = allowed_each_in(tx, auth, checks).await?;
    match answers.into_iter().all(|allowed| allowed) {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

async fn allowed_each_in(
    tx: &mut DbTransaction<'_>,
    auth: &AuthContext,
    checks: Vec<(Check<'_>, std::collections::BTreeMap<String, String>)>,
) -> Result<Vec<bool>, AppError> {
    let start = std::time::Instant::now();
    let app = project()?;
    let mut answers = vec![false; checks.len()];
    let (mut at, mut asked) = (Vec::new(), Vec::new());
    for (n, (check, context)) in checks.into_iter().enumerate() {
        // As in `answer`: no rule for it, or an unknown credential, is a no.
        let ruled = app.target(check.model, check.action).is_ok();
        let Some(who) = who(auth, check.subject).filter(|_| ruled) else {
            continue;
        };
        at.push(n);
        asked.push(atom_app::Question {
            who,
            tenant: check.tenant,
            model: check.model,
            id: check.id,
            action: check.action,
            context,
        });
    }
    let found = app
        .check_each_in(tx, asked)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Proton on checks: {e}")))?;
    for (n, allowed) in at.into_iter().zip(found) {
        answers[n] = allowed;
    }
    let each = start.elapsed() / answers.len().max(1) as u32;
    for allowed in &answers {
        crate::metrics::record_decision(each, *allowed);
    }
    Ok(answers)
}

// Standalone decisions acquire a snapshot only after validating the target.
// A listing already has one and must never borrow another connection.
enum DecisionDb<'a, 'tx> {
    Pool(&'a Database),
    Snapshot(&'a mut DbTransaction<'tx>),
}

async fn allowed_in(
    tx: &mut DbTransaction<'_>,
    auth: &AuthContext,
    check: Check<'_>,
) -> Result<bool, AppError> {
    decide(DecisionDb::Snapshot(tx), auth, check, Default::default()).await
}

async fn decide(
    db: DecisionDb<'_, '_>,
    auth: &AuthContext,
    check: Check<'_>,
    context: std::collections::BTreeMap<String, String>,
) -> Result<bool, AppError> {
    let start = std::time::Instant::now();
    match answer(db, auth, &check, context).await {
        Ok(allowed) => {
            let allowed = allowed == Some(true);
            crate::metrics::record_decision(start.elapsed(), allowed);
            Ok(allowed)
        }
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

/// Refused, as a bad request, unless the app has `model` and `action` on it,
/// and `context` is what a client may say of its request.
pub fn askable(
    model: &str,
    action: &str,
    context: &std::collections::BTreeMap<String, String>,
) -> Result<(), AppError> {
    known(model, action)?;
    atom_app::client_context(context).map_err(|e| AppError::bad_request(e.to_string()))
}

/// Refused, as a bad request, unless a scoped token may have `action` on
/// `model`: an action of its records that is not one of Atom's own.
pub fn scopable(model: &str, action: &str) -> Result<(), AppError> {
    known(model, action)?;
    if action.contains('.') {
        return Err(AppError::bad_request(format!(
            "a scope names an action on records, not on a field: {action}"
        )));
    }
    if atom_app::atom::reserves(project()?.schema(), model, action) {
        return Err(AppError::bad_request(format!(
            "a scoped token never has {action} on {model}, which Atom checks for itself"
        )));
    }
    Ok(())
}

/// Every model and action that `read` alone, or `write` too, gives an app that
/// somebody lets in. See [`atom_app::App::grantable_actions`].
pub fn grantable_actions(change: bool) -> Result<Vec<(String, String)>, AppError> {
    Ok(project()?.grantable_actions(change))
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
/// app of the deployment's own may not. An inactive subject or tenant, or an
/// unknown caller, is allowed nothing.
async fn answer(
    db: DecisionDb<'_, '_>,
    auth: &AuthContext,
    check: &Check<'_>,
    context: std::collections::BTreeMap<String, String>,
) -> Result<Option<bool>, String> {
    debug_assert!(
        super::contract::covers(check.kind, check.action) != Some(false),
        "Atom checks {} `{}`, which its app contract does not name: add it to authz::contract",
        check.kind,
        check.action
    );
    let app = atom_app::atom_project().map_err(|e| e.to_string())?;
    if app.target(check.model, check.action).is_err() {
        return Ok(None);
    }
    let Some(who) = who(auth, check.subject) else {
        return Ok(Some(false));
    };
    let mut owned;
    let tx = match db {
        DecisionDb::Pool(pool) => {
            owned = pool.read_snapshot().await.map_err(|e| e.to_string())?;
            &mut owned
        }
        DecisionDb::Snapshot(tx) => tx,
    };
    match app
        .check_in(
            tx,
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
        Err(atom_app::ListError::UnknownCaller | atom_app::ListError::Inactive) => Ok(Some(false)),
        Err(e) => Err(e.to_string()),
    }
}

/// Why the app allows `check` or not: the tenant guard, and each allow and
/// deny of the rule with whether it holds, as `{allowed, steps}`, for a
/// request with the attributes of `context`, as in [`allowed_in_context`]. An
/// inactive subject or tenant, or an unknown caller, is a step of its own.
pub async fn explain(
    pool: &Database,
    auth: &AuthContext,
    check: Check<'_>,
    context: std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, AppError> {
    askable(check.model, check.action, &context)?;
    let refused = |kind: &str, rule: &str| {
        serde_json::json!({
            "allowed": false,
            "steps": [{ "kind": kind, "rule": rule, "holds": false }],
        })
    };
    let Some(who) = who(auth, check.subject) else {
        return Ok(refused("token", "the token's credential is known"));
    };
    match project()?
        .explain(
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
        Ok(explained) => Ok(explained),
        Err(atom_app::ListError::UnknownCaller) => {
            Ok(refused("caller", "the subject is a registered caller"))
        }
        Err(atom_app::ListError::Inactive) => {
            Ok(refused("active", "the subject and the tenant are active"))
        }
        Err(e) => Err(AppError::Internal(anyhow::anyhow!("Proton: {e}"))),
    }
}

/// The ids of the records of `model` that `subject` may do `action` on in
/// `tenant`, among those it may read: by id, after `after`, `limit` at most.
/// Fewer than `limit` are the last.
#[allow(clippy::too_many_arguments)]
pub async fn authorized_ids(
    pool: &Database,
    auth: &AuthContext,
    subject: Uuid,
    tenant: Option<Uuid>,
    model: &str,
    action: &str,
    limit: u32,
    after: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    known(model, action)?;
    let Some(who) = who(auth, subject) else {
        return Ok(Vec::new());
    };
    match project()?
        .allowed_ids(pool, who, tenant, model, action, after, limit)
        .await
    {
        Err(atom_app::ListError::UnknownCaller | atom_app::ListError::Inactive) => Ok(Vec::new()),
        ids => ids.map_err(|e| AppError::Internal(anyhow::anyhow!("Proton: {e}"))),
    }
}

/// Both directory listings gate tombstones on platform management.
/// For live rows a negative answer means apply the record-level filter.
pub(crate) async fn unrestricted_listing(
    tx: &mut DbTransaction<'_>,
    auth: &AuthContext,
    deleted: crate::models::enums::DeletedFilter,
) -> Result<bool, AppError> {
    let live = deleted == crate::models::enums::DeletedFilter::Live;
    if live && allowed_in(tx, auth, Check::platform(auth, "read_platform")).await? {
        return Ok(true);
    }
    let manage = allowed_in(tx, auth, Check::platform(auth, "manage_platform")).await?;
    if !live && !manage {
        return Err(AppError::Forbidden);
    }
    Ok(manage)
}

/// The records of each of `models` the caller may read, in each of
/// `tenants`, as one subquery another query filters by (see
/// [`atom_app::Readable`]): the database pages and counts what may be read.
pub(crate) async fn readable_in(
    tx: &mut DbTransaction<'_>,
    auth: &AuthContext,
    tenants: &[Option<Uuid>],
    models: &[&str],
) -> Result<atom_app::Readable, AppError> {
    // A scoped token whose credential is unknown reads nothing.
    let (who, tenants) = match who(auth, auth.entity_id) {
        Some(who) => (who, tenants),
        None => (
            atom_app::Who {
                caller: auth.entity_id,
                token: None,
            },
            &[][..],
        ),
    };
    project()?
        .readable_in(tx, who, tenants, models)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Proton: {e}")))
}

/// The tenants the caller is an active member of whose `action` the app
/// allows it, in one query: some callers are in thousands.
pub async fn member_tenants_allowing(
    pool: &Database,
    auth: &AuthContext,
    action: &'static str,
) -> Result<Vec<Uuid>, AppError> {
    let mut tx = crate::auth::listing_snapshot(pool, auth).await?;
    // A scoped token whose credential is unknown may do nothing.
    let Some(who) = who(auth, auth.entity_id) else {
        return Ok(Vec::new());
    };
    let tenants = crate::tenants::repo::active_member_tenant_ids_in(&mut tx, auth.entity_id)
        .await?
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    project()?
        .tenants_allowing(&mut tx, who, &tenants, tenant_model(), action)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Proton: {e}")))
}

/// The models of Atom's app whose records are callers.
pub fn caller_models() -> Vec<&'static str> {
    atom_app::atom_project()
        .map(|app| {
            app.schema()
                .principal_models()
                .map(|m| m.name.as_str())
                .collect()
        })
        .unwrap_or_default()
}

/// The model of Atom's app whose records callers of `kind` are.
pub fn caller_model(kind: &str) -> Option<&'static str> {
    let app = atom_app::atom_project().ok()?;
    app.schema()
        .principal_models()
        .find(|m| m.principal.as_ref().is_some_and(|k| k.as_str() == kind))
        .map(|m| m.name.as_str())
}

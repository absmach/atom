use async_graphql::{Context, ErrorExtensions, Object, Result, ID};
use uuid::Uuid;

use crate::{
    audit,
    auth::{has_capability_in_scope, AuthContext, Scope},
    error::AppError,
    identity::{repo, service},
    models::enums::{AuditOutcome, CredentialKind},
    state::AppState,
};

use crate::models::session::SignupRequest;

use super::types::{
    parse_id, parse_optional_id, LoginInput, LoginResponse, RefreshTokenInput, Session,
    SignupInput, SignupResponse, TokenPairResponse,
};

#[derive(Default)]
pub struct AuthQuery;

#[Object]
impl AuthQuery {
    async fn health(&self, ctx: &Context<'_>) -> Result<&'static str> {
        let _state = ctx.data::<AppState>()?;
        Ok("ok")
    }

    async fn session(&self, ctx: &Context<'_>, id: ID) -> Result<Session> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let session = repo::get_session(state.pool(), parse_id(id, "id")?)
            .await
            .map_err(gql_error)?;
        if session.entity_id != auth.entity_id {
            let entity = repo::get_entity(state.pool(), session.entity_id)
                .await
                .map_err(gql_error)?;
            require_read_access(state.pool(), &auth, entity.tenant_id, session.entity_id).await?;
        }
        Ok(session.into())
    }
}

#[derive(Default)]
pub struct AuthMutation;

#[Object]
impl AuthMutation {
    async fn login(&self, ctx: &Context<'_>, input: LoginInput) -> Result<LoginResponse> {
        let credential_kind = parse_login_credential_kind(&input.kind)?;

        let state = ctx.data::<AppState>()?;
        let keys = state.keys.read().await;
        let response = service::login_credential_with_tenant(
            state.pool(),
            &state.config,
            &keys.primary,
            service::CredentialLoginRequest {
                identifier: &input.identifier,
                secret: &input.secret,
                tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
                tenant_alias: input.tenant_alias.as_deref(),
                kind: credential_kind,
            },
        )
        .await
        .map_err(gql_error)?;

        Ok(response.into())
    }

    async fn signup(&self, ctx: &Context<'_>, input: SignupInput) -> Result<SignupResponse> {
        let state = ctx.data::<AppState>()?;
        if !state.config.self_registration_enabled {
            // Matches the REST signup handler's AppError::Forbidden exactly —
            // same operation, same code, across both transports.
            return Err(gql_error(AppError::Forbidden));
        }
        let response = service::signup_human(
            state.pool(),
            &state.config,
            SignupRequest {
                name: input.name,
                email: input.email,
                password: input.password,
                attributes: input.attributes.0,
            },
        )
        .await
        .map_err(gql_error)?;
        Ok(response.into())
    }

    async fn logout(&self, ctx: &Context<'_>) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;

        let event = audit::AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: auth.tenant_id,
            target_kind: Some("entity"),
            target_id: Some(auth.entity_id),
            event: "auth.logout",
            outcome: AuditOutcome::Allow,
            details: serde_json::json!({}),
        };

        match auth.session_id {
            Some(session_id) => {
                // The barrier must span the revoke *and* its commit, not just
                // the revoke: releasing it before `commit_with_audit`'s
                // internal `tx.commit()` lets a concurrent reader load the
                // still-uncommitted (pre-revoke) row from Postgres and
                // repopulate the cache with it, right after the barrier
                // that was supposed to block exactly that — see
                // `src/cache/mod.rs`.
                crate::cache::invalidate::guarded_mutation(
                    state.cache.as_deref(),
                    crate::cache::CacheCategory::Session,
                    std::slice::from_ref(&crate::cache::keys::session(session_id)),
                    || async {
                        let mut tx = state.begin().await.map_err(crate::error::db_err)?;
                        repo::revoke_session_in_tx(&mut tx, session_id).await?;
                        audit::commit_with_audit(
                            state.pool(),
                            tx,
                            state.config.events.enabled(),
                            &event,
                        )
                        .await
                    },
                )
                .await
                .map_err(gql_error)?;
            }
            None => {
                let tx = state
                    .begin()
                    .await
                    .map_err(|e| gql_error(crate::error::db_err(e)))?;
                audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &event)
                    .await
                    .map_err(gql_error)?;
            }
        }

        Ok(true)
    }

    /// Exchange a refresh token for a new access JWT + rotated refresh token.
    /// Deliberately skips `require_auth`: the client sends no Authorization
    /// header, so `graphql_handler`'s wrapper would otherwise reject an
    /// expired JWT before this resolver ever runs (see `src/graphql/mod.rs`).
    async fn refresh_token(
        &self,
        ctx: &Context<'_>,
        input: RefreshTokenInput,
    ) -> Result<TokenPairResponse> {
        let state = ctx.data::<AppState>()?;
        if !state.config.refresh_tokens.enabled {
            return Err(gql_error(AppError::unauthorized("invalid refresh token")));
        }
        let signer = {
            let keys = state.keys.read().await;
            crate::auth::JwtSigner::from_key(&keys.primary).map_err(gql_error)?
        };

        // Cache-barrier orchestration lives inside `exchange_refresh_token`
        // itself: whether a barrier is needed at all depends on which branch
        // the locked read takes (only replay-detection revokes the session),
        // which isn't known until partway through that transaction.
        let response = service::exchange_refresh_token(
            state.pool(),
            &state.config,
            &signer,
            state.cache.as_deref(),
            &input.refresh_token,
        )
        .await
        .map_err(gql_error)?;

        Ok(response.into())
    }

    #[graphql(
        deprecation = "Use refreshToken instead. This mutation still requires a valid \
        (non-expired) access JWT and will be removed in a future breaking release."
    )]
    async fn refresh_session(&self, ctx: &Context<'_>) -> Result<LoginResponse> {
        let auth = require_auth(ctx)?;
        let session_id = auth.session_id.ok_or_else(|| {
            gql_error(AppError::unauthorized(
                "session refresh requires a session token",
            ))
        })?;
        let state = ctx.data::<AppState>()?;
        // Derive the signer under the read guard and release it immediately:
        // cloning `LoadedKey` to escape the guard would put a copy of the raw
        // PKCS8 private-key PEM on the heap for every refresh, dropped without
        // zeroization. Holding the guard across the mutation instead would
        // block key rotation for the length of a DB transaction.
        let signer = {
            let keys = state.keys.read().await;
            crate::auth::JwtSigner::from_key(&keys.primary).map_err(gql_error)?
        };

        // Extends `expires_at` in place for the same session_id; without
        // invalidating, a stale cached (shorter) expiry could cause a
        // spurious "session expired" false-deny until the entry's own TTL
        // catches up — not a security issue, but worth fixing.
        crate::cache::invalidate::guarded_mutation(
            state.cache.as_deref(),
            crate::cache::CacheCategory::Session,
            std::slice::from_ref(&crate::cache::keys::session(session_id)),
            || {
                service::refresh_session(
                    state.pool(),
                    &state.config,
                    &signer,
                    auth.entity_id,
                    session_id,
                )
            },
        )
        .await
        .map(Into::into)
        .map_err(gql_error)
    }
}

fn parse_login_credential_kind(value: &str) -> Result<CredentialKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "password" => Ok(CredentialKind::Password),
        "shared_key" => Ok(CredentialKind::SharedKey),
        other => Err(async_graphql::Error::new(format!(
            "unsupported credential kind: {other}"
        ))),
    }
}

/// The one GraphQL adapter over `AppError` (issue #101): every resolver
/// failure across the codebase goes through this, so `code`/`retryable`/
/// `retryAfterSeconds` land on every one of them without touching each of
/// the ~240 call sites individually. `requestId` is *not* set here — this
/// function has no access to it — it is stamped centrally afterward, on
/// every error in the response, by `graphql::attach_error_metadata`.
/// Derives its public shape from `AppError::public_contract`, the single
/// exhaustive mapping — do not hand-roll message/code rules here again.
pub(crate) fn gql_error(err: AppError) -> async_graphql::Error {
    let contract = err.public_contract();
    async_graphql::Error::new(contract.message).extend_with(|_, e| {
        e.set("code", contract.code.as_str());
        e.set("retryable", contract.retryable);
        if let Some(retry_after_secs) = contract.retry_after_secs {
            e.set("retryAfterSeconds", retry_after_secs);
        }
    })
}

pub(crate) fn require_auth(ctx: &Context<'_>) -> Result<AuthContext> {
    ctx.data::<AuthContext>()
        .cloned()
        .map_err(|_| gql_error(AppError::unauthorized("missing authentication")))
}

pub(crate) fn scope_for_tenant(tenant_id: Option<Uuid>) -> Scope {
    match tenant_id {
        Some(tenant_id) => Scope::Tenant(tenant_id),
        None => Scope::Platform,
    }
}

pub(crate) async fn require_any_capability(
    pool: &crate::db::Database,
    auth: &AuthContext,
    checks: &[(&str, Scope)],
) -> Result<()> {
    // Delegate to the single core gate. A previous sequential-OR copy here
    // evaluated each scope independently and returned on the first allow, so an
    // exact-object deny was bypassed by a later tenant-wide allow. The core gate
    // evaluates all scopes of an action together (cross-scope deny-override) and
    // enforces tenant boundaries and fail-closed conditions.
    crate::auth::require_any_capability(pool, auth, checks)
        .await
        .map_err(gql_error)
}

// Thin GraphQL adapters over the single core gate (map AppError → GraphQL error).
// Keeping the logic in crate::auth avoids a divergent second copy.

pub(crate) async fn require_list_access(
    pool: &crate::db::Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<()> {
    crate::auth::require_list_access(pool, auth, tenant_id)
        .await
        .map_err(gql_error)
}

pub(crate) async fn require_read_access(
    pool: &crate::db::Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
    object_id: Uuid,
) -> Result<()> {
    crate::auth::require_read_access(pool, auth, tenant_id, object_id)
        .await
        .map_err(gql_error)
}

pub(crate) async fn require_role_read(
    pool: &crate::db::Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<()> {
    crate::auth::require_role_read(pool, auth, tenant_id)
        .await
        .map_err(gql_error)
}

pub(crate) async fn require_policy_read(
    pool: &crate::db::Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<()> {
    crate::auth::require_policy_read(pool, auth, tenant_id)
        .await
        .map_err(gql_error)
}

pub(crate) async fn require_explain_access(
    pool: &crate::db::Database,
    auth: &AuthContext,
) -> Result<()> {
    crate::auth::require_explain_access(pool, auth)
        .await
        .map_err(gql_error)
}

/// GraphQL-facing wrapper over [`AuthContext::reject_scoped_credential_management`]:
/// a scoped access token can never mint or rewrite credentials (self-escalation).
pub(crate) fn deny_scoped_token(auth: &AuthContext) -> Result<()> {
    auth.reject_scoped_credential_management()
        .map_err(gql_error)
}

pub(crate) async fn require_credential_management(
    state: &AppState,
    auth: &AuthContext,
    target_entity_id: Uuid,
) -> Result<Option<Uuid>> {
    deny_scoped_token(auth)?;
    let target = repo::get_entity(state.pool(), target_entity_id)
        .await
        .map_err(gql_error)?;
    if auth.entity_id == target_entity_id {
        return Ok(target.tenant_id);
    }
    let atom = has_capability_in_scope(
        state.pool(),
        auth,
        "manage",
        Scope::Object(target_entity_id),
    )
    .await
    .map_err(gql_error)?
        || has_capability_in_scope(
            state.pool(),
            auth,
            "manage",
            scope_for_tenant(target.tenant_id),
        )
        .await
        .map_err(gql_error)?;
    // Compared with, or decided by, the app's `manage_credentials` rules.
    let kind =
        serde_json::to_value(&target.kind).map_err(|e| gql_error(AppError::Internal(e.into())))?;
    let allowed = match kind.as_str().and_then(crate::authz::neutron::caller_model) {
        None => atom,
        Some(model) => {
            let check = crate::authz::neutron::Check {
                kind: "credential",
                subject: auth.entity_id,
                model,
                id: target_entity_id,
                tenant: target.tenant_id,
                action: "manage_credentials",
            };
            crate::authz::neutron::gate(state.pool(), auth, check, atom)
                .await
                .map_err(gql_error)?
        }
    };
    if !allowed {
        return Err(gql_error(AppError::Forbidden));
    }
    Ok(target.tenant_id)
}

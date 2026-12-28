//! A superadmin reads as a user for a few minutes, to see what they see.
//!
//! The token is a session of the user's own that names the superadmin too, as
//! `act`. It is asked about in full on every request, never from the cache,
//! and signs nobody in by itself: [`auth`](crate::auth) refuses it unless the
//! request is served within [`reading`] or [`ending`], which only the HTTP
//! layer's list of what may be read enters. So an entry point that knows
//! nothing of this refuses the token.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    audit::{self, AuditEvent},
    auth::{self, AuthContext, JwtSigner},
    db::{on_pool, on_tx, Database},
    error::{db_err, AppError},
    identity::repo,
    models::enums::AuditOutcome,
    platform_roles::SUPERADMIN,
    state::AppState,
};

/// How long a viewing lasts at most. Nothing makes it longer.
const MINUTES: i64 = 15;
/// The longest reason, in characters.
const REASON: usize = 500;

tokio::task_local! {
    /// Who the request being served reads as.
    static VIEWED: AuthContext;
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub entity_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Viewing {
    pub token: String,
    pub entity_id: Uuid,
    pub viewer_id: Uuid,
    pub session_id: Uuid,
    pub expires_at: DateTime<Utc>,
}

/// One time somebody read as the caller.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Past {
    pub viewer_id: Uuid,
    pub viewer_name: String,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct Live {
    tenant_id: Option<Uuid>,
    expires_at: DateTime<Utc>,
    viewer_expires_at: DateTime<Utc>,
}

/// The person `id` when they are active, with whether they are a superadmin.
async fn person(db: &Database, id: Uuid) -> Result<Option<(Option<Uuid>, bool)>, AppError> {
    on_pool!(db, |pool| sqlx::query_as(
        "SELECT e.tenant_id, EXISTS (SELECT 1 FROM platform_roles r
                                     WHERE r.principal_id = e.id AND r.role = $2)
         FROM entities e LEFT JOIN tenants t ON t.id = e.tenant_id
         WHERE e.id = $1 AND e.kind = 'human' AND e.status = 'active' AND e.deleted_at IS NULL
           AND (t.id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))",
    )
    .bind(id)
    .bind(SUPERADMIN)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)
}

/// Refuses who may not view as others: only a superadmin who is signed in
/// may, never an access token of theirs, a service or an agent. The app's
/// rules have no say.
async fn admit(state: &AppState, auth: &AuthContext) -> Result<Uuid, AppError> {
    let session = auth.require_session()?;
    if auth.viewer.is_some() {
        return Err(AppError::Forbidden);
    }
    match person(state.pool(), auth.entity_id).await? {
        Some((_, true)) => Ok(session),
        _ => Err(AppError::Forbidden),
    }
}

/// Whether the caller may view as others here, for the console to offer it.
pub async fn offered(state: &AppState, auth: &AuthContext) -> Result<bool, AppError> {
    if !state.config.view_as_enabled {
        return Ok(false);
    }
    match admit(state, auth).await {
        Ok(_) => Ok(true),
        Err(AppError::Forbidden) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Start to read as someone.
pub async fn start(state: &AppState, auth: &AuthContext, ask: Ask) -> Result<Viewing, AppError> {
    let viewer_session = admit(state, auth).await?;
    if !state.config.view_as_enabled {
        return Err(AppError::not_found(
            "viewing as a user is off: ATOM_VIEW_AS_ENABLED=true turns it on",
        ));
    }
    let reason = ask.reason.trim();
    if reason.is_empty() || reason.chars().count() > REASON {
        return Err(AppError::bad_request(format!(
            "say why, in {REASON} characters at most"
        )));
    }
    let tenant = match person(state.pool(), ask.entity_id).await? {
        Some((tenant, false)) => tenant,
        Some((_, true)) => {
            return Err(AppError::Denied(
                "nobody can be viewed as a superadmin".into(),
            ))
        }
        None => return Err(AppError::not_found("no such active person")),
    };
    let expires_at = Utc::now() + Duration::minutes(MINUTES);
    let session_id = Uuid::new_v4();
    let signer = JwtSigner::from_key(&state.keys.read().await.primary)?;
    let token = auth::encode_viewing_jwt(
        ask.entity_id,
        auth.entity_id,
        session_id,
        tenant,
        &signer,
        (MINUTES * 60) as u64,
        &state.config,
    )?;
    let mut tx = state.begin().await.map_err(db_err)?;
    repo::insert_session(&mut tx, session_id, ask.entity_id, expires_at).await?;
    on_tx!(&mut tx, |conn| sqlx::query(
        "INSERT INTO viewings (session_id, entity_id, viewer_id, viewer_session_id, reason)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(session_id)
    .bind(ask.entity_id)
    .bind(auth.entity_id)
    .bind(viewer_session)
    .bind(reason)
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    let event = AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: tenant,
        target_kind: Some("entity"),
        target_id: Some(ask.entity_id),
        event: "view_as.start",
        outcome: AuditOutcome::Allow,
        details: json!({ "reason": reason, "session_id": session_id }),
    };
    let events = state.config.events.enabled();
    audit::commit_with_audit(state.pool(), tx, events, &event).await?;
    Ok(Viewing {
        token,
        entity_id: ask.entity_id,
        viewer_id: auth.entity_id,
        session_id,
        expires_at,
    })
}

/// When, by whom and why the caller was viewed as: the latest 50.
pub async fn mine(state: &AppState, auth: &AuthContext) -> Result<Vec<Past>, AppError> {
    auth.require_session()?;
    on_pool!(state.pool(), |pool| sqlx::query_as(
        "SELECT v.viewer_id, e.name AS viewer_name, v.reason, v.created_at
         FROM viewings v JOIN entities e ON e.id = v.viewer_id
         WHERE v.entity_id = $1 ORDER BY v.created_at DESC LIMIT 50",
    )
    .bind(auth.entity_id)
    .fetch_all(pool)
    .await)
    .map_err(db_err)
}

/// The name of `id`, whom the app's rules may not let the caller read.
pub async fn name(state: &AppState, id: Uuid) -> Result<String, AppError> {
    on_pool!(state.pool(), |pool| sqlx::query_scalar(
        "SELECT name FROM entities WHERE id = $1"
    )
    .bind(id)
    .fetch_one(pool)
    .await)
    .map_err(db_err)
}

/// Whom `token`, a viewing's, reads as, when all of it holds this moment: the
/// viewing, the superadmin's own session, their role, and the user.
pub async fn authenticate(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    let ended = || AppError::unauthorized("the viewing has ended");
    let claims = auth::viewing_claims(state, token).await?;
    let id = |text: &str| Uuid::parse_str(text).map_err(|_| ended());
    let viewer = id(&claims.act.as_ref().ok_or_else(ended)?.sub)?;
    let (entity_id, session_id) = (id(&claims.sub)?, id(&claims.sid)?);
    if !state.config.view_as_enabled {
        return Err(ended());
    }
    let live: Option<Live> = on_pool!(state.pool(), |pool| sqlx::query_as(
        "SELECT e.tenant_id, s.expires_at, vs.expires_at AS viewer_expires_at
         FROM viewings v
         JOIN sessions s ON s.id = v.session_id AND s.entity_id = v.entity_id
         JOIN sessions vs ON vs.id = v.viewer_session_id AND vs.entity_id = v.viewer_id
         JOIN entities e ON e.id = v.entity_id
         JOIN entities a ON a.id = v.viewer_id
         LEFT JOIN tenants t ON t.id = e.tenant_id
         WHERE v.session_id = $1 AND v.entity_id = $2 AND v.viewer_id = $3
           AND s.revoked_at IS NULL AND vs.revoked_at IS NULL
           AND e.status = 'active' AND e.deleted_at IS NULL
           AND a.status = 'active' AND a.deleted_at IS NULL
           AND (t.id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))
           AND EXISTS (SELECT 1 FROM platform_roles r
                       WHERE r.principal_id = v.viewer_id AND r.role = $4)
           AND NOT EXISTS (SELECT 1 FROM platform_roles r
                           WHERE r.principal_id = v.entity_id AND r.role = $4)",
    )
    .bind(session_id)
    .bind(entity_id)
    .bind(viewer)
    .bind(SUPERADMIN)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)?;
    let live = live.ok_or_else(ended)?;
    let now = Utc::now();
    if live.expires_at < now || live.viewer_expires_at < now {
        return Err(ended());
    }
    Ok(AuthContext {
        entity_id,
        tenant_id: live.tenant_id,
        session_id: Some(session_id),
        viewer: Some(viewer),
        cache: state.cache.clone(),
        ..Default::default()
    })
}

/// The caller of the request being served, when it is a viewing.
pub(crate) fn current() -> Option<AuthContext> {
    VIEWED.try_with(Clone::clone).ok()
}

/// Serves a read as `auth`, over connections that cannot write. `None` when
/// Atom has none.
pub async fn reading<F: std::future::Future>(
    state: &AppState,
    auth: AuthContext,
    work: F,
) -> Option<F::Output> {
    state.reading_only(VIEWED.scope(auth, work)).await
}

/// Serves the request that ends the viewing `auth`.
pub async fn ending<F: std::future::Future>(auth: AuthContext, work: F) -> F::Output {
    VIEWED.scope(auth, work).await
}

/// End the viewing the caller reads through.
pub async fn end(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    let (Some(viewer), Some(session)) = (auth.viewer, auth.session_id) else {
        return Err(AppError::Forbidden);
    };
    let mut tx = state.begin().await.map_err(db_err)?;
    repo::revoke_session_in_tx(&mut tx, session).await?;
    let event = AuditEvent {
        actor_entity_id: Some(viewer),
        tenant_id: auth.tenant_id,
        target_kind: Some("entity"),
        target_id: Some(auth.entity_id),
        event: "view_as.end",
        outcome: AuditOutcome::Allow,
        details: json!({ "session_id": session }),
    };
    let events = state.config.events.enabled();
    audit::commit_with_audit(state.pool(), tx, events, &event).await
}

/// Records a request made while viewing, before it is served: both people,
/// and whether it was one that only reads.
pub async fn record(state: &AppState, auth: &AuthContext, method: &str, path: &str, allowed: bool) {
    let event = AuditEvent {
        actor_entity_id: auth.viewer,
        tenant_id: auth.tenant_id,
        target_kind: Some("entity"),
        target_id: Some(auth.entity_id),
        event: "view_as.request",
        outcome: match allowed {
            true => AuditOutcome::Allow,
            false => AuditOutcome::Deny,
        },
        details: json!({ "method": method, "path": path, "session_id": auth.session_id }),
    };
    audit::write(state.pool(), state.config.events.enabled(), event).await;
}

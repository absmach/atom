mod storage;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use rand::{rngs::OsRng, RngCore};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    auth::AuthContext,
    authz::repo as grants,
    cache::{keys, CacheCategory, CacheLease},
    config::RateLimitPolicyConfig,
    db::DbTransaction,
    error::{db_err, AppError},
    rate_limit::RateLimitCategory,
    state::AppState,
};

const TERMINAL_GROUP: Uuid = Uuid::from_u128(0x0ddc8c22_fbc6_4732_9e35_cc529460fd18);

#[derive(sqlx::FromRow)]
struct DeviceRecord {
    id: Uuid,
    tenant_id: Uuid,
    status: String,
    attributes: String,
}

#[derive(Clone, sqlx::FromRow)]
struct Owner {
    device_id: Uuid,
    owner_user_id: Uuid,
    channel_id: Uuid,
    device_policy_id: Option<Uuid>,
    channel_policy_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct Share {
    id: Uuid,
    device_id: Uuid,
    shared_by: Uuid,
    recipient_user_id: Uuid,
    status: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct DeviceView {
    id: Uuid,
    name: String,
    external_id: Option<String>,
    status: String,
    workspace_id: Uuid,
    channel_id: Uuid,
    access: String,
    shared_by: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ShareView {
    id: Uuid,
    device_id: Uuid,
    device_name: String,
    shared_by: String,
    recipient: Option<String>,
    status: String,
    access_level: String,
    direction: String,
}

#[derive(Serialize)]
pub(crate) struct Dashboard {
    devices: Vec<DeviceView>,
    shares: Vec<ShareView>,
}

#[derive(Deserialize)]
pub(crate) struct ClaimRequest {
    code: String,
}

#[derive(Deserialize)]
pub(crate) struct InviteRequest {
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Decision {
    Accept,
    Revoke,
}

#[derive(Serialize)]
pub(crate) struct ReleaseResult {
    binding_code: String,
}

fn unavailable_code() -> AppError {
    AppError::bad_request("binding_code_unavailable")
}

fn unavailable_device() -> AppError {
    AppError::not_found("device_unavailable")
}

fn unavailable_share() -> AppError {
    AppError::not_found("share_unavailable")
}

fn normalize_code(input: &str) -> Result<String, AppError> {
    let input = input.trim();
    if input.len() > 95
        || input
            .split('-')
            .any(|group| group.is_empty() || !group.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err(unavailable_code());
    }
    let code = input.replace('-', "").to_ascii_uppercase();
    if !(12..=64).contains(&code.len()) {
        return Err(unavailable_code());
    }
    Ok(code)
}

fn new_code() -> String {
    let mut bytes = [0u8; 12];
    OsRng.fill_bytes(&mut bytes);
    bytes
        .chunks_exact(2)
        .map(hex::encode_upper)
        .collect::<Vec<_>>()
        .join("-")
}

async fn lock_device(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<DeviceRecord, AppError> {
    let tenant = storage::device_tenant(tx, id)
        .await?
        .ok_or_else(unavailable_device)?;
    crate::tenants::repo::lock_optional_active_tenant(tx, Some(tenant)).await?;
    storage::lock_device(tx, id, tenant)
        .await?
        .ok_or_else(unavailable_device)
}

async fn active_channel(
    tx: &mut DbTransaction<'_>,
    device: &DeviceRecord,
) -> Result<Uuid, AppError> {
    let attrs: serde_json::Value =
        serde_json::from_str(&device.attributes).map_err(|err| AppError::Internal(err.into()))?;
    if device.status != "active" || attrs["preregistration_activated"] != true {
        return Err(AppError::conflict("device_not_activated"));
    }
    let channel = attrs["preregistration_links"]["channelId"]
        .as_str()
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(unavailable_device)?;
    if !storage::valid_channel(tx, channel, device.tenant_id, &device.id.to_string()).await? {
        return Err(unavailable_device());
    }
    Ok(channel)
}

async fn grant_read(
    tx: &mut DbTransaction<'_>,
    state: &AppState,
    actor: Uuid,
    user: Uuid,
    device: &DeviceRecord,
    channel: Uuid,
) -> Result<[Uuid; 2], AppError> {
    grants::lock_live_entity_subject_in_tx(tx, Some(device.tenant_id), user).await?;
    storage::ensure_tenant_membership(tx, device.tenant_id, user).await?;
    let mut result = [Uuid::nil(); 2];
    for (i, (kind, object_type, id, action)) in [
        ("entity", "entity:device", device.id, "read"),
        ("resource", "resource:channel", channel, "subscribe"),
    ]
    .into_iter()
    .enumerate()
    {
        let action_id = storage::action(tx, action).await?;
        result[i] = grants::grant_terminal_device_access_in_tx(
            tx,
            state.config.events.enabled(),
            actor,
            user,
            device.tenant_id,
            kind,
            object_type,
            id,
            action_id,
        )
        .await?;
    }
    Ok(result)
}

async fn barrier(
    state: &AppState,
    subjects: impl IntoIterator<Item = Uuid>,
) -> Result<Option<CacheLease>, AppError> {
    let Some(cache) = state.cache.as_deref() else {
        return Ok(None);
    };
    let mut keys: Vec<_> = subjects.into_iter().map(keys::grants).collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.is_empty() {
        return Ok(None);
    }
    cache.begin(CacheCategory::Grants, &keys).await.map(Some)
}

async fn finish<T>(
    state: &AppState,
    tx: DbTransaction<'_>,
    lease: Option<CacheLease>,
    result: Result<T, AppError>,
) -> Result<T, AppError> {
    let outcome = match result {
        Ok(value) => tx.commit().await.map_err(db_err).map(|()| value),
        Err(err) => tx.rollback().await.map_err(db_err).and(Err(err)),
    };
    if let (Some(cache), Some(lease)) = (state.cache.as_deref(), lease) {
        cache.end(lease).await;
    }
    outcome
}

async fn remove_policies(
    tx: &mut DbTransaction<'_>,
    events: bool,
    actor: Option<Uuid>,
    ids: impl IntoIterator<Item = Uuid>,
) -> Result<(), AppError> {
    for id in ids {
        match grants::delete_direct_policy_in_tx(tx, events, actor, id).await {
            Ok(_) | Err(AppError::NotFound(_)) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

async fn revoke_share(
    tx: &mut DbTransaction<'_>,
    events: bool,
    actor: Option<Uuid>,
    share: Uuid,
) -> Result<(), AppError> {
    let ids = storage::share_policies(tx, share).await?;
    remove_policies(tx, events, actor, ids).await?;
    storage::change_share(tx, share, "revoked").await
}

async fn remove_owner(
    tx: &mut DbTransaction<'_>,
    events: bool,
    actor: Option<Uuid>,
    owner: Owner,
    shares: Vec<Share>,
) -> Result<(), AppError> {
    for share in shares {
        revoke_share(tx, events, actor, share.id).await?;
    }
    remove_policies(
        tx,
        events,
        actor,
        [owner.device_policy_id, owner.channel_policy_id]
            .into_iter()
            .flatten(),
    )
    .await?;
    storage::remove_owner(tx, owner.device_id).await
}

pub(crate) async fn lock_and_collect_deletion_grants(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Vec<String>, AppError> {
    let mut users = Vec::new();
    for owner in storage::owners_for_entity(tx, entity_id).await? {
        users.push(owner.owner_user_id);
        users.extend(
            storage::live_device_shares(tx, owner.device_id)
                .await?
                .into_iter()
                .map(|share| share.recipient_user_id),
        );
    }
    if !storage::incoming_for_entity(tx, entity_id)
        .await?
        .is_empty()
    {
        users.push(entity_id);
    }
    users.sort_unstable();
    users.dedup();
    Ok(users.into_iter().map(keys::grants).collect())
}

pub(crate) async fn revoke_for_deleted_entity(
    tx: &mut DbTransaction<'_>,
    events: bool,
    actor: Option<Uuid>,
    entity_id: Uuid,
) -> Result<(), AppError> {
    for owner in storage::owners_for_entity(tx, entity_id).await? {
        let shares = storage::live_device_shares(tx, owner.device_id).await?;
        remove_owner(tx, events, actor, owner, shares).await?;
    }
    for share in storage::incoming_for_entity(tx, entity_id).await? {
        revoke_share(tx, events, actor, share.id).await?;
    }
    Ok(())
}

pub(crate) async fn dashboard(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Json<Dashboard>, AppError> {
    super::service::terminal_session(state.pool(), &auth).await?;
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    let devices = storage::devices(&mut tx, auth.entity_id).await?;
    let shares = storage::shares(&mut tx, auth.entity_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(Dashboard { devices, shares }))
}

pub(crate) async fn claim(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<ClaimRequest>,
) -> Result<StatusCode, AppError> {
    super::service::terminal_session(state.pool(), &auth).await?;
    state
        .rate_limiter
        .check(
            RateLimitCategory::AuthRoutes,
            format!("terminal-claim:{}", auth.entity_id),
            RateLimitPolicyConfig {
                max_requests: 10,
                window_secs: 60,
            },
        )
        .map_err(|seconds| AppError::rate_limited("rate_limited", seconds))?;
    let normalized = normalize_code(&input.code)?;
    let digest = digest(&SHA256, normalized.as_bytes());
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    let id = storage::binding_device(&mut tx, digest.as_ref())
        .await?
        .ok_or_else(unavailable_code)?;
    let device = lock_device(&mut tx, id).await?;
    let channel = active_channel(&mut tx, &device).await?;
    let lease = barrier(&state, [auth.entity_id]).await?;
    let outcome = async {
        if !storage::consume_code(&mut tx, id, digest.as_ref()).await?
            || storage::owner(&mut tx, id).await?.is_some()
        {
            return Err(unavailable_code());
        }
        let policies = grant_read(
            &mut tx,
            &state,
            auth.entity_id,
            auth.entity_id,
            &device,
            channel,
        )
        .await?;
        storage::create_owner(&mut tx, id, auth.entity_id, channel, policies).await?;
        Ok(StatusCode::CREATED)
    }
    .await;
    finish(&state, tx, lease, outcome).await
}

pub(crate) async fn invite(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(input): Json<InviteRequest>,
) -> Result<StatusCode, AppError> {
    super::service::terminal_session(state.pool(), &auth).await?;
    let email = input.email.trim().to_lowercase();
    if email.is_empty() || email.len() > 254 {
        return Err(AppError::bad_request("recipient_unavailable"));
    }
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    let device = lock_device(&mut tx, id).await?;
    let owner = storage::owner(&mut tx, id)
        .await?
        .filter(|o| o.owner_user_id == auth.entity_id)
        .ok_or_else(unavailable_device)?;
    if active_channel(&mut tx, &device).await? != owner.channel_id {
        return Err(unavailable_device());
    }
    let recipient = storage::recipient(&mut tx, &email)
        .await?
        .filter(|id| *id != auth.entity_id)
        .ok_or_else(|| AppError::bad_request("recipient_unavailable"))?;
    if !storage::create_share(&mut tx, Uuid::new_v4(), id, auth.entity_id, recipient).await? {
        return Err(AppError::conflict("share_exists"));
    }
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::CREATED)
}

pub(crate) async fn decide(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(decision): Json<Decision>,
) -> Result<StatusCode, AppError> {
    super::service::terminal_session(state.pool(), &auth).await?;
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    let original = storage::share(&mut tx, id)
        .await?
        .ok_or_else(unavailable_share)?;
    let device = lock_device(&mut tx, original.device_id).await?;
    let share = storage::share(&mut tx, id)
        .await?
        .ok_or_else(unavailable_share)?;
    let owner = storage::owner(&mut tx, device.id)
        .await?
        .filter(|o| o.owner_user_id == share.shared_by)
        .ok_or_else(unavailable_share)?;
    let accept = matches!(decision, Decision::Accept);
    let actor = auth.entity_id;
    if actor != share.recipient_user_id && (accept || actor != owner.owner_user_id) {
        return Err(unavailable_share());
    }
    if (accept && share.status == "active") || (!accept && share.status == "revoked") {
        return Ok(StatusCode::NO_CONTENT);
    }
    if accept && share.status != "pending" {
        return Err(unavailable_share());
    }
    let lease = barrier(&state, [share.recipient_user_id]).await?;
    let outcome = async {
        if accept {
            let channel = active_channel(&mut tx, &device).await?;
            if channel != owner.channel_id {
                return Err(unavailable_share());
            }
            for policy in grant_read(&mut tx, &state, actor, actor, &device, channel).await? {
                storage::attach_policy(&mut tx, id, policy).await?;
            }
            storage::change_share(&mut tx, id, "active").await?;
        } else {
            revoke_share(&mut tx, state.config.events.enabled(), Some(actor), id).await?;
        }
        Ok(StatusCode::NO_CONTENT)
    }
    .await;
    finish(&state, tx, lease, outcome).await
}

pub(crate) async fn release(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<Json<ReleaseResult>, AppError> {
    super::service::terminal_session(state.pool(), &auth).await?;
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    lock_device(&mut tx, id).await?;
    let owner = storage::owner(&mut tx, id)
        .await?
        .filter(|o| o.owner_user_id == auth.entity_id)
        .ok_or_else(unavailable_device)?;
    let shares = storage::live_device_shares(&mut tx, id).await?;
    let affected =
        std::iter::once(auth.entity_id).chain(shares.iter().map(|s| s.recipient_user_id));
    let lease = barrier(&state, affected).await?;
    let outcome = async {
        remove_owner(
            &mut tx,
            state.config.events.enabled(),
            Some(auth.entity_id),
            owner,
            shares,
        )
        .await?;
        let code = new_code();
        let normalized = normalize_code(&code)?;
        storage::create_code(&mut tx, id, digest(&SHA256, normalized.as_bytes()).as_ref()).await?;
        Ok(Json(ReleaseResult { binding_code: code }))
    }
    .await;
    finish(&state, tx, lease, outcome).await
}

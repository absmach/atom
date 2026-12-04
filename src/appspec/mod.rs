//! Declarative `AppSpec v1` engine: schema export, compatibility validation,
//! zero-side-effect `plan_appspec`, and idempotent revision-checked `apply_appspec`.

pub mod compat;
pub mod model;
mod repo;

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::{require_any_capability, scope_for_tenant, AuthContext, Scope},
    config::Config,
    db::{Database, DbTransaction},
    error::{db_err, AppError},
    models::{
        enums::{EntityStatus, SubjectKind},
        policy::{CreatePermissionBlock, CreateRoleAssignment},
    },
    state::AppState,
};

pub use compat::{validate_spec, SUPPORTED_CAPABILITIES};
pub use model::*;

/// Generates the structural JSON Schema for `AppSpec v1`
/// (`api/v1/appspec.schema.json`).
pub fn v1_json_schema() -> anyhow::Result<Value> {
    Ok(serde_json::to_value(schemars::schema_for!(AppSpecV1))?)
}

/// Reports the capabilities and runtime feature flags supported by this Atom instance.
pub fn capabilities(config: &Config) -> AtomCapabilities {
    AtomCapabilities {
        schema_version: APPSPEC_SCHEMA_VERSION,
        kernel_version: KERNEL_VERSION.to_string(),
        object_coordination_version: OBJECT_COORDINATION_VERSION,
        supported_capabilities: SUPPORTED_CAPABILITIES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        configured_oidc_providers: config
            .oidc_providers
            .iter()
            .map(|p| p.name.clone())
            .collect(),
        smtp_configured: config.smtp.is_some(),
        file_storage_enabled: config.storage.enabled(),
        events_enabled: config.events.enabled(),
    }
}

/// Reads the current persisted `AppSpec` state for a tenant or app ID.
pub async fn get_appspec(
    state: &AppState,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
    app_id: Option<Uuid>,
) -> Result<Option<AppSpecState>, AppError> {
    auth.require_builder_bearer()?;

    if let (Some(auth_tid), Some(req_tid)) = (auth.tenant_id, tenant_id) {
        if auth_tid != req_tid {
            return Err(AppError::Forbidden);
        }
    }

    if tenant_id.is_some() || auth.tenant_id.is_some() {
        let effective_tenant = tenant_id.or(auth.tenant_id);
        let scope = scope_for_tenant(effective_tenant);
        require_any_capability(
            state.pool(),
            auth,
            &[("appspec.read", scope.clone()), ("manage", scope)],
        )
        .await?;

        return match app_id {
            Some(aid) => {
                let found = repo::get_appspec_by_app_id(state.pool(), aid).await?;
                if let Some(ref row) = found {
                    if row.tenant_id != effective_tenant {
                        return Err(AppError::Forbidden);
                    }
                }
                Ok(found)
            }
            None => repo::get_appspec_by_tenant(state.pool(), effective_tenant).await,
        };
    }

    if let Some(aid) = app_id {
        let found = repo::get_appspec_by_app_id(state.pool(), aid).await?;
        let check_scope = scope_for_tenant(found.as_ref().and_then(|s| s.tenant_id));
        require_any_capability(
            state.pool(),
            auth,
            &[
                ("appspec.read", check_scope.clone()),
                ("manage", check_scope),
            ],
        )
        .await?;
        return Ok(found);
    }

    require_any_capability(
        state.pool(),
        auth,
        &[
            ("appspec.read", Scope::Platform),
            ("manage", Scope::Platform),
        ],
    )
    .await?;
    repo::get_appspec_by_tenant(state.pool(), None).await
}

/// Strict zero-side-effect dry-run planner.
///
/// Validates authority, schema compatibility, guardrails, and live resource
/// conformance inside a transaction that is unconditionally rolled back before
/// returning, leaving zero DB, audit, or outbox side effects.
pub async fn plan_appspec(
    state: &AppState,
    auth: &AuthContext,
    input: PlanAppSpecInput,
) -> Result<AppSpecPlan, AppError> {
    auth.require_builder_bearer()?;

    let spec = compat::parse_spec(&input.spec)?;
    let tenant_id = spec.app.tenant_id;
    if auth
        .tenant_id
        .is_some_and(|auth_tid| Some(auth_tid) != tenant_id)
    {
        return Err(AppError::Forbidden);
    }

    let scope = scope_for_tenant(tenant_id);
    require_any_capability(
        state.pool(),
        auth,
        &[("appspec.plan", scope.clone()), ("manage", scope)],
    )
    .await?;

    let spec_sha256 = sha256_canonical(&input.spec)?;
    let mut tx = state.pool().begin().await.map_err(db_err)?;
    let outcome = execute_plan_in_tx(
        &mut tx,
        &state.config,
        &spec,
        &spec_sha256,
        input.expected_revision,
        input.allow_destructive,
        Some(auth.entity_id),
    )
    .await;
    let rollback_res = tx.rollback().await;
    let (plan, _) = outcome?;
    rollback_res.map_err(db_err)?;
    Ok(plan)
}

/// Idempotent, revision-checked declarative apply for `AppSpec v1`.
pub async fn apply_appspec(
    state: &AppState,
    auth: &AuthContext,
    input: ApplyAppSpecInput,
) -> Result<AppSpecApplyResult, AppError> {
    auth.require_builder_bearer()?;

    let spec = compat::parse_spec(&input.spec)?;
    let tenant_id = spec.app.tenant_id;
    if auth
        .tenant_id
        .is_some_and(|auth_tid| Some(auth_tid) != tenant_id)
    {
        return Err(AppError::Forbidden);
    }

    let scope = scope_for_tenant(tenant_id);
    require_any_capability(
        state.pool(),
        auth,
        &[("appspec.apply", scope.clone()), ("manage", scope)],
    )
    .await?;

    let spec_sha256 = sha256_canonical(&input.spec)?;
    let request_sha256 = sha256_canonical(&json!({
        "spec": &input.spec,
        "expected_revision": input.expected_revision,
        "allow_destructive": input.allow_destructive,
    }))?;

    if let Some(receipt) =
        repo::find_receipt(state.pool(), auth.entity_id, input.request_id).await?
    {
        return replay_or_conflict(receipt, &request_sha256);
    }

    let mut tx = state.pool().begin().await.map_err(db_err)?;
    repo::lock_key(
        &mut tx,
        &format!("appspec_req:{}:{}", auth.entity_id, input.request_id),
    )
    .await?;

    if let Some(receipt) =
        repo::find_receipt_in_tx(&mut tx, auth.entity_id, input.request_id).await?
    {
        let res = replay_or_conflict(receipt, &request_sha256);
        let _ = tx.rollback().await;
        return res;
    }

    if let Err(err) = crate::tenants::repo::lock_optional_active_tenant(&mut tx, tenant_id).await {
        let _ = tx.rollback().await;
        return Err(err);
    }
    if let Err(err) = repo::lock_key(&mut tx, &format!("appspec:{}", spec.app.id)).await {
        let _ = tx.rollback().await;
        return Err(err);
    }

    let leases = if let Some(cache) = state.cache.as_deref() {
        let grants_keys = match collect_grants_cache_keys_in_tx(&mut tx, &spec, tenant_id).await {
            Ok(keys) => keys,
            Err(err) => {
                let _ = tx.rollback().await;
                return Err(err);
            }
        };
        match crate::cache::invalidate::begin_all(
            cache,
            &[(crate::cache::CacheCategory::Grants, &grants_keys)],
        )
        .await
        {
            Ok(leases) => leases,
            Err(err) => {
                let _ = tx.rollback().await;
                return Err(err);
            }
        }
    } else {
        Vec::new()
    };

    let apply_outcome = apply_inner_in_tx(
        &mut tx,
        &state.config,
        auth.entity_id,
        &spec,
        &input,
        &spec_sha256,
        &request_sha256,
    )
    .await;

    let result = match apply_outcome {
        Ok(result) => result,
        Err(err) => {
            let _ = tx.rollback().await;
            if let Some(cache) = state.cache.as_deref() {
                crate::cache::invalidate::end_all(cache, leases).await;
            }
            return Err(err);
        }
    };

    let event = crate::audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id,
        target_kind: tenant_id.map(|_| "tenant"),
        target_id: tenant_id.or(Some(spec.app.id)),
        event: "appspec.apply",
        outcome: crate::models::enums::AuditOutcome::Allow,
        details: json!({
            "app_id": spec.app.id,
            "app_key": spec.app.key,
            "environment": spec.app.environment.as_str(),
            "revision": result.revision,
            "request_id": input.request_id,
            "spec_sha256": result.spec_sha256,
            "creates": result.plan.creates,
            "updates": result.plan.updates,
            "noops": result.plan.noops,
            "removes": result.plan.removes,
        }),
    };

    let commit_res =
        crate::audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &event)
            .await;

    if let Some(cache) = state.cache.as_deref() {
        crate::cache::invalidate::end_all(cache, leases).await;
    }

    commit_res?;
    Ok(result)
}

async fn apply_inner_in_tx(
    tx: &mut DbTransaction<'_>,
    config: &Config,
    actor_id: Uuid,
    spec: &AppSpecV1,
    input: &ApplyAppSpecInput,
    spec_sha256: &str,
    request_sha256: &str,
) -> Result<AppSpecApplyResult, AppError> {
    let tenant_id = spec.app.tenant_id;

    let existing_by_app = repo::get_appspec_by_app_id_in_tx(tx, spec.app.id).await?;
    let existing_by_tenant = repo::get_appspec_by_tenant_in_tx(tx, tenant_id).await?;

    if let Some(ref by_app) = existing_by_app {
        if by_app.tenant_id != tenant_id {
            return Err(AppError::conflict(
                "APPSPEC_TENANT_MISMATCH: app_id is bound to a different tenant",
            ));
        }
        if by_app.app_key != spec.app.key {
            return Err(AppError::conflict(format!(
                "APPSPEC_KEY_CONFLICT: app_id is bound to app_key '{}' and cannot change to '{}'",
                by_app.app_key, spec.app.key
            )));
        }
    }
    if let Some(ref by_tenant) = existing_by_tenant {
        if by_tenant.app_id != spec.app.id {
            return Err(AppError::conflict(format!(
                "APPSPEC_TENANT_CONFLICT: tenant already has a different bound app_id {}",
                by_tenant.app_id
            )));
        }
    }

    let current_revision = existing_by_app
        .as_ref()
        .map(|s| s.current_revision)
        .unwrap_or(0);
    if let Some(expected) = input.expected_revision {
        if expected != current_revision {
            return Err(AppError::conflict("REVISION_CONFLICT"));
        }
    }

    let (plan, manifest) = execute_plan_in_tx(
        tx,
        config,
        spec,
        spec_sha256,
        input.expected_revision,
        input.allow_destructive,
        Some(actor_id),
    )
    .await?;

    if !plan.compatible {
        let reasons = plan
            .items
            .iter()
            .filter(|item| item.action == PlanAction::BlockedIncompatible)
            .take(5)
            .map(|item| match &item.reason {
                Some(reason) => format!("{}: {}", item.summary, reason),
                None => item.summary.clone(),
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(AppError::conflict(format!(
            "APPSPEC_INCOMPATIBLE: {reasons}"
        )));
    }

    let manifest_json = serde_json::to_value(&manifest)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize manifest: {e}")))?;
    let persisted = repo::upsert_appspec_in_tx(
        tx,
        repo::UpsertAppSpecParams {
            app_id: spec.app.id,
            tenant_id,
            app_key: &spec.app.key,
            environment: spec.app.environment.as_str(),
            current_revision: plan.target_revision,
            current_spec: &input.spec,
            spec_sha256,
            managed_objects: &manifest_json,
            actor_id: Some(actor_id),
        },
    )
    .await?;

    if plan.target_revision > current_revision {
        let plan_summary = json!({
            "creates": plan.creates,
            "updates": plan.updates,
            "noops": plan.noops,
            "removes": plan.removes,
        });
        repo::insert_appspec_revision_in_tx(
            tx,
            Uuid::new_v4(),
            spec.app.id,
            plan.target_revision,
            input.request_id,
            &input.spec,
            spec_sha256,
            &plan_summary,
            Some(actor_id),
        )
        .await?;
    }

    let result = AppSpecApplyResult {
        app_id: spec.app.id,
        app_key: spec.app.key.clone(),
        tenant_id,
        environment: spec.app.environment.as_str().to_string(),
        revision: plan.target_revision,
        request_id: input.request_id,
        idempotent_replay: false,
        spec_sha256: spec_sha256.to_string(),
        plan,
        applied_at: persisted.updated_at,
    };
    let response_json = serde_json::to_value(&result)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize apply result: {e}")))?;

    repo::record_receipt_in_tx(
        tx,
        actor_id,
        input.request_id,
        spec.app.id,
        request_sha256,
        &response_json,
    )
    .await?;

    Ok(result)
}

fn replay_or_conflict(
    receipt: repo::AppSpecReceiptRow,
    request_sha256: &str,
) -> Result<AppSpecApplyResult, AppError> {
    if receipt.request_sha256 != request_sha256 {
        return Err(AppError::conflict("IDEMPOTENCY_CONFLICT"));
    }
    let mut result =
        serde_json::from_value::<AppSpecApplyResult>(receipt.response).map_err(|e| {
            AppError::Internal(anyhow::anyhow!("stored appspec receipt is invalid: {e}"))
        })?;
    result.idempotent_replay = true;
    Ok(result)
}

#[doc(hidden)]
pub async fn collect_grants_cache_keys_for_spec(
    pool: &Database,
    raw_spec: &Value,
) -> Result<Vec<String>, AppError> {
    let spec = compat::parse_spec(raw_spec)?;
    let mut tx = pool.begin().await.map_err(db_err)?;
    let res = collect_grants_cache_keys_in_tx(&mut tx, &spec, spec.app.tenant_id).await;
    let _ = tx.rollback().await;
    res
}

async fn collect_grants_cache_keys_in_tx(
    tx: &mut DbTransaction<'_>,
    spec: &AppSpecV1,
    tenant_id: Option<Uuid>,
) -> Result<Vec<String>, AppError> {
    let prev_manifest = repo::get_appspec_by_app_id_in_tx(tx, spec.app.id)
        .await?
        .filter(|e| e.tenant_id == tenant_id)
        .map(|e| e.managed_objects)
        .unwrap_or_default();

    let desired_group_ids: HashSet<Uuid> = spec
        .object_groups
        .iter()
        .map(|g| g.resolved_id(tenant_id))
        .collect();
    let desired_block_ids: HashSet<Uuid> = spec
        .permission_blocks
        .iter()
        .map(|b| b.resolved_id(tenant_id))
        .collect();
    let desired_role_ids: HashSet<Uuid> = spec
        .roles
        .iter()
        .map(|r| r.resolved_id(tenant_id))
        .collect();
    let desired_assignment_ids: HashSet<Uuid> = spec
        .role_assignments
        .iter()
        .map(|ra| ra.resolved_id(tenant_id))
        .collect();
    let desired_endpoint_ids: HashSet<Uuid> = spec
        .api_endpoints
        .iter()
        .map(|ep| ep.resolved_id(tenant_id))
        .collect();

    let removed_endpoint_ids: Vec<Uuid> = prev_manifest
        .api_endpoint_ids
        .iter()
        .copied()
        .filter(|id| !desired_endpoint_ids.contains(id))
        .collect();
    let removed_role_ids: Vec<Uuid> = prev_manifest
        .role_ids
        .iter()
        .copied()
        .filter(|id| !desired_role_ids.contains(id))
        .collect();
    let removed_group_ids: Vec<Uuid> = prev_manifest
        .object_group_ids
        .iter()
        .copied()
        .filter(|id| !desired_group_ids.contains(id))
        .collect();
    let removed_block_ids: Vec<Uuid> = prev_manifest
        .permission_block_ids
        .iter()
        .copied()
        .filter(|id| !desired_block_ids.contains(id))
        .collect();
    let removed_assignment_ids: Vec<Uuid> = prev_manifest
        .role_assignment_ids
        .iter()
        .copied()
        .filter(|id| !desired_assignment_ids.contains(id))
        .collect();

    let closure = expand_deletion_closure_in_tx(
        tx,
        DeletionSeeds {
            endpoint_ids: removed_endpoint_ids,
            role_ids: removed_role_ids,
            group_ids: removed_group_ids,
            block_ids: removed_block_ids,
            assignment_ids: removed_assignment_ids,
        },
    )
    .await?;

    let mut affected_block_ids = prev_manifest.permission_block_ids.clone();
    affected_block_ids.extend(desired_block_ids.iter().copied());
    affected_block_ids.extend(closure.block_ids);
    affected_block_ids.sort_unstable();
    affected_block_ids.dedup();

    let mut affected_role_ids = prev_manifest.role_ids.clone();
    affected_role_ids.extend(desired_role_ids.iter().copied());
    affected_role_ids.sort_unstable();
    affected_role_ids.dedup();

    let mut affected_assignment_ids = prev_manifest.role_assignment_ids.clone();
    affected_assignment_ids.extend(desired_assignment_ids.iter().copied());
    affected_assignment_ids.extend(closure.assignment_ids);
    affected_assignment_ids.sort_unstable();
    affected_assignment_ids.dedup();

    let mut entity_ids = repo::collect_tenant_entity_ids_in_tx(tx, tenant_id).await?;
    let mut group_ids = Vec::new();
    for ra in &spec.role_assignments {
        match ra.subject_kind {
            crate::models::enums::SubjectKind::Entity => entity_ids.push(ra.subject_id),
            crate::models::enums::SubjectKind::Group => group_ids.push(ra.subject_id),
        }
    }
    for subject in repo::collect_grant_subjects_in_tx(
        tx,
        &affected_block_ids,
        &affected_role_ids,
        &affected_assignment_ids,
    )
    .await?
    {
        match subject.subject_kind {
            crate::models::enums::SubjectKind::Entity => entity_ids.push(subject.subject_id),
            crate::models::enums::SubjectKind::Group => group_ids.push(subject.subject_id),
        }
    }
    group_ids.sort_unstable();
    group_ids.dedup();
    if !group_ids.is_empty() {
        entity_ids.extend(repo::collect_group_member_entity_ids_in_tx(tx, &group_ids).await?);
    }
    entity_ids.sort_unstable();
    entity_ids.dedup();
    Ok(entity_ids
        .into_iter()
        .map(crate::cache::keys::grants)
        .collect())
}

#[derive(Debug, Default)]
struct DeletionSeeds {
    endpoint_ids: Vec<Uuid>,
    role_ids: Vec<Uuid>,
    group_ids: Vec<Uuid>,
    block_ids: Vec<Uuid>,
    assignment_ids: Vec<Uuid>,
}

#[derive(Debug, Default)]
struct DeletionClosure {
    block_ids: HashSet<Uuid>,
    assignment_ids: HashSet<Uuid>,
    direct_policy_ids: HashSet<Uuid>,
}

async fn expand_deletion_closure_in_tx(
    tx: &mut DbTransaction<'_>,
    seeds: DeletionSeeds,
) -> Result<DeletionClosure, AppError> {
    let mut closure = DeletionClosure::default();
    let mut seen_target_ids = HashSet::new();
    let mut frontier_target_ids = Vec::new();
    let mut frontier_subject_ids = Vec::new();
    let mut frontier_role_ids = seeds.role_ids;
    let mut frontier_group_ids = seeds.group_ids;
    let mut frontier_block_ids = Vec::new();

    for id in seeds.endpoint_ids {
        if seen_target_ids.insert(id) {
            frontier_target_ids.push(id);
        }
        frontier_subject_ids.push(id);
    }
    for &id in &frontier_role_ids {
        if seen_target_ids.insert(id) {
            frontier_target_ids.push(id);
        }
        frontier_subject_ids.push(id);
    }
    for &id in &frontier_group_ids {
        if seen_target_ids.insert(id) {
            frontier_target_ids.push(id);
        }
        frontier_subject_ids.push(id);
    }
    for id in seeds.block_ids {
        if closure.block_ids.insert(id) {
            frontier_block_ids.push(id);
        }
    }
    for id in seeds.assignment_ids {
        closure.assignment_ids.insert(id);
        if seen_target_ids.insert(id) {
            frontier_target_ids.push(id);
        }
    }

    frontier_target_ids.sort_unstable();
    frontier_target_ids.dedup();
    frontier_subject_ids.sort_unstable();
    frontier_subject_ids.dedup();
    frontier_role_ids.sort_unstable();
    frontier_role_ids.dedup();
    frontier_group_ids.sort_unstable();
    frontier_group_ids.dedup();
    frontier_block_ids.sort_unstable();
    frontier_block_ids.dedup();

    while !frontier_target_ids.is_empty()
        || !frontier_group_ids.is_empty()
        || !frontier_role_ids.is_empty()
        || !frontier_subject_ids.is_empty()
        || !frontier_block_ids.is_empty()
    {
        if !frontier_target_ids.is_empty() || !frontier_group_ids.is_empty() {
            for bid in repo::collect_cascade_permission_blocks_in_tx(
                tx,
                &frontier_target_ids,
                &frontier_group_ids,
            )
            .await?
            {
                if closure.block_ids.insert(bid) {
                    frontier_block_ids.push(bid);
                }
            }
        }

        let mut next_target_ids = Vec::new();
        if !frontier_role_ids.is_empty() || !frontier_subject_ids.is_empty() {
            for raid in repo::collect_cascade_role_assignments_in_tx(
                tx,
                &frontier_role_ids,
                &frontier_subject_ids,
            )
            .await?
            {
                if closure.assignment_ids.insert(raid) && seen_target_ids.insert(raid) {
                    next_target_ids.push(raid);
                }
            }
        }

        frontier_block_ids.sort_unstable();
        frontier_block_ids.dedup();
        if !frontier_block_ids.is_empty() || !frontier_subject_ids.is_empty() {
            for dpid in repo::collect_cascade_direct_policies_in_tx(
                tx,
                &frontier_block_ids,
                &frontier_subject_ids,
            )
            .await?
            {
                if closure.direct_policy_ids.insert(dpid) && seen_target_ids.insert(dpid) {
                    next_target_ids.push(dpid);
                }
            }
        }

        next_target_ids.sort_unstable();
        next_target_ids.dedup();
        frontier_target_ids = next_target_ids;
        frontier_block_ids.clear();
        frontier_group_ids.clear();
        frontier_role_ids.clear();
        frontier_subject_ids.clear();
    }

    Ok(closure)
}

#[allow(clippy::too_many_arguments)]
fn push_transitive_cascade_blocked(
    items: &mut Vec<PlanDiffItem>,
    resource_kind: &str,
    key: &str,
    target_id: Uuid,
    closure: &DeletionClosure,
    desired_retained_block_ids: &HashSet<Uuid>,
    desired_assignment_ids: &HashSet<Uuid>,
    exclude_assignment_id: Option<Uuid>,
) -> bool {
    let mut conflicting_block_ids: Vec<Uuid> = closure
        .block_ids
        .iter()
        .copied()
        .filter(|bid| desired_retained_block_ids.contains(bid))
        .collect();
    conflicting_block_ids.sort_unstable();

    let mut conflicting_assignment_ids: Vec<Uuid> = closure
        .assignment_ids
        .iter()
        .copied()
        .filter(|raid| {
            Some(*raid) != exclude_assignment_id && desired_assignment_ids.contains(raid)
        })
        .collect();
    conflicting_assignment_ids.sort_unstable();

    if conflicting_block_ids.is_empty() && conflicting_assignment_ids.is_empty() {
        return false;
    }

    let mut sample_ids: Vec<Uuid> = conflicting_block_ids
        .iter()
        .chain(conflicting_assignment_ids.iter())
        .copied()
        .collect();
    let total_conflicts = sample_ids.len() as i64;
    sample_ids.truncate(5);

    let mut targets_desc = Vec::new();
    if !conflicting_block_ids.is_empty() {
        let list = conflicting_block_ids
            .iter()
            .take(3)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        targets_desc.push(format!("retained permission_block(s) [{list}]"));
    }
    if !conflicting_assignment_ids.is_empty() {
        let list = conflicting_assignment_ids
            .iter()
            .take(3)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        targets_desc.push(format!("retained role_assignment(s) [{list}]"));
    }
    let targets_joined = targets_desc.join(" and ");

    let mut item = blocked_item(
        resource_kind,
        key,
        Some(target_id),
        None,
        format!(
            "cannot remove {resource_kind} '{key}': policy deletion cascade would delete {targets_joined}"
        ),
        format!(
            "removing {resource_kind} '{key}' would transitively delete {targets_joined} via policy deletion cascades"
        ),
    );
    item.affected_count = Some(total_conflicts);
    item.sample_ids = sample_ids;
    items.push(item);
    true
}

fn sha256_canonical(value: &Value) -> Result<String, AppError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("canonical JSON error: {e}")))?;
    Ok(sha256_hex(&bytes))
}

fn diff_item(
    action: PlanAction,
    resource_kind: &str,
    key: impl Into<String>,
    target_id: Option<Uuid>,
    path: Option<String>,
    summary: impl Into<String>,
) -> PlanDiffItem {
    PlanDiffItem {
        action,
        resource_kind: resource_kind.to_string(),
        key: key.into(),
        target_id,
        path,
        summary: summary.into(),
        reason: None,
        affected_count: None,
        sample_ids: Vec::new(),
    }
}

fn blocked_item(
    resource_kind: &str,
    key: impl Into<String>,
    target_id: Option<Uuid>,
    path: Option<String>,
    summary: impl Into<String>,
    reason: impl Into<String>,
) -> PlanDiffItem {
    PlanDiffItem {
        action: PlanAction::BlockedIncompatible,
        resource_kind: resource_kind.to_string(),
        key: key.into(),
        target_id,
        path,
        summary: summary.into(),
        reason: Some(reason.into()),
        affected_count: None,
        sample_ids: Vec::new(),
    }
}

fn is_protected_managed_by(managed_by: Option<&str>) -> bool {
    matches!(managed_by, Some("config") | Some("system:tenant-admin"))
}

fn has_blocked_path_prefix(items: &[PlanDiffItem], prefix: &str) -> bool {
    items.iter().any(|item| {
        item.action == PlanAction::BlockedIncompatible
            && item
                .path
                .as_deref()
                .is_some_and(|p| p == prefix || p.starts_with(prefix))
    })
}

async fn check_protected_table_id(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    expected_table: &str,
    resource_kind: &str,
    key: &str,
    path: String,
    items: &mut Vec<PlanDiffItem>,
) -> Result<bool, AppError> {
    if let Some(identity) = crate::protected_objects::lookup_on_connection(tx, id).await? {
        if identity.source_table != expected_table {
            items.push(blocked_item(
                resource_kind,
                key,
                Some(id),
                Some(path),
                format!(
                    "{resource_kind} id {id} collides with existing {}",
                    identity.object_kind
                ),
                format!(
                    "UUID {id} is already registered in '{}' as '{}'",
                    identity.source_table, identity.object_kind
                ),
            ));
            return Ok(false);
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
async fn execute_plan_in_tx(
    tx: &mut DbTransaction<'_>,
    config: &Config,
    spec: &AppSpecV1,
    spec_sha256: &str,
    expected_revision: Option<i64>,
    allow_destructive: bool,
    actor_id: Option<Uuid>,
) -> Result<(AppSpecPlan, ManagedObjectsManifest), AppError> {
    let tenant_id = spec.app.tenant_id;
    let mut items = compat::validate_spec(spec, config);

    if let Some(tid) = tenant_id {
        if !repo::tenant_exists_and_active_in_tx(tx, tid).await? {
            items.push(blocked_item(
                "appspec",
                &spec.app.key,
                Some(tid),
                Some("$.app.tenant_id".to_string()),
                format!("target tenant {tid} not found or inactive"),
                "app.tenant_id must reference an existing active tenant",
            ));
        }
    }

    let existing_by_app = repo::get_appspec_by_app_id_in_tx(tx, spec.app.id).await?;
    let existing_by_tenant = repo::get_appspec_by_tenant_in_tx(tx, tenant_id).await?;

    if let Some(ref by_app) = existing_by_app {
        if by_app.tenant_id != tenant_id {
            items.push(blocked_item(
                "appspec",
                &spec.app.key,
                Some(spec.app.id),
                Some("$.app.tenant_id".to_string()),
                "app_id is bound to a different tenant",
                format!(
                    "app_id {} belongs to tenant {:?}, spec declares {:?}",
                    spec.app.id, by_app.tenant_id, tenant_id
                ),
            ));
        }
        if by_app.app_key != spec.app.key {
            items.push(blocked_item(
                "appspec",
                &spec.app.key,
                Some(spec.app.id),
                Some("$.app.key".to_string()),
                "app_id is bound to a different app_key",
                format!(
                    "app_id {} is bound to '{}', cannot change to '{}'",
                    spec.app.id, by_app.app_key, spec.app.key
                ),
            ));
        }
    }
    if let Some(ref by_tenant) = existing_by_tenant {
        if by_tenant.app_id != spec.app.id {
            items.push(blocked_item(
                "appspec",
                &spec.app.key,
                Some(spec.app.id),
                Some("$.app.id".to_string()),
                "tenant is already bound to a different app_id",
                format!(
                    "tenant {:?} already owns app_id {}",
                    tenant_id, by_tenant.app_id
                ),
            ));
        }
    }

    let existing = existing_by_app.filter(|e| e.tenant_id == tenant_id);
    let current_revision = existing.as_ref().map(|e| e.current_revision).unwrap_or(0);
    let revision_matches = expected_revision.is_none_or(|exp| exp == current_revision);
    if !revision_matches {
        items.push(blocked_item(
            "appspec",
            &spec.app.key,
            Some(spec.app.id),
            Some("expected_revision".to_string()),
            format!(
                "revision conflict: expected {:?}, current is {current_revision}",
                expected_revision
            ),
            "REVISION_CONFLICT",
        ));
    }

    let prev_manifest = existing
        .as_ref()
        .map(|e| e.managed_objects.clone())
        .unwrap_or_default();
    let mut new_manifest = ManagedObjectsManifest::default();

    let desired_profile_ids: HashSet<Uuid> = spec
        .collections
        .iter()
        .map(|c| c.resolved_profile_id(tenant_id))
        .collect();
    let desired_group_ids: HashSet<Uuid> = spec
        .object_groups
        .iter()
        .map(|g| g.resolved_id(tenant_id))
        .collect();
    let desired_block_ids: HashSet<Uuid> = spec
        .permission_blocks
        .iter()
        .map(|b| b.resolved_id(tenant_id))
        .collect();
    let desired_role_ids: HashSet<Uuid> = spec
        .roles
        .iter()
        .map(|r| r.resolved_id(tenant_id))
        .collect();
    let desired_assignment_ids: HashSet<Uuid> = spec
        .role_assignments
        .iter()
        .map(|ra| ra.resolved_id(tenant_id))
        .collect();
    let desired_rule_ids: HashSet<Uuid> = spec
        .action_assignment_rules
        .iter()
        .map(|r| r.resolved_id(tenant_id))
        .collect();
    let desired_endpoint_ids: HashSet<Uuid> = spec
        .api_endpoints
        .iter()
        .map(|ep| ep.resolved_id(tenant_id))
        .collect();

    // Acquire enforced-profile exclusive advisory locks in deterministic
    // sorted `(tenant_id, kind)` order BEFORE any `profiles ... FOR UPDATE`
    // row locks or live-resource snapshot reads.
    let mut enforced_lock_targets: Vec<(Option<Uuid>, String)> = spec
        .collections
        .iter()
        .map(|c| c.kind.trim())
        .filter(|k| !k.is_empty())
        .map(|k| (tenant_id, k.to_string()))
        .collect();
    let removed_profile_ids: Vec<Uuid> = prev_manifest
        .profile_ids
        .iter()
        .copied()
        .filter(|id| !desired_profile_ids.contains(id))
        .collect();
    enforced_lock_targets.extend(repo::peek_profile_targets_in_tx(tx, &removed_profile_ids).await?);
    enforced_lock_targets.sort();
    enforced_lock_targets.dedup();
    for (lock_tid, lock_kind) in enforced_lock_targets {
        repo::lock_enforced_profile_exclusive_in_tx(tx, lock_tid, "resource", &lock_kind).await?;
    }

    // ─── 1. Collections (profiles + profile_versions) ────────────────────────
    for (idx, collection) in spec.collections.iter().enumerate() {
        let kind = collection.kind.trim();
        let profile_key = collection.resolved_profile_key().to_string();
        let profile_id = collection.resolved_profile_id(tenant_id);
        let version_id = collection.resolved_version_id(tenant_id);
        let collection_path = format!("$.collections[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &collection_path);

        let by_id = repo::find_profile_by_id_in_tx(tx, profile_id).await?;
        let by_key =
            repo::find_profile_by_key_in_tx(tx, tenant_id, "resource", kind, &profile_key).await?;

        let mut profile_conflict = false;
        if let Some(ref row) = by_key {
            if row.id != profile_id {
                items.push(blocked_item(
                    "collection",
                    kind,
                    Some(row.id),
                    Some(format!("{collection_path}.profile_key")),
                    format!(
                        "profile key '{profile_key}' for '{kind}' already exists with id {}",
                        row.id
                    ),
                    "existing profile has a different ID",
                ));
                profile_conflict = true;
            }
        }
        if let Some(ref row) = by_id {
            if row.tenant_id != tenant_id
                || row.object_kind != "resource"
                || row.kind != kind
                || row.key != profile_key
            {
                items.push(blocked_item(
                    "collection",
                    kind,
                    Some(profile_id),
                    Some(format!("{collection_path}.profile_id")),
                    format!("profile_id {profile_id} exists with different identity"),
                    format!(
                        "persisted ({:?}, {}, {}, {}) != declared ({:?}, resource, {}, {})",
                        row.tenant_id,
                        row.object_kind,
                        row.kind,
                        row.key,
                        tenant_id,
                        kind,
                        profile_key
                    ),
                ));
                profile_conflict = true;
            }
        }

        let mut defer_profile_write_due_to_blocking_other = false;
        if !profile_conflict && collection.enforced && collection.status == "active" {
            if let Some(other) =
                repo::find_other_enforced_profile_in_tx(tx, tenant_id, "resource", kind, profile_id)
                    .await?
            {
                let being_removed = other.managed_by.as_deref() == Some(MANAGED_BY_APPSPEC)
                    && prev_manifest.profile_ids.contains(&other.id)
                    && !desired_profile_ids.contains(&other.id)
                    && allow_destructive;
                if !being_removed {
                    items.push(blocked_item(
                        "collection",
                        kind,
                        Some(other.id),
                        Some(format!("{collection_path}.enforced")),
                        format!(
                            "another active enforced profile {} already exists for resource:{kind}",
                            other.id
                        ),
                        "only one active enforced profile may exist per (tenant, resource kind)",
                    ));
                    profile_conflict = true;
                } else {
                    let live_count =
                        repo::count_live_resources_for_kind_in_tx(tx, tenant_id, &other.kind)
                            .await?;
                    let has_fk_ref =
                        repo::has_any_resource_fk_ref_to_profile_in_tx(tx, other.id).await?;
                    if live_count == 0 && !has_fk_ref {
                        if !structural_bad {
                            repo::demote_appspec_enforced_profile_in_tx(tx, other.id).await?;
                        }
                    } else {
                        // Step 10 (`plan_and_stage_removals`) emits the exact
                        // `BlockedIncompatible` item for `other`; skip writing
                        // the replacement profile in Step 1 so `idx_profiles_enforced_*`
                        // does not fail before Step 10 runs.
                        defer_profile_write_due_to_blocking_other = true;
                    }
                }
            }
        }

        let mut profile_ready = false;
        if !profile_conflict {
            match by_id {
                Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                    items.push(blocked_item(
                        "collection",
                        kind,
                        Some(profile_id),
                        Some(collection_path.clone()),
                        format!(
                            "profile '{kind}' is protected (managed_by = {:?})",
                            row.managed_by
                        ),
                        "cannot modify config- or system-managed profile",
                    ));
                }
                Some(ref row) if row.managed_by.is_none() => {
                    let matches = row.display_name == collection.display_name
                        && row.description == collection.description
                        && row.status == collection.status
                        && row.enforced == collection.enforced;
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "collection",
                            kind,
                            Some(profile_id),
                            Some(collection_path.clone()),
                            format!("collection profile '{kind}' unchanged"),
                        ));
                        profile_ready = true;
                    } else {
                        items.push(blocked_item(
                            "collection",
                            kind,
                            Some(profile_id),
                            Some(collection_path.clone()),
                            format!(
                                "collection profile '{kind}' is API-managed and differs from spec"
                            ),
                            "will not overwrite profile with managed_by = null",
                        ));
                    }
                }
                Some(ref row) => {
                    new_manifest.profile_ids.push(profile_id);
                    let matches = row.display_name == collection.display_name
                        && row.description == collection.description
                        && row.status == collection.status
                        && row.enforced == collection.enforced;
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "collection",
                            kind,
                            Some(profile_id),
                            Some(collection_path.clone()),
                            format!("collection profile '{kind}' unchanged"),
                        ));
                        profile_ready = true;
                    } else {
                        items.push(diff_item(
                            PlanAction::Update,
                            "collection",
                            kind,
                            Some(profile_id),
                            Some(collection_path.clone()),
                            format!("update collection profile '{kind}'"),
                        ));
                        if !structural_bad && !defer_profile_write_due_to_blocking_other {
                            repo::upsert_profile_in_tx(
                                tx,
                                repo::UpsertProfileParams {
                                    id: profile_id,
                                    tenant_id,
                                    object_kind: "resource",
                                    kind,
                                    key: &profile_key,
                                    display_name: &collection.display_name,
                                    description: collection.description.as_deref(),
                                    status: &collection.status,
                                    enforced: collection.enforced,
                                },
                                true,
                            )
                            .await?;
                            profile_ready = true;
                        }
                    }
                }
                None => {
                    new_manifest.profile_ids.push(profile_id);
                    items.push(diff_item(
                        PlanAction::Create,
                        "collection",
                        kind,
                        Some(profile_id),
                        Some(collection_path.clone()),
                        format!("create collection profile '{kind}'"),
                    ));
                    if !structural_bad && !defer_profile_write_due_to_blocking_other {
                        repo::upsert_profile_in_tx(
                            tx,
                            repo::UpsertProfileParams {
                                id: profile_id,
                                tenant_id,
                                object_kind: "resource",
                                kind,
                                key: &profile_key,
                                display_name: &collection.display_name,
                                description: collection.description.as_deref(),
                                status: &collection.status,
                                enforced: collection.enforced,
                            },
                            false,
                        )
                        .await?;
                        profile_ready = true;
                    }
                }
            }
        }

        // Profile version
        let ui_schema = collection
            .schema
            .ui_schema
            .clone()
            .unwrap_or_else(|| json!({}));
        let existing_version =
            repo::find_profile_version_in_tx(tx, profile_id, collection.schema.version).await?;
        match existing_version {
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "profile_version",
                    format!("{kind}:v{}", collection.schema.version),
                    Some(row.id),
                    Some(format!("{collection_path}.schema")),
                    format!(
                        "profile version {} for '{kind}' is protected",
                        collection.schema.version
                    ),
                    "cannot modify config- or system-managed profile version",
                ));
            }
            Some(ref row) => {
                if row.json_schema != collection.schema.json_schema || row.ui_schema != ui_schema {
                    items.push(blocked_item(
                        "profile_version",
                        format!("{kind}:v{}", collection.schema.version),
                        Some(row.id),
                        Some(format!("{collection_path}.schema.version")),
                        format!(
                            "profile version {} for '{kind}' is immutable",
                            collection.schema.version
                        ),
                        format!(
                            "profile version {} already exists with a different schema; increment schema.version",
                            collection.schema.version
                        ),
                    ));
                } else if row.status == collection.schema.status {
                    if row.managed_by.as_deref() == Some(MANAGED_BY_APPSPEC) {
                        new_manifest.profile_version_ids.push(row.id);
                    }
                    items.push(diff_item(
                        PlanAction::Noop,
                        "profile_version",
                        format!("{kind}:v{}", collection.schema.version),
                        Some(row.id),
                        Some(format!("{collection_path}.schema")),
                        format!(
                            "profile version {} for '{kind}' unchanged",
                            collection.schema.version
                        ),
                    ));
                } else if row.managed_by.as_deref() == Some(MANAGED_BY_APPSPEC) {
                    new_manifest.profile_version_ids.push(row.id);
                    items.push(diff_item(
                        PlanAction::Update,
                        "profile_version",
                        format!("{kind}:v{}", collection.schema.version),
                        Some(row.id),
                        Some(format!("{collection_path}.schema.status")),
                        format!(
                            "update profile version {} status for '{kind}'",
                            collection.schema.version
                        ),
                    ));
                    if !structural_bad && profile_ready {
                        repo::upsert_profile_version_in_tx(
                            tx,
                            repo::UpsertProfileVersionParams {
                                id: row.id,
                                profile_id,
                                version: collection.schema.version,
                                json_schema: &collection.schema.json_schema,
                                ui_schema: &ui_schema,
                                status: &collection.schema.status,
                            },
                            true,
                        )
                        .await?;
                    }
                } else {
                    items.push(blocked_item(
                        "profile_version",
                        format!("{kind}:v{}", collection.schema.version),
                        Some(row.id),
                        Some(format!("{collection_path}.schema.status")),
                        format!(
                            "profile version {} for '{kind}' is API-managed and status differs",
                            collection.schema.version
                        ),
                        "will not overwrite profile_version with managed_by = null",
                    ));
                }
            }
            None => {
                new_manifest.profile_version_ids.push(version_id);
                items.push(diff_item(
                    PlanAction::Create,
                    "profile_version",
                    format!("{kind}:v{}", collection.schema.version),
                    Some(version_id),
                    Some(format!("{collection_path}.schema")),
                    format!(
                        "create profile version {} for '{kind}'",
                        collection.schema.version
                    ),
                ));
                if !structural_bad && profile_ready {
                    repo::upsert_profile_version_in_tx(
                        tx,
                        repo::UpsertProfileVersionParams {
                            id: version_id,
                            profile_id,
                            version: collection.schema.version,
                            json_schema: &collection.schema.json_schema,
                            ui_schema: &ui_schema,
                            status: &collection.schema.status,
                        },
                        false,
                    )
                    .await?;
                }
            }
        }

        // Live resources validation for enforced active collections
        if collection.enforced && collection.status == "active" {
            let live_resources =
                repo::list_live_resources_for_collection_in_tx(tx, tenant_id, kind).await?;
            if let Some(incompat) = compat::validate_live_resources_against_schema(
                kind,
                &collection.schema.json_schema,
                &live_resources,
            ) {
                items.push(incompat);
            }
        }
    }

    // ─── 2. Actions & Applicability ──────────────────────────────────────────
    let mut resolved_action_ids: HashMap<String, Uuid> = HashMap::new();
    for (idx, action) in spec.actions.iter().enumerate() {
        let name = action.name.trim();
        let action_path = format!("$.actions[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &action_path);

        let mut desired_app: Vec<(String, Option<String>)> = action
            .applicability
            .iter()
            .map(|a| {
                (
                    a.object_kind.as_str().to_string(),
                    a.object_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                )
            })
            .collect();
        desired_app.sort();
        desired_app.dedup();

        if let Some(row) = repo::find_action_by_name_in_tx(tx, name).await? {
            resolved_action_ids.insert(name.to_string(), row.id);
            let existing_app_rows = repo::list_action_applicability_in_tx(tx, row.id).await?;
            let has_protected_app = existing_app_rows
                .iter()
                .any(|r| is_protected_managed_by(r.managed_by.as_deref()));
            let mut existing_app: Vec<(String, Option<String>)> = existing_app_rows
                .into_iter()
                .map(|r| (r.object_kind, r.object_type))
                .collect();
            existing_app.sort();
            existing_app.dedup();

            if is_protected_managed_by(row.managed_by.as_deref()) || has_protected_app {
                items.push(blocked_item(
                    "action",
                    name,
                    Some(row.id),
                    Some(action_path),
                    format!("action '{name}' is protected"),
                    "cannot modify config- or system-managed action",
                ));
            } else if row.managed_by.is_none() {
                if row.description == action.description && existing_app == desired_app {
                    items.push(diff_item(
                        PlanAction::Noop,
                        "action",
                        name,
                        Some(row.id),
                        Some(action_path),
                        format!("action '{name}' unchanged"),
                    ));
                } else {
                    items.push(blocked_item(
                        "action",
                        name,
                        Some(row.id),
                        Some(action_path),
                        format!("action '{name}' is built-in/API-managed and differs from spec"),
                        "will not overwrite action with managed_by = null",
                    ));
                }
            } else if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC)
                || !prev_manifest.action_ids.contains(&row.id)
            {
                items.push(blocked_item(
                    "action",
                    name,
                    Some(row.id),
                    Some(action_path),
                    format!("action '{name}' is managed by another AppSpec"),
                    "cannot adopt or modify an appspec-managed action not owned by this AppSpec",
                ));
            } else {
                new_manifest.action_ids.push(row.id);
                if row.description == action.description && existing_app == desired_app {
                    items.push(diff_item(
                        PlanAction::Noop,
                        "action",
                        name,
                        Some(row.id),
                        Some(action_path),
                        format!("action '{name}' unchanged"),
                    ));
                } else {
                    items.push(diff_item(
                        PlanAction::Update,
                        "action",
                        name,
                        Some(row.id),
                        Some(action_path),
                        format!("update action '{name}'"),
                    ));
                    if !structural_bad {
                        repo::update_action_in_tx(tx, row.id, action.description.as_deref())
                            .await?;
                        repo::sync_action_applicability_in_tx(tx, row.id, &desired_app).await?;
                    }
                }
            }
        } else {
            let id = deterministic_action_id(name);
            resolved_action_ids.insert(name.to_string(), id);
            new_manifest.action_ids.push(id);
            items.push(diff_item(
                PlanAction::Create,
                "action",
                name,
                Some(id),
                Some(action_path),
                format!("create action '{name}'"),
            ));
            if !structural_bad {
                repo::insert_action_in_tx(tx, id, name, action.description.as_deref()).await?;
                repo::sync_action_applicability_in_tx(tx, id, &desired_app).await?;
            }
        }
    }
    let desired_action_ids: HashSet<Uuid> = resolved_action_ids.values().copied().collect();

    // ─── 3. Action Assignment Rules ──────────────────────────────────────────
    for (idx, rule) in spec.action_assignment_rules.iter().enumerate() {
        let key = rule.key.trim();
        let rule_id = rule.resolved_id(tenant_id);
        let action_name = rule.action_name.trim();
        let norm_type = rule
            .object_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let rule_path = format!("$.action_assignment_rules[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &rule_path);

        if !resolved_action_ids.contains_key(action_name)
            && repo::find_action_by_name_in_tx(tx, action_name)
                .await?
                .is_none()
        {
            items.push(blocked_item(
                "action_assignment_rule",
                key,
                Some(rule_id),
                Some(format!("{rule_path}.action_name")),
                format!("rule '{key}' references unknown action '{action_name}'"),
                "declare the action in spec.actions or use an existing Atom action",
            ));
            continue;
        }

        let by_id = repo::find_assignment_rule_by_id_in_tx(tx, rule_id).await?;
        let by_tuple = repo::find_assignment_rule_by_tuple_in_tx(
            tx,
            tenant_id,
            &rule.entity_kind,
            action_name,
            rule.object_kind,
            norm_type.as_deref(),
        )
        .await?;

        if let Some(ref row) = by_tuple {
            if row.id != rule_id {
                items.push(blocked_item(
                    "action_assignment_rule",
                    key,
                    Some(row.id),
                    Some(rule_path),
                    format!("assignment rule '{key}' collides with existing rule {}", row.id),
                    "existing rule with same (tenant, entity_kind, action, object) has a different ID",
                ));
                continue;
            }
        }

        match by_id {
            Some(ref row) if row.tenant_id != tenant_id => {
                items.push(blocked_item(
                    "action_assignment_rule",
                    key,
                    Some(rule_id),
                    Some(rule_path),
                    format!("assignment rule '{key}' belongs to a different tenant"),
                    "cross-tenant rule ID collision",
                ));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "action_assignment_rule",
                    key,
                    Some(rule_id),
                    Some(rule_path),
                    format!("assignment rule '{key}' is protected"),
                    "cannot modify config- or system-managed assignment rule",
                ));
            }
            Some(ref row) if row.managed_by.is_none() => {
                let matches = row.entity_kind == rule.entity_kind
                    && row.action_name == action_name
                    && row.object_kind == rule.object_kind
                    && row.object_type == norm_type
                    && row.decision == rule.decision
                    && row.is_absolute == rule.is_absolute;
                if matches {
                    items.push(diff_item(
                        PlanAction::Noop,
                        "action_assignment_rule",
                        key,
                        Some(rule_id),
                        Some(rule_path),
                        format!("action assignment rule '{key}' unchanged"),
                    ));
                } else {
                    items.push(blocked_item(
                        "action_assignment_rule",
                        key,
                        Some(rule_id),
                        Some(rule_path),
                        format!("assignment rule '{key}' is API-managed and differs from spec"),
                        "will not overwrite rule with managed_by = null",
                    ));
                }
            }
            Some(ref row) => {
                new_manifest.action_assignment_rule_ids.push(rule_id);
                let matches = row.entity_kind == rule.entity_kind
                    && row.action_name == action_name
                    && row.object_kind == rule.object_kind
                    && row.object_type == norm_type
                    && row.decision == rule.decision
                    && row.is_absolute == rule.is_absolute;
                if matches {
                    items.push(diff_item(
                        PlanAction::Noop,
                        "action_assignment_rule",
                        key,
                        Some(rule_id),
                        Some(rule_path),
                        format!("action assignment rule '{key}' unchanged"),
                    ));
                } else {
                    items.push(diff_item(
                        PlanAction::Update,
                        "action_assignment_rule",
                        key,
                        Some(rule_id),
                        Some(rule_path),
                        format!("update action assignment rule '{key}'"),
                    ));
                    if !structural_bad {
                        repo::upsert_assignment_rule_in_tx(
                            tx,
                            repo::UpsertAssignmentRuleParams {
                                id: rule_id,
                                tenant_id,
                                entity_kind: &rule.entity_kind,
                                action_name,
                                object_kind: rule.object_kind,
                                object_type: norm_type.as_deref(),
                                decision: &rule.decision,
                                is_absolute: rule.is_absolute,
                            },
                            true,
                        )
                        .await?;
                    }
                }
            }
            None => {
                new_manifest.action_assignment_rule_ids.push(rule_id);
                items.push(diff_item(
                    PlanAction::Create,
                    "action_assignment_rule",
                    key,
                    Some(rule_id),
                    Some(rule_path),
                    format!("create action assignment rule '{key}'"),
                ));
                if !structural_bad {
                    repo::upsert_assignment_rule_in_tx(
                        tx,
                        repo::UpsertAssignmentRuleParams {
                            id: rule_id,
                            tenant_id,
                            entity_kind: &rule.entity_kind,
                            action_name,
                            object_kind: rule.object_kind,
                            object_type: norm_type.as_deref(),
                            decision: &rule.decision,
                            is_absolute: rule.is_absolute,
                        },
                        false,
                    )
                    .await?;
                }
            }
        }
    }

    // ─── 4. Object Groups (2-pass for forward parent_key references) ─────────
    let mut resolved_group_ids: HashMap<String, Uuid> = HashMap::new();
    let mut group_states: Vec<(usize, Uuid, bool, bool, Option<repo::ObjectGroupRow>)> =
        Vec::with_capacity(spec.object_groups.len());

    for (idx, group) in spec.object_groups.iter().enumerate() {
        let key = group.key.trim();
        let group_id = group.resolved_id(tenant_id);
        let group_path = format!("$.object_groups[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &group_path);
        resolved_group_ids.insert(key.to_string(), group_id);

        if !check_protected_table_id(
            tx,
            group_id,
            "object_groups",
            "object_group",
            key,
            format!("{group_path}.id"),
            &mut items,
        )
        .await?
        {
            group_states.push((idx, group_id, false, false, None));
            continue;
        }

        let by_id = repo::find_object_group_by_id_in_tx(tx, group_id).await?;
        let by_name =
            repo::find_object_group_by_name_in_tx(tx, tenant_id, group.name.trim()).await?;

        if let Some(ref row) = by_name {
            if row.id != group_id {
                items.push(blocked_item(
                    "object_group",
                    key,
                    Some(row.id),
                    Some(format!("{group_path}.name")),
                    format!(
                        "object_group name '{}' already exists with id {}",
                        group.name, row.id
                    ),
                    "existing object_group has a different ID",
                ));
                group_states.push((idx, group_id, false, false, by_id));
                continue;
            }
        }

        match by_id {
            Some(ref row) if row.deleted_at.is_some() => {
                items.push(blocked_item(
                    "object_group",
                    key,
                    Some(group_id),
                    Some(group_path),
                    format!("object_group '{key}' is soft-deleted"),
                    "cannot reconcile against a soft-deleted object_group",
                ));
                group_states.push((idx, group_id, false, false, by_id));
            }
            Some(ref row) if row.tenant_id != tenant_id => {
                items.push(blocked_item(
                    "object_group",
                    key,
                    Some(group_id),
                    Some(group_path),
                    format!("object_group '{key}' belongs to a different tenant"),
                    "cross-tenant object_group ID collision",
                ));
                group_states.push((idx, group_id, false, false, by_id));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "object_group",
                    key,
                    Some(group_id),
                    Some(group_path),
                    format!("object_group '{key}' is protected"),
                    "cannot modify config- or system-managed object_group",
                ));
                group_states.push((idx, group_id, false, false, by_id));
            }
            Some(ref row) => {
                let attrs = group.attributes.clone().unwrap_or_else(|| json!({}));
                let row_matches = row.name == group.name.trim()
                    && row.description == group.description
                    && row.attributes == attrs
                    && row.status == "active";
                if row.managed_by.is_none() {
                    group_states.push((idx, group_id, row_matches, true, by_id));
                } else {
                    new_manifest.object_group_ids.push(group_id);
                    if !row_matches && !structural_bad {
                        repo::upsert_object_group_in_tx(
                            tx,
                            group_id,
                            tenant_id,
                            group.name.trim(),
                            group.description.as_deref(),
                            &attrs,
                            true,
                        )
                        .await?;
                    }
                    group_states.push((idx, group_id, row_matches, true, by_id));
                }
            }
            None => {
                new_manifest.object_group_ids.push(group_id);
                let attrs = group.attributes.clone().unwrap_or_else(|| json!({}));
                if !structural_bad {
                    repo::upsert_object_group_in_tx(
                        tx,
                        group_id,
                        tenant_id,
                        group.name.trim(),
                        group.description.as_deref(),
                        &attrs,
                        false,
                    )
                    .await?;
                }
                group_states.push((idx, group_id, false, true, None));
            }
        }
    }

    struct GroupPlanEntry<'a> {
        group_id: Uuid,
        key: &'a str,
        group_path: String,
        structural_bad: bool,
        row_matches: bool,
        is_api_managed: bool,
        is_existing: bool,
        desired_parent_id: Option<Uuid>,
        existing_parent_id: Option<Uuid>,
        cycle_blocked: bool,
    }

    let mut group_entries = Vec::with_capacity(group_states.len());
    let mut desired_parent_map: HashMap<Uuid, Option<Uuid>> = HashMap::new();

    for (idx, group_id, row_matches, ready, existing_opt) in group_states {
        if !ready {
            continue;
        }
        let group = &spec.object_groups[idx];
        let key = group.key.trim();
        let group_path = format!("$.object_groups[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &group_path);
        let is_api_managed = existing_opt
            .as_ref()
            .is_some_and(|row| row.managed_by.is_none());

        let desired_parent_id = group
            .parent_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|pk| resolved_group_ids.get(pk).copied());
        let existing_parent_id = if existing_opt.is_some() {
            repo::get_object_group_parent_in_tx(tx, group_id).await?
        } else {
            None
        };

        let target_parent = if is_api_managed || structural_bad {
            existing_parent_id
        } else {
            desired_parent_id
        };
        desired_parent_map.insert(group_id, target_parent);

        group_entries.push(GroupPlanEntry {
            group_id,
            key,
            group_path,
            structural_bad,
            row_matches,
            is_api_managed,
            is_existing: existing_opt.is_some(),
            desired_parent_id,
            existing_parent_id,
            cycle_blocked: false,
        });
    }

    // Check hierarchy cycles against the full target desired graph (spec
    // desired links combined with DB parents of any non-spec ancestors).
    for entry in &mut group_entries {
        if entry.is_api_managed || entry.structural_bad {
            continue;
        }
        let Some(pid) = entry.desired_parent_id else {
            continue;
        };
        let mut visited = HashSet::new();
        visited.insert(entry.group_id);
        let mut cursor = Some(pid);
        while let Some(node) = cursor {
            if !visited.insert(node) {
                entry.cycle_blocked = true;
                items.push(blocked_item(
                    "object_group",
                    entry.key,
                    Some(entry.group_id),
                    Some(format!("{}.parent_key", entry.group_path)),
                    format!(
                        "object_group '{}' hierarchy creates a cycle in database",
                        entry.key
                    ),
                    "parent link would create a cycle",
                ));
                break;
            }
            cursor = if let Some(spec_parent) = desired_parent_map.get(&node) {
                *spec_parent
            } else {
                repo::get_object_group_parent_in_tx(tx, node).await?
            };
        }
    }

    // Clear prior parent links for all AppSpec-managed groups whose parent is
    // changing or cleared BEFORE inserting new parent links.
    for entry in &group_entries {
        if !entry.is_api_managed
            && !entry.structural_bad
            && !entry.cycle_blocked
            && entry.is_existing
            && entry.existing_parent_id != entry.desired_parent_id
            && entry.existing_parent_id.is_some()
        {
            repo::set_object_group_parent_in_tx(tx, entry.group_id, None, tenant_id).await?;
        }
    }

    for entry in &group_entries {
        if entry.cycle_blocked {
            continue;
        }
        if entry.is_api_managed {
            if entry.row_matches && entry.existing_parent_id == entry.desired_parent_id {
                items.push(diff_item(
                    PlanAction::Noop,
                    "object_group",
                    entry.key,
                    Some(entry.group_id),
                    Some(entry.group_path.clone()),
                    format!("object_group '{}' unchanged", entry.key),
                ));
            } else {
                items.push(blocked_item(
                    "object_group",
                    entry.key,
                    Some(entry.group_id),
                    Some(entry.group_path.clone()),
                    format!(
                        "object_group '{}' is API-managed and differs from spec",
                        entry.key
                    ),
                    "will not overwrite object_group with managed_by = null",
                ));
            }
        } else if entry.is_existing {
            if entry.existing_parent_id != entry.desired_parent_id && !entry.structural_bad {
                if let Some(pid) = entry.desired_parent_id {
                    repo::set_object_group_parent_in_tx(tx, entry.group_id, Some(pid), tenant_id)
                        .await?;
                }
            }
            if entry.row_matches && entry.existing_parent_id == entry.desired_parent_id {
                items.push(diff_item(
                    PlanAction::Noop,
                    "object_group",
                    entry.key,
                    Some(entry.group_id),
                    Some(entry.group_path.clone()),
                    format!("object_group '{}' unchanged", entry.key),
                ));
            } else {
                items.push(diff_item(
                    PlanAction::Update,
                    "object_group",
                    entry.key,
                    Some(entry.group_id),
                    Some(entry.group_path.clone()),
                    format!("update object_group '{}'", entry.key),
                ));
            }
        } else {
            if !entry.structural_bad {
                if let Some(pid) = entry.desired_parent_id {
                    repo::set_object_group_parent_in_tx(tx, entry.group_id, Some(pid), tenant_id)
                        .await?;
                }
            }
            items.push(diff_item(
                PlanAction::Create,
                "object_group",
                entry.key,
                Some(entry.group_id),
                Some(entry.group_path.clone()),
                format!("create object_group '{}'", entry.key),
            ));
        }
    }

    // ─── 5. API Endpoints ────────────────────────────────────────────────────
    // Run before permission_blocks so `scope.mode = "object"` permission
    // blocks targeting same-spec API endpoints resolve them from
    // `protected_object_ids` in a single plan/apply.
    for (idx, ep) in spec.api_endpoints.iter().enumerate() {
        let key = ep.key.trim();
        let ep_id = ep.resolved_id(tenant_id);
        let ep_path = format!("$.api_endpoints[{idx}]");
        if has_blocked_path_prefix(&items, &ep_path) {
            continue;
        }

        if !check_protected_table_id(
            tx,
            ep_id,
            "api_endpoints",
            "api_endpoint",
            key,
            format!("{ep_path}.id"),
            &mut items,
        )
        .await?
        {
            continue;
        }

        let method = ep.method.trim().to_ascii_uppercase();
        let path_str = ep.path.trim();
        let auth_mode = ep.auth_mode.as_deref().unwrap_or("caller_context");
        let status = ep.status.as_deref().unwrap_or("draft");
        let variables_mapping = normalize_json_obj(ep.variables_mapping.as_ref());
        let request_schema = normalize_json_obj(ep.request_schema.as_ref());
        let response_mapping = normalize_json_obj(ep.response_mapping.as_ref());

        let by_id = repo::find_api_endpoint_by_id_in_tx(tx, ep_id).await?;
        let by_key = repo::find_api_endpoint_by_key_in_tx(tx, tenant_id, key).await?;

        if let Some(ref row) = by_key {
            if row.id != ep_id {
                items.push(blocked_item(
                    "api_endpoint",
                    key,
                    Some(row.id),
                    Some(format!("{ep_path}.key")),
                    format!("api_endpoint key '{key}' already exists with id {}", row.id),
                    "existing api_endpoint has a different ID",
                ));
                continue;
            }
        }

        if status == "active" {
            if let Some(conflict_ep) =
                repo::find_active_api_endpoint_by_method_path_in_tx(tx, &method, path_str, ep_id)
                    .await?
            {
                items.push(blocked_item(
                    "api_endpoint",
                    key,
                    Some(conflict_ep.id),
                    Some(format!("{ep_path}.path")),
                    format!("active endpoint already registered for {method} {path_str}"),
                    format!("conflicts with api_endpoint {}", conflict_ep.id),
                ));
                continue;
            }
        }

        if auth_mode == "service_context" {
            if let Some(sid) = ep.service_entity_id {
                match repo::find_entity_by_id_in_tx(tx, sid).await? {
                    None => {
                        items.push(blocked_item(
                            "api_endpoint",
                            key,
                            Some(sid),
                            Some(format!("{ep_path}.service_entity_id")),
                            format!(
                                "api_endpoint '{key}' references unknown service_entity_id {sid}"
                            ),
                            "service_entity_id must reference an existing active entity",
                        ));
                        continue;
                    }
                    Some(ent) if ent.deleted_at.is_some() || ent.status != EntityStatus::Active => {
                        items.push(blocked_item(
                            "api_endpoint",
                            key,
                            Some(sid),
                            Some(format!("{ep_path}.service_entity_id")),
                            format!(
                                "api_endpoint '{key}' references inactive or deleted service_entity_id {sid}"
                            ),
                            "service_entity_id must reference an active, non-deleted entity",
                        ));
                        continue;
                    }
                    Some(ent) if tenant_id.is_some() && ent.tenant_id != tenant_id => {
                        items.push(blocked_item(
                            "api_endpoint",
                            key,
                            Some(sid),
                            Some(format!("{ep_path}.service_entity_id")),
                            format!(
                                "api_endpoint '{key}' service_entity_id {sid} does not belong to target tenant"
                            ),
                            "service_entity_id must belong to app.tenant_id",
                        ));
                        continue;
                    }
                    Some(_) => {}
                }
            }
        }

        match by_id {
            Some(ref row) if row.tenant_id != tenant_id => {
                items.push(blocked_item(
                    "api_endpoint",
                    key,
                    Some(ep_id),
                    Some(ep_path),
                    format!("api_endpoint '{key}' belongs to a different tenant"),
                    "cross-tenant api_endpoint ID collision",
                ));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "api_endpoint",
                    key,
                    Some(ep_id),
                    Some(ep_path),
                    format!("api_endpoint '{key}' is protected"),
                    "cannot modify config- or system-managed api_endpoint",
                ));
            }
            Some(ref row) => {
                let matches = row.key == key
                    && row.name == ep.name
                    && row.description == ep.description
                    && row.method == method
                    && row.path == path_str
                    && row.operation_kind == ep.operation_kind
                    && row.graphql == ep.graphql
                    && row.auth_mode == auth_mode
                    && row.service_entity_id == ep.service_entity_id
                    && row.variables_mapping == variables_mapping
                    && row.request_schema == request_schema
                    && row.response_mapping == response_mapping
                    && row.status == status;

                if row.managed_by.is_none() {
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "api_endpoint",
                            key,
                            Some(ep_id),
                            Some(ep_path),
                            format!("api_endpoint '{key}' unchanged"),
                        ));
                    } else {
                        items.push(blocked_item(
                            "api_endpoint",
                            key,
                            Some(ep_id),
                            Some(ep_path),
                            format!("api_endpoint '{key}' is API-managed and differs from spec"),
                            "will not overwrite api_endpoint with managed_by = null",
                        ));
                    }
                } else {
                    new_manifest.api_endpoint_ids.push(ep_id);
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "api_endpoint",
                            key,
                            Some(ep_id),
                            Some(ep_path),
                            format!("api_endpoint '{key}' unchanged"),
                        ));
                    } else {
                        items.push(diff_item(
                            PlanAction::Update,
                            "api_endpoint",
                            key,
                            Some(ep_id),
                            Some(ep_path),
                            format!("update api_endpoint '{key}'"),
                        ));
                        repo::upsert_api_endpoint_in_tx(
                            tx,
                            repo::UpsertApiEndpointParams {
                                id: ep_id,
                                tenant_id,
                                key,
                                name: &ep.name,
                                description: ep.description.as_deref(),
                                method: &method,
                                path: path_str,
                                operation_kind: &ep.operation_kind,
                                graphql: &ep.graphql,
                                auth_mode,
                                service_entity_id: ep.service_entity_id,
                                variables_mapping: &variables_mapping,
                                request_schema: &request_schema,
                                response_mapping: &response_mapping,
                                status,
                                actor_id,
                            },
                            true,
                        )
                        .await?;
                    }
                }
            }
            None => {
                new_manifest.api_endpoint_ids.push(ep_id);
                items.push(diff_item(
                    PlanAction::Create,
                    "api_endpoint",
                    key,
                    Some(ep_id),
                    Some(ep_path),
                    format!("create api_endpoint '{key}'"),
                ));
                repo::upsert_api_endpoint_in_tx(
                    tx,
                    repo::UpsertApiEndpointParams {
                        id: ep_id,
                        tenant_id,
                        key,
                        name: &ep.name,
                        description: ep.description.as_deref(),
                        method: &method,
                        path: path_str,
                        operation_kind: &ep.operation_kind,
                        graphql: &ep.graphql,
                        auth_mode,
                        service_entity_id: ep.service_entity_id,
                        variables_mapping: &variables_mapping,
                        request_schema: &request_schema,
                        response_mapping: &response_mapping,
                        status,
                        actor_id,
                    },
                    false,
                )
                .await?;
            }
        }
    }

    // ─── 6. Permission Blocks ────────────────────────────────────────────────
    // Precompute which existing AppSpec-managed roles in `spec.roles` will
    // cleanly update their linked blocks in Section 7 so Section 6 can ignore
    // roles that are dropping a block in this same apply.
    let spec_block_targets_by_key: HashMap<&str, (Uuid, Option<Uuid>)> = spec
        .permission_blocks
        .iter()
        .map(|b| {
            let eff_tid = match b.scope.mode {
                ScopeMode::Platform => None,
                _ => b.scope.tenant_id.or(tenant_id),
            };
            (b.key.trim(), (b.resolved_id(tenant_id), eff_tid))
        })
        .collect();
    let spec_block_targets_by_id: HashMap<Uuid, Option<Uuid>> =
        spec_block_targets_by_key.values().copied().collect();
    let mut updatable_role_kept_blocks: Vec<(Uuid, HashSet<Uuid>)> = Vec::new();
    for (ridx, role) in spec.roles.iter().enumerate() {
        let role_id = role.resolved_id(tenant_id);
        let role_path = format!("$.roles[{ridx}]");
        if has_blocked_path_prefix(&items, &role_path) {
            continue;
        }
        if let Some(identity) = crate::protected_objects::lookup_on_connection(tx, role_id).await? {
            if identity.source_table != "roles" {
                continue;
            }
        }
        let Some(existing_role) = repo::find_role_by_id_in_tx(tx, role_id).await? else {
            continue;
        };
        if existing_role.deleted_at.is_some()
            || existing_role.tenant_id != tenant_id
            || existing_role.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC)
        {
            continue;
        }
        let role_name = role.name.trim();
        if let Some(by_name) = repo::find_role_by_name_in_tx(tx, tenant_id, role_name).await? {
            if by_name.id != role_id {
                continue;
            }
        }
        let mut kept_ids = HashSet::with_capacity(role.permission_blocks.len());
        let mut all_blocks_valid = true;
        for block_ref in &role.permission_blocks {
            let trimmed = block_ref.trim();
            if let Some(&(bid, b_tenant)) = spec_block_targets_by_key.get(trimmed) {
                if b_tenant == tenant_id {
                    kept_ids.insert(bid);
                } else {
                    all_blocks_valid = false;
                    break;
                }
            } else if let Ok(bid) = Uuid::parse_str(trimmed) {
                if let Some(&b_tenant) = spec_block_targets_by_id.get(&bid) {
                    if b_tenant == tenant_id {
                        kept_ids.insert(bid);
                    } else {
                        all_blocks_valid = false;
                        break;
                    }
                } else {
                    match repo::find_permission_block_by_id_in_tx(tx, bid).await? {
                        Some(b) if b.tenant_id == tenant_id => {
                            kept_ids.insert(bid);
                        }
                        _ => {
                            all_blocks_valid = false;
                            break;
                        }
                    }
                }
            } else {
                all_blocks_valid = false;
                break;
            }
        }
        if all_blocks_valid {
            updatable_role_kept_blocks.push((role_id, kept_ids));
        }
    }

    struct DeferredObjectBlockCheck {
        key: String,
        block_id: Uuid,
        block_path: String,
        effective_tenant: Option<Uuid>,
        create_req: CreatePermissionBlock,
        is_update: bool,
        ignored_role_ids: Vec<Uuid>,
        item_idx: usize,
    }
    struct DeferredRoleGuardrailCheck {
        item_idx: usize,
        role_id: Uuid,
        key: String,
        role_path: String,
        desired_block_ids: Vec<Uuid>,
    }
    struct DeferredRaGuardrailCheck {
        item_idx: usize,
        ra_id: Uuid,
        key: String,
        ra_path: String,
        subject_kind: SubjectKind,
        subject_id: Uuid,
        role_id: Uuid,
    }

    let mut deferred_object_block_checks: Vec<DeferredObjectBlockCheck> = Vec::new();
    let mut deferred_block_ids: HashSet<Uuid> = HashSet::new();

    let mut resolved_block_ids: HashMap<String, Uuid> = HashMap::new();
    for (idx, block) in spec.permission_blocks.iter().enumerate() {
        let key = block.key.trim();
        let block_id = block.resolved_id(tenant_id);
        let block_path = format!("$.permission_blocks[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &block_path);
        resolved_block_ids.insert(key.to_string(), block_id);

        if structural_bad {
            continue;
        }

        if !check_protected_table_id(
            tx,
            block_id,
            "permission_blocks",
            "permission_block",
            key,
            format!("{block_path}.id"),
            &mut items,
        )
        .await?
        {
            continue;
        }

        let effective_tenant = match block.scope.mode {
            ScopeMode::Platform => None,
            _ => block.scope.tenant_id.or(tenant_id),
        };
        let resolved_group_id = block
            .scope
            .group_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|gk| resolved_group_ids.get(gk).copied())
            .or(block.scope.group_id);

        let mut action_ids = Vec::with_capacity(block.actions.len());
        let mut missing_action = false;
        for (aidx, action_name) in block.actions.iter().enumerate() {
            let trimmed = action_name.trim();
            if let Some(&aid) = resolved_action_ids.get(trimmed) {
                action_ids.push(aid);
            } else if let Some(row) = repo::find_action_by_name_in_tx(tx, trimmed).await? {
                action_ids.push(row.id);
            } else {
                items.push(blocked_item(
                    "permission_block",
                    key,
                    Some(block_id),
                    Some(format!("{block_path}.actions[{aidx}]")),
                    format!("permission_block '{key}' references unknown action '{trimmed}'"),
                    "declare the action in spec.actions or use an existing Atom action",
                ));
                missing_action = true;
            }
        }
        if missing_action {
            continue;
        }
        action_ids.sort_unstable();
        action_ids.dedup();

        let conditions = block.conditions.clone().unwrap_or_else(|| json!({}));
        let object_kind_str = block.scope.object_kind.map(|k| k.as_str().to_string());
        let create_req = CreatePermissionBlock {
            tenant_id: effective_tenant,
            scope_mode: block.scope.mode.as_str().to_string(),
            object_kind: object_kind_str.clone(),
            object_type: block.scope.object_type.clone(),
            object_id: block.scope.object_id,
            group_id: resolved_group_id,
            effect: block.effect.clone(),
            conditions: conditions.clone(),
            action_ids: action_ids.clone(),
        };

        let defer_target_validation = if block.scope.mode == ScopeMode::Object {
            if let Some(oid) = block.scope.object_id {
                let lookup = crate::protected_objects::lookup_on_connection(&mut *tx, oid).await?;
                lookup.is_none()
                    && (desired_role_ids.contains(&oid) || desired_assignment_ids.contains(&oid))
            } else {
                false
            }
        } else {
            false
        };

        if !defer_target_validation {
            if let Err(err) = crate::authz::repo::validate_permission_block_input_on_connection(
                &mut *tx,
                &create_req,
            )
            .await
            {
                match err {
                    AppError::Database(_) | AppError::Internal(_) => return Err(err),
                    other => {
                        items.push(blocked_item(
                            "permission_block",
                            key,
                            Some(block_id),
                            Some(block_path),
                            format!(
                                "permission_block '{key}' failed applicability/scope validation"
                            ),
                            other.to_string(),
                        ));
                        continue;
                    }
                }
            }

            if block.scope.mode == ScopeMode::Object {
                if let (Some(expected_tid), Some(object_id)) =
                    (effective_tenant, block.scope.object_id)
                {
                    if let Some(identity) =
                        crate::protected_objects::lookup_on_connection(&mut *tx, object_id).await?
                    {
                        if identity.tenant_id != Some(expected_tid) {
                            items.push(blocked_item(
                                "permission_block",
                                key,
                                Some(block_id),
                                Some(format!("{block_path}.scope.object_id")),
                                format!(
                                    "permission_block '{key}' object_id {object_id} belongs to a different tenant"
                                ),
                                "cross-tenant object scope is forbidden",
                            ));
                            continue;
                        }
                    }
                }
            }
        }

        let existing_block = repo::find_permission_block_by_id_in_tx(tx, block_id).await?;
        match existing_block {
            Some(ref row) if row.tenant_id != effective_tenant => {
                items.push(blocked_item(
                    "permission_block",
                    key,
                    Some(block_id),
                    Some(block_path),
                    format!("permission_block '{key}' belongs to a different tenant"),
                    "cross-tenant permission_block ID collision",
                ));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "permission_block",
                    key,
                    Some(block_id),
                    Some(block_path),
                    format!("permission_block '{key}' is protected"),
                    "cannot modify config- or system-managed permission_block",
                ));
            }
            Some(ref row) => {
                let mut existing_actions = repo::list_block_action_ids_in_tx(tx, block_id).await?;
                existing_actions.sort_unstable();
                existing_actions.dedup();
                let matches = row.tenant_id == effective_tenant
                    && row.scope_mode == block.scope.mode.as_str()
                    && row.object_kind == object_kind_str
                    && row.object_type == block.scope.object_type
                    && row.object_id == block.scope.object_id
                    && row.group_id == resolved_group_id
                    && row.effect == block.effect
                    && row.conditions == conditions
                    && existing_actions == action_ids;

                if row.managed_by.is_none() {
                    if matches {
                        let item_idx = items.len();
                        items.push(diff_item(
                            PlanAction::Noop,
                            "permission_block",
                            key,
                            Some(block_id),
                            Some(block_path.clone()),
                            format!("permission_block '{key}' unchanged"),
                        ));
                        if defer_target_validation {
                            deferred_block_ids.insert(block_id);
                            deferred_object_block_checks.push(DeferredObjectBlockCheck {
                                key: key.to_string(),
                                block_id,
                                block_path,
                                effective_tenant,
                                create_req,
                                is_update: false,
                                ignored_role_ids: Vec::new(),
                                item_idx,
                            });
                        }
                    } else {
                        items.push(blocked_item(
                            "permission_block",
                            key,
                            Some(block_id),
                            Some(block_path),
                            format!(
                                "permission_block '{key}' is API-managed and differs from spec"
                            ),
                            "will not overwrite permission_block with managed_by = null",
                        ));
                    }
                } else {
                    new_manifest.permission_block_ids.push(block_id);
                    if matches {
                        let item_idx = items.len();
                        items.push(diff_item(
                            PlanAction::Noop,
                            "permission_block",
                            key,
                            Some(block_id),
                            Some(block_path.clone()),
                            format!("permission_block '{key}' unchanged"),
                        ));
                        if defer_target_validation {
                            deferred_block_ids.insert(block_id);
                            deferred_object_block_checks.push(DeferredObjectBlockCheck {
                                key: key.to_string(),
                                block_id,
                                block_path,
                                effective_tenant,
                                create_req,
                                is_update: false,
                                ignored_role_ids: Vec::new(),
                                item_idx,
                            });
                        }
                    } else {
                        let ignored_role_ids: Vec<Uuid> = updatable_role_kept_blocks
                            .iter()
                            .filter_map(|(rid, kept)| (!kept.contains(&block_id)).then_some(*rid))
                            .collect();
                        if !defer_target_validation {
                            if let Err(err) = crate::guardrails::validate_permission_block_update(
                                &mut *tx,
                                block_id,
                                &create_req,
                                &ignored_role_ids,
                            )
                            .await
                            {
                                match err {
                                    AppError::Database(_) | AppError::Internal(_) => {
                                        return Err(err);
                                    }
                                    other => {
                                        items.push(blocked_item(
                                            "permission_block",
                                            key,
                                            Some(block_id),
                                            Some(block_path),
                                            format!(
                                                "permission_block '{key}' blocked by assignment guardrail"
                                            ),
                                            other.to_string(),
                                        ));
                                        continue;
                                    }
                                }
                            }
                        }
                        let item_idx = items.len();
                        items.push(diff_item(
                            PlanAction::Update,
                            "permission_block",
                            key,
                            Some(block_id),
                            Some(block_path.clone()),
                            format!("update permission_block '{key}'"),
                        ));
                        repo::upsert_permission_block_in_tx(
                            tx,
                            repo::UpsertPermissionBlockParams {
                                id: block_id,
                                tenant_id: effective_tenant,
                                scope_mode: block.scope.mode.as_str(),
                                object_kind: object_kind_str.as_deref(),
                                object_type: block.scope.object_type.as_deref(),
                                object_id: block.scope.object_id,
                                group_id: resolved_group_id,
                                effect: &block.effect,
                                conditions: &conditions,
                            },
                            true,
                        )
                        .await?;
                        repo::sync_permission_block_actions_in_tx(tx, block_id, &action_ids)
                            .await?;
                        if defer_target_validation {
                            deferred_block_ids.insert(block_id);
                            deferred_object_block_checks.push(DeferredObjectBlockCheck {
                                key: key.to_string(),
                                block_id,
                                block_path,
                                effective_tenant,
                                create_req,
                                is_update: true,
                                ignored_role_ids,
                                item_idx,
                            });
                        }
                    }
                }
            }
            None => {
                new_manifest.permission_block_ids.push(block_id);
                let item_idx = items.len();
                items.push(diff_item(
                    PlanAction::Create,
                    "permission_block",
                    key,
                    Some(block_id),
                    Some(block_path.clone()),
                    format!("create permission_block '{key}'"),
                ));
                repo::upsert_permission_block_in_tx(
                    tx,
                    repo::UpsertPermissionBlockParams {
                        id: block_id,
                        tenant_id: effective_tenant,
                        scope_mode: block.scope.mode.as_str(),
                        object_kind: object_kind_str.as_deref(),
                        object_type: block.scope.object_type.as_deref(),
                        object_id: block.scope.object_id,
                        group_id: resolved_group_id,
                        effect: &block.effect,
                        conditions: &conditions,
                    },
                    false,
                )
                .await?;
                repo::sync_permission_block_actions_in_tx(tx, block_id, &action_ids).await?;
                if defer_target_validation {
                    deferred_block_ids.insert(block_id);
                    deferred_object_block_checks.push(DeferredObjectBlockCheck {
                        key: key.to_string(),
                        block_id,
                        block_path,
                        effective_tenant,
                        create_req,
                        is_update: false,
                        ignored_role_ids: Vec::new(),
                        item_idx,
                    });
                }
            }
        }
    }

    // ─── 7. Roles & Role Permission Blocks ───────────────────────────────────
    let mut resolved_role_ids_by_key: HashMap<String, Uuid> = HashMap::new();
    let mut resolved_role_ids_by_name: HashMap<String, Uuid> = HashMap::new();
    let mut deferred_role_guardrails: Vec<DeferredRoleGuardrailCheck> = Vec::new();

    for (idx, role) in spec.roles.iter().enumerate() {
        let key = role.key.trim();
        let name = role.name.trim();
        let role_id = role.resolved_id(tenant_id);
        let role_path = format!("$.roles[{idx}]");
        let structural_bad = has_blocked_path_prefix(&items, &role_path);

        resolved_role_ids_by_key.insert(key.to_string(), role_id);
        resolved_role_ids_by_name.insert(name.to_string(), role_id);

        if !check_protected_table_id(
            tx,
            role_id,
            "roles",
            "role",
            key,
            format!("{role_path}.id"),
            &mut items,
        )
        .await?
        {
            continue;
        }

        let mut desired_block_ids = Vec::with_capacity(role.permission_blocks.len());
        let mut block_missing = false;
        for (bidx, block_ref) in role.permission_blocks.iter().enumerate() {
            let trimmed = block_ref.trim();
            let resolved_bid = resolved_block_ids
                .get(trimmed)
                .copied()
                .or_else(|| Uuid::parse_str(trimmed).ok());
            let Some(bid) = resolved_bid else {
                items.push(blocked_item(
                    "role",
                    key,
                    Some(role_id),
                    Some(format!("{role_path}.permission_blocks[{bidx}]")),
                    format!("role '{key}' references unresolved permission_block '{block_ref}'"),
                    "reference a declared permission_block key or UUID",
                ));
                block_missing = true;
                continue;
            };
            match repo::find_permission_block_by_id_in_tx(tx, bid).await? {
                Some(b) if b.tenant_id == tenant_id => desired_block_ids.push(bid),
                Some(b) => {
                    items.push(blocked_item(
                        "role",
                        key,
                        Some(role_id),
                        Some(format!("{role_path}.permission_blocks[{bidx}]")),
                        format!("permission_block {bid} tenant mismatch"),
                        format!(
                            "block belongs to tenant {:?}, role belongs to {:?}",
                            b.tenant_id, tenant_id
                        ),
                    ));
                    block_missing = true;
                }
                None => {
                    items.push(blocked_item(
                        "role",
                        key,
                        Some(role_id),
                        Some(format!("{role_path}.permission_blocks[{bidx}]")),
                        format!("permission_block {bid} does not exist"),
                        "referenced permission_block was not found",
                    ));
                    block_missing = true;
                }
            }
        }
        if block_missing {
            continue;
        }
        desired_block_ids.sort_unstable();
        desired_block_ids.dedup();

        let by_id = repo::find_role_by_id_in_tx(tx, role_id).await?;
        let by_name = repo::find_role_by_name_in_tx(tx, tenant_id, name).await?;

        if let Some(ref row) = by_name {
            if row.id != role_id {
                items.push(blocked_item(
                    "role",
                    key,
                    Some(row.id),
                    Some(format!("{role_path}.name")),
                    format!("role name '{name}' already exists with id {}", row.id),
                    "existing role has a different ID",
                ));
                continue;
            }
        }

        match by_id {
            Some(ref row) if row.deleted_at.is_some() => {
                items.push(blocked_item(
                    "role",
                    key,
                    Some(role_id),
                    Some(role_path),
                    format!("role '{key}' is soft-deleted"),
                    "cannot reconcile against a soft-deleted role",
                ));
            }
            Some(ref row) if row.tenant_id != tenant_id => {
                items.push(blocked_item(
                    "role",
                    key,
                    Some(role_id),
                    Some(role_path),
                    format!("role '{key}' belongs to a different tenant"),
                    "cross-tenant role ID collision",
                ));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "role",
                    key,
                    Some(role_id),
                    Some(role_path),
                    format!("role '{key}' is protected"),
                    "cannot modify config- or system-managed role",
                ));
            }
            Some(ref row) => {
                let mut existing_blocks = repo::list_role_block_ids_in_tx(tx, role_id).await?;
                existing_blocks.sort_unstable();
                existing_blocks.dedup();
                let matches = row.name == name
                    && row.description == role.description
                    && existing_blocks == desired_block_ids;

                if row.managed_by.is_none() {
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "role",
                            key,
                            Some(role_id),
                            Some(role_path),
                            format!("role '{key}' unchanged"),
                        ));
                    } else {
                        items.push(blocked_item(
                            "role",
                            key,
                            Some(role_id),
                            Some(role_path),
                            format!("role '{key}' is API-managed and differs from spec"),
                            "will not overwrite role with managed_by = null",
                        ));
                    }
                } else {
                    new_manifest.role_ids.push(role_id);
                    let defer_role_guardrail = !structural_bad
                        && desired_block_ids
                            .iter()
                            .any(|bid| deferred_block_ids.contains(bid));
                    if !structural_bad && !defer_role_guardrail {
                        if let Err(err) = crate::guardrails::validate_role_permission_block_links(
                            &mut *tx,
                            role_id,
                            &desired_block_ids,
                        )
                        .await
                        {
                            match err {
                                AppError::Database(_) | AppError::Internal(_) => return Err(err),
                                other => {
                                    items.push(blocked_item(
                                        "role",
                                        key,
                                        Some(role_id),
                                        Some(role_path),
                                        format!("role '{key}' blocked by assignment guardrail"),
                                        other.to_string(),
                                    ));
                                    continue;
                                }
                            }
                        }
                    }
                    let item_idx = items.len();
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "role",
                            key,
                            Some(role_id),
                            Some(role_path.clone()),
                            format!("role '{key}' unchanged"),
                        ));
                    } else {
                        items.push(diff_item(
                            PlanAction::Update,
                            "role",
                            key,
                            Some(role_id),
                            Some(role_path.clone()),
                            format!("update role '{key}'"),
                        ));
                        if !structural_bad {
                            repo::upsert_role_in_tx(
                                tx,
                                role_id,
                                tenant_id,
                                name,
                                role.description.as_deref(),
                                true,
                            )
                            .await?;
                            repo::sync_role_blocks_in_tx(tx, role_id, &desired_block_ids).await?;
                        }
                    }
                    if defer_role_guardrail {
                        deferred_role_guardrails.push(DeferredRoleGuardrailCheck {
                            item_idx,
                            role_id,
                            key: key.to_string(),
                            role_path,
                            desired_block_ids,
                        });
                    }
                }
            }
            None => {
                new_manifest.role_ids.push(role_id);
                items.push(diff_item(
                    PlanAction::Create,
                    "role",
                    key,
                    Some(role_id),
                    Some(role_path),
                    format!("create role '{key}'"),
                ));
                if !structural_bad {
                    repo::upsert_role_in_tx(
                        tx,
                        role_id,
                        tenant_id,
                        name,
                        role.description.as_deref(),
                        false,
                    )
                    .await?;
                    repo::sync_role_blocks_in_tx(tx, role_id, &desired_block_ids).await?;
                }
            }
        }
    }

    // ─── 8. Tenant Default Member Roles ──────────────────────────────────────
    if let Some(tid) = tenant_id {
        for (idx, role_ref) in spec.auth.default_member_roles.iter().enumerate() {
            let trimmed = role_ref.trim();
            let path = format!("$.auth.default_member_roles[{idx}]");
            if has_blocked_path_prefix(&items, &path) {
                continue;
            }
            let role_id = resolved_role_ids_by_key
                .get(trimmed)
                .copied()
                .or_else(|| resolved_role_ids_by_name.get(trimmed).copied())
                .or_else(|| Uuid::parse_str(trimmed).ok());

            let Some(rid) = role_id else {
                items.push(blocked_item(
                    "default_member_role",
                    trimmed,
                    None,
                    Some(path),
                    format!("default_member_role '{trimmed}' could not be resolved"),
                    "role must be declared in spec.roles or supplied as a UUID",
                ));
                continue;
            };
            let role_row = repo::find_role_by_id_in_tx(tx, rid).await?;
            match role_row {
                Some(r) if r.deleted_at.is_none() && r.tenant_id == Some(tid) => {}
                Some(_) => {
                    items.push(blocked_item(
                        "default_member_role",
                        trimmed,
                        Some(rid),
                        Some(path),
                        format!(
                            "default_member_role {rid} belongs to another tenant or is deleted"
                        ),
                        "default member role must be live and belong to app.tenant_id",
                    ));
                    continue;
                }
                None => {
                    items.push(blocked_item(
                        "default_member_role",
                        trimmed,
                        Some(rid),
                        Some(path),
                        format!("default_member_role {rid} not found"),
                        "referenced role does not exist",
                    ));
                    continue;
                }
            }

            match repo::find_default_member_role_in_tx(tx, tid, rid).await? {
                Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                    items.push(blocked_item(
                        "default_member_role",
                        trimmed,
                        Some(rid),
                        Some(path),
                        format!("default_member_role '{trimmed}' is protected"),
                        "cannot modify config-managed default member role",
                    ));
                }
                Some(ref row) => {
                    if row.managed_by.as_deref() == Some(MANAGED_BY_APPSPEC) {
                        new_manifest.default_member_role_ids.push(rid);
                    }
                    items.push(diff_item(
                        PlanAction::Noop,
                        "default_member_role",
                        trimmed,
                        Some(rid),
                        Some(path),
                        format!("default member role '{trimmed}' unchanged"),
                    ));
                }
                None => {
                    new_manifest.default_member_role_ids.push(rid);
                    items.push(diff_item(
                        PlanAction::Create,
                        "default_member_role",
                        trimmed,
                        Some(rid),
                        Some(path),
                        format!("bind default member role '{trimmed}'"),
                    ));
                    repo::upsert_default_member_role_in_tx(tx, tid, rid).await?;
                }
            }
        }
    }
    let desired_default_role_ids: HashSet<Uuid> = if tenant_id.is_some() {
        spec.auth
            .default_member_roles
            .iter()
            .filter_map(|role_ref| {
                let trimmed = role_ref.trim();
                resolved_role_ids_by_key
                    .get(trimmed)
                    .copied()
                    .or_else(|| resolved_role_ids_by_name.get(trimmed).copied())
                    .or_else(|| Uuid::parse_str(trimmed).ok())
            })
            .collect()
    } else {
        HashSet::new()
    };

    // ─── 9. Role Assignments ─────────────────────────────────────────────────
    let mut deferred_ra_guardrails: Vec<DeferredRaGuardrailCheck> = Vec::new();
    for (idx, ra) in spec.role_assignments.iter().enumerate() {
        let key = ra.key.trim();
        let ra_id = ra.resolved_id(tenant_id);
        let ra_path = format!("$.role_assignments[{idx}]");
        if has_blocked_path_prefix(&items, &ra_path) {
            continue;
        }

        if !check_protected_table_id(
            tx,
            ra_id,
            "role_assignments",
            "role_assignment",
            key,
            format!("{ra_path}.id"),
            &mut items,
        )
        .await?
        {
            continue;
        }

        let role_ref = ra.role.trim();
        let role_id = resolved_role_ids_by_key
            .get(role_ref)
            .copied()
            .or_else(|| resolved_role_ids_by_name.get(role_ref).copied())
            .or_else(|| Uuid::parse_str(role_ref).ok());
        let Some(rid) = role_id else {
            items.push(blocked_item(
                "role_assignment",
                key,
                Some(ra_id),
                Some(format!("{ra_path}.role")),
                format!("role_assignment '{key}' references unresolved role '{role_ref}'"),
                "role must exist in spec.roles or be a UUID",
            ));
            continue;
        };

        let validate_req = CreateRoleAssignment {
            tenant_id,
            subject_kind: ra.subject_kind.clone(),
            subject_id: ra.subject_id,
            role_id: rid,
        };
        if let Err(err) =
            crate::authz::repo::validate_role_assignment_in_tx(tx, &validate_req).await
        {
            match err {
                AppError::Database(_) | AppError::Internal(_) => return Err(err),
                other => {
                    items.push(blocked_item(
                        "role_assignment",
                        key,
                        Some(ra_id),
                        Some(ra_path),
                        format!("role_assignment '{key}' failed validation/guardrails"),
                        other.to_string(),
                    ));
                    continue;
                }
            }
        }

        match repo::find_role_assignment_by_id_in_tx(tx, ra_id).await? {
            Some(ref row) if row.tenant_id != tenant_id => {
                items.push(blocked_item(
                    "role_assignment",
                    key,
                    Some(ra_id),
                    Some(ra_path),
                    format!("role_assignment '{key}' belongs to a different tenant"),
                    "cross-tenant role_assignment ID collision",
                ));
            }
            Some(ref row) if is_protected_managed_by(row.managed_by.as_deref()) => {
                items.push(blocked_item(
                    "role_assignment",
                    key,
                    Some(ra_id),
                    Some(ra_path),
                    format!("role_assignment '{key}' is protected"),
                    "cannot modify config- or system-managed role_assignment",
                ));
            }
            Some(ref row) => {
                let matches = row.tenant_id == tenant_id
                    && row.subject_kind == ra.subject_kind
                    && row.subject_id == ra.subject_id
                    && row.role_id == rid;
                if row.managed_by.is_none() {
                    if matches {
                        let item_idx = items.len();
                        items.push(diff_item(
                            PlanAction::Noop,
                            "role_assignment",
                            key,
                            Some(ra_id),
                            Some(ra_path.clone()),
                            format!("role_assignment '{key}' unchanged"),
                        ));
                        if !deferred_block_ids.is_empty() {
                            deferred_ra_guardrails.push(DeferredRaGuardrailCheck {
                                item_idx,
                                ra_id,
                                key: key.to_string(),
                                ra_path,
                                subject_kind: ra.subject_kind.clone(),
                                subject_id: ra.subject_id,
                                role_id: rid,
                            });
                        }
                    } else {
                        items.push(blocked_item(
                            "role_assignment",
                            key,
                            Some(ra_id),
                            Some(ra_path),
                            format!("role_assignment '{key}' is API-managed and differs from spec"),
                            "will not overwrite role_assignment with managed_by = null",
                        ));
                    }
                } else {
                    new_manifest.role_assignment_ids.push(ra_id);
                    let item_idx = items.len();
                    if matches {
                        items.push(diff_item(
                            PlanAction::Noop,
                            "role_assignment",
                            key,
                            Some(ra_id),
                            Some(ra_path.clone()),
                            format!("role_assignment '{key}' unchanged"),
                        ));
                    } else {
                        items.push(diff_item(
                            PlanAction::Update,
                            "role_assignment",
                            key,
                            Some(ra_id),
                            Some(ra_path.clone()),
                            format!("update role_assignment '{key}'"),
                        ));
                        repo::upsert_role_assignment_in_tx(
                            tx,
                            ra_id,
                            tenant_id,
                            &ra.subject_kind,
                            ra.subject_id,
                            rid,
                            true,
                        )
                        .await?;
                    }
                    if !deferred_block_ids.is_empty() {
                        deferred_ra_guardrails.push(DeferredRaGuardrailCheck {
                            item_idx,
                            ra_id,
                            key: key.to_string(),
                            ra_path,
                            subject_kind: ra.subject_kind.clone(),
                            subject_id: ra.subject_id,
                            role_id: rid,
                        });
                    }
                }
            }
            None => {
                new_manifest.role_assignment_ids.push(ra_id);
                let item_idx = items.len();
                items.push(diff_item(
                    PlanAction::Create,
                    "role_assignment",
                    key,
                    Some(ra_id),
                    Some(ra_path.clone()),
                    format!("create role_assignment '{key}'"),
                ));
                repo::upsert_role_assignment_in_tx(
                    tx,
                    ra_id,
                    tenant_id,
                    &ra.subject_kind,
                    ra.subject_id,
                    rid,
                    false,
                )
                .await?;
                if !deferred_block_ids.is_empty() {
                    deferred_ra_guardrails.push(DeferredRaGuardrailCheck {
                        item_idx,
                        ra_id,
                        key: key.to_string(),
                        ra_path,
                        subject_kind: ra.subject_kind.clone(),
                        subject_id: ra.subject_id,
                        role_id: rid,
                    });
                }
            }
        }
    }

    // ─── 9b. Deferred Object-Target & Guardrail Validation ───────────────────
    // All roles and role_assignments are now staged in `protected_object_ids`.
    for entry in deferred_object_block_checks {
        if let Err(err) = crate::authz::repo::validate_permission_block_input_on_connection(
            &mut *tx,
            &entry.create_req,
        )
        .await
        {
            match err {
                AppError::Database(_) | AppError::Internal(_) => return Err(err),
                other => {
                    items[entry.item_idx] = blocked_item(
                        "permission_block",
                        &entry.key,
                        Some(entry.block_id),
                        Some(entry.block_path),
                        format!(
                            "permission_block '{}' failed applicability/scope validation",
                            entry.key
                        ),
                        other.to_string(),
                    );
                    new_manifest
                        .permission_block_ids
                        .retain(|id| *id != entry.block_id);
                    continue;
                }
            }
        }

        if let (Some(expected_tid), Some(object_id)) =
            (entry.effective_tenant, entry.create_req.object_id)
        {
            if let Some(identity) =
                crate::protected_objects::lookup_on_connection(&mut *tx, object_id).await?
            {
                if identity.tenant_id != Some(expected_tid) {
                    items[entry.item_idx] = blocked_item(
                        "permission_block",
                        &entry.key,
                        Some(entry.block_id),
                        Some(format!("{}.scope.object_id", entry.block_path)),
                        format!(
                            "permission_block '{}' object_id {object_id} belongs to a different tenant",
                            entry.key
                        ),
                        "cross-tenant object scope is forbidden",
                    );
                    new_manifest
                        .permission_block_ids
                        .retain(|id| *id != entry.block_id);
                    continue;
                }
            }
        }

        if entry.is_update {
            if let Err(err) = crate::guardrails::validate_permission_block_update(
                &mut *tx,
                entry.block_id,
                &entry.create_req,
                &entry.ignored_role_ids,
            )
            .await
            {
                match err {
                    AppError::Database(_) | AppError::Internal(_) => return Err(err),
                    other => {
                        items[entry.item_idx] = blocked_item(
                            "permission_block",
                            &entry.key,
                            Some(entry.block_id),
                            Some(entry.block_path),
                            format!(
                                "permission_block '{}' blocked by assignment guardrail",
                                entry.key
                            ),
                            other.to_string(),
                        );
                        new_manifest
                            .permission_block_ids
                            .retain(|id| *id != entry.block_id);
                    }
                }
            }
        }
    }

    for entry in deferred_role_guardrails {
        if let Err(err) = crate::guardrails::validate_role_permission_block_links(
            &mut *tx,
            entry.role_id,
            &entry.desired_block_ids,
        )
        .await
        {
            match err {
                AppError::Database(_) | AppError::Internal(_) => return Err(err),
                other => {
                    items[entry.item_idx] = blocked_item(
                        "role",
                        &entry.key,
                        Some(entry.role_id),
                        Some(entry.role_path),
                        format!("role '{}' blocked by assignment guardrail", entry.key),
                        other.to_string(),
                    );
                    new_manifest.role_ids.retain(|id| *id != entry.role_id);
                }
            }
        }
    }

    for entry in deferred_ra_guardrails {
        if let Err(err) = crate::guardrails::validate_role_assignment_on_connection(
            &mut *tx,
            tenant_id,
            entry.subject_kind.clone(),
            entry.subject_id,
            entry.role_id,
        )
        .await
        {
            match err {
                AppError::Database(_) | AppError::Internal(_) => return Err(err),
                other => {
                    items[entry.item_idx] = blocked_item(
                        "role_assignment",
                        &entry.key,
                        Some(entry.ra_id),
                        Some(entry.ra_path),
                        format!(
                            "role_assignment '{}' failed validation/guardrails",
                            entry.key
                        ),
                        other.to_string(),
                    );
                    new_manifest
                        .role_assignment_ids
                        .retain(|id| *id != entry.ra_id);
                }
            }
        }
    }

    // ─── 10. Removals (previously appspec-managed items absent from new spec) ─
    let desired_object_target_ids: HashSet<Uuid> = spec
        .permission_blocks
        .iter()
        .filter(|b| b.scope.mode == ScopeMode::Object)
        .filter_map(|b| b.scope.object_id)
        .collect();
    let mut desired_retained_block_ids = desired_block_ids.clone();
    for role in &spec.roles {
        for block_ref in &role.permission_blocks {
            let trimmed = block_ref.trim();
            if let Some(bid) = resolved_block_ids
                .get(trimmed)
                .copied()
                .or_else(|| Uuid::parse_str(trimmed).ok())
            {
                desired_retained_block_ids.insert(bid);
            }
        }
    }
    plan_and_stage_removals(
        tx,
        tenant_id,
        allow_destructive,
        &prev_manifest,
        &desired_assignment_ids,
        &desired_role_ids,
        &desired_block_ids,
        &desired_retained_block_ids,
        &desired_group_ids,
        &desired_profile_ids,
        &desired_action_ids,
        &desired_rule_ids,
        &desired_default_role_ids,
        &desired_endpoint_ids,
        &desired_object_target_ids,
        &mut items,
    )
    .await?;

    dedup_manifest(&mut new_manifest);

    let mut creates = 0usize;
    let mut updates = 0usize;
    let mut noops = 0usize;
    let mut removes = 0usize;
    let mut blocked = 0usize;
    for item in &items {
        match item.action {
            PlanAction::Create => creates += 1,
            PlanAction::Update => updates += 1,
            PlanAction::Noop => noops += 1,
            PlanAction::Remove => removes += 1,
            PlanAction::BlockedIncompatible => blocked += 1,
        }
    }

    let spec_changed = existing
        .as_ref()
        .is_some_and(|prev| prev.spec_sha256 != spec_sha256);
    let metadata_changed = existing.as_ref().is_some_and(|prev| {
        serde_json::from_value::<AppSpecV1>(prev.spec.clone())
            .ok()
            .is_some_and(|p| {
                p.schema_version != spec.schema_version
                    || p.app != spec.app
                    || p.capabilities != spec.capabilities
                    || p.auth.required_oauth_providers != spec.auth.required_oauth_providers
                    || p.secrets != spec.secrets
            })
    });
    if metadata_changed || (creates == 0 && updates == 0 && removes == 0 && spec_changed) {
        items.push(diff_item(
            PlanAction::Update,
            "appspec",
            &spec.app.key,
            Some(spec.app.id),
            Some("$".to_string()),
            "update appspec document metadata",
        ));
        updates += 1;
    }

    let has_changes = creates > 0 || updates > 0 || removes > 0 || spec_changed;
    let compatible = blocked == 0 && revision_matches;
    let target_revision = if existing.is_none() || has_changes {
        current_revision + 1
    } else {
        current_revision
    };

    let plan = AppSpecPlan {
        app_id: spec.app.id,
        app_key: spec.app.key.clone(),
        tenant_id,
        environment: spec.app.environment.as_str().to_string(),
        current_revision,
        target_revision,
        revision_matches,
        compatible,
        has_changes,
        creates,
        updates,
        noops,
        removes,
        blocked,
        items,
        spec_sha256: spec_sha256.to_string(),
    };

    Ok((plan, new_manifest))
}

#[allow(clippy::too_many_arguments)]
async fn plan_and_stage_removals(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    allow_destructive: bool,
    prev: &ManagedObjectsManifest,
    desired_assignment_ids: &HashSet<Uuid>,
    desired_role_ids: &HashSet<Uuid>,
    desired_block_ids: &HashSet<Uuid>,
    desired_retained_block_ids: &HashSet<Uuid>,
    desired_group_ids: &HashSet<Uuid>,
    desired_profile_ids: &HashSet<Uuid>,
    desired_action_ids: &HashSet<Uuid>,
    desired_rule_ids: &HashSet<Uuid>,
    desired_default_role_ids: &HashSet<Uuid>,
    desired_endpoint_ids: &HashSet<Uuid>,
    desired_object_target_ids: &HashSet<Uuid>,
    items: &mut Vec<PlanDiffItem>,
) -> Result<(), AppError> {
    let mut actually_removed_endpoint_ids = Vec::new();
    for &id in &prev.api_endpoint_ids {
        if desired_endpoint_ids.contains(&id) {
            continue;
        }
        let Some(row) = repo::find_api_endpoint_by_id_in_tx(tx, id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "api_endpoint",
                &row.key,
                Some(id),
                None,
                format!("cannot remove non-appspec api_endpoint '{}'", row.key),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if desired_object_target_ids.contains(&id) {
            items.push(blocked_item(
                "api_endpoint",
                &row.key,
                Some(id),
                None,
                format!(
                    "cannot remove api_endpoint '{}': still referenced by a permission_block in spec",
                    row.key
                ),
                "remove or retarget the object-scoped permission_block referencing this api_endpoint",
            ));
            continue;
        }
        let closure = expand_deletion_closure_in_tx(
            tx,
            DeletionSeeds {
                endpoint_ids: vec![id],
                ..Default::default()
            },
        )
        .await?;
        if push_transitive_cascade_blocked(
            items,
            "api_endpoint",
            &row.key,
            id,
            &closure,
            desired_retained_block_ids,
            desired_assignment_ids,
            None,
        ) {
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "api_endpoint",
                &row.key,
                Some(id),
                None,
                format!("removal of api_endpoint '{}' blocked", row.key),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_api_endpoint_in_tx(tx, id).await?;
        actually_removed_endpoint_ids.push(id);
        items.push(diff_item(
            PlanAction::Remove,
            "api_endpoint",
            &row.key,
            Some(id),
            None,
            format!("remove api_endpoint '{}'", row.key),
        ));
    }

    let removed_assignment_ids: Vec<Uuid> = prev
        .role_assignment_ids
        .iter()
        .copied()
        .filter(|id| !desired_assignment_ids.contains(id))
        .collect();
    let mut actually_removed_assignment_ids = Vec::new();
    for &id in &removed_assignment_ids {
        let Some(row) = repo::find_role_assignment_by_id_in_tx(tx, id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "role_assignment",
                id.to_string(),
                Some(id),
                None,
                format!("cannot remove non-appspec role_assignment {id}"),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if desired_object_target_ids.contains(&id) {
            items.push(blocked_item(
                "role_assignment",
                id.to_string(),
                Some(id),
                None,
                format!(
                    "cannot remove role_assignment '{id}': still referenced by a permission_block in spec"
                ),
                "remove any permission_block targeting this role_assignment before removing it",
            ));
            continue;
        }
        let closure = expand_deletion_closure_in_tx(
            tx,
            DeletionSeeds {
                assignment_ids: vec![id],
                ..Default::default()
            },
        )
        .await?;
        if push_transitive_cascade_blocked(
            items,
            "role_assignment",
            &id.to_string(),
            id,
            &closure,
            desired_retained_block_ids,
            desired_assignment_ids,
            Some(id),
        ) {
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "role_assignment",
                id.to_string(),
                Some(id),
                None,
                format!("removal of role_assignment {id} blocked"),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_role_assignment_in_tx(tx, id).await?;
        actually_removed_assignment_ids.push(id);
        items.push(diff_item(
            PlanAction::Remove,
            "role_assignment",
            id.to_string(),
            Some(id),
            None,
            format!("remove role_assignment {id}"),
        ));
    }

    let mut removed_default_role_ids: HashSet<Uuid> = HashSet::new();
    if let Some(tid) = tenant_id {
        for &role_id in &prev.default_member_role_ids {
            if desired_default_role_ids.contains(&role_id) {
                continue;
            }
            let Some(row) = repo::find_default_member_role_in_tx(tx, tid, role_id).await? else {
                continue;
            };
            if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
                items.push(blocked_item(
                    "default_member_role",
                    role_id.to_string(),
                    Some(role_id),
                    None,
                    format!("cannot remove non-appspec default_member_role {role_id}"),
                    "row is not managed by AppSpec",
                ));
                continue;
            }
            removed_default_role_ids.insert(role_id);
            if !allow_destructive {
                items.push(blocked_item(
                    "default_member_role",
                    role_id.to_string(),
                    Some(role_id),
                    None,
                    format!("removal of default_member_role {role_id} blocked"),
                    "removal requires allowDestructive: true",
                ));
                continue;
            }
            repo::delete_appspec_default_member_role_in_tx(tx, tid, role_id).await?;
            items.push(diff_item(
                PlanAction::Remove,
                "default_member_role",
                role_id.to_string(),
                Some(role_id),
                None,
                format!("remove default member role {role_id}"),
            ));
        }
    }

    let removed_role_ids: Vec<Uuid> = prev
        .role_ids
        .iter()
        .copied()
        .filter(|id| !desired_role_ids.contains(id))
        .collect();
    let mut actually_removed_role_ids = Vec::new();
    for &role_id in &removed_role_ids {
        let Some(row) = repo::find_role_by_id_in_tx(tx, role_id).await? else {
            continue;
        };
        if row.deleted_at.is_some() {
            continue;
        }
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "role",
                &row.name,
                Some(role_id),
                None,
                format!("cannot remove non-appspec role '{}'", row.name),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if desired_object_target_ids.contains(&role_id) {
            items.push(blocked_item(
                "role",
                &row.name,
                Some(role_id),
                None,
                format!(
                    "cannot remove role '{}': still referenced by a permission_block in spec",
                    row.name
                ),
                "remove or retarget the object-scoped permission_block referencing this role",
            ));
            continue;
        }
        let ignored_default_tid = if removed_default_role_ids.contains(&role_id) {
            tenant_id
        } else {
            None
        };
        if repo::role_has_external_references_in_tx(
            tx,
            role_id,
            &actually_removed_assignment_ids,
            ignored_default_tid,
        )
        .await?
        {
            items.push(blocked_item(
                "role",
                &row.name,
                Some(role_id),
                None,
                format!("cannot remove role '{}': live assignments exist", row.name),
                "role still has active role assignments or default member role bindings",
            ));
            continue;
        }
        let closure = expand_deletion_closure_in_tx(
            tx,
            DeletionSeeds {
                role_ids: vec![role_id],
                ..Default::default()
            },
        )
        .await?;
        if push_transitive_cascade_blocked(
            items,
            "role",
            &row.name,
            role_id,
            &closure,
            desired_retained_block_ids,
            desired_assignment_ids,
            None,
        ) {
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "role",
                &row.name,
                Some(role_id),
                None,
                format!("removal of role '{}' blocked", row.name),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_role_in_tx(tx, role_id).await?;
        actually_removed_role_ids.push(role_id);
        items.push(diff_item(
            PlanAction::Remove,
            "role",
            &row.name,
            Some(role_id),
            None,
            format!("remove role '{}'", row.name),
        ));
    }

    let removed_block_ids: Vec<Uuid> = prev
        .permission_block_ids
        .iter()
        .copied()
        .filter(|id| !desired_block_ids.contains(id))
        .collect();
    let mut actually_removed_block_ids = Vec::new();
    for &block_id in &removed_block_ids {
        let Some(row) = repo::find_permission_block_by_id_in_tx(tx, block_id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "permission_block",
                block_id.to_string(),
                Some(block_id),
                None,
                format!("cannot remove non-appspec permission_block {block_id}"),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if repo::permission_block_has_external_references_in_tx(
            tx,
            block_id,
            &actually_removed_role_ids,
        )
        .await?
        {
            items.push(blocked_item(
                "permission_block",
                block_id.to_string(),
                Some(block_id),
                None,
                format!("cannot remove permission_block {block_id}: still referenced"),
                "permission_block is still linked to a role or direct policy",
            ));
            continue;
        }
        let closure = expand_deletion_closure_in_tx(
            tx,
            DeletionSeeds {
                block_ids: vec![block_id],
                ..Default::default()
            },
        )
        .await?;
        if push_transitive_cascade_blocked(
            items,
            "permission_block",
            &block_id.to_string(),
            block_id,
            &closure,
            desired_retained_block_ids,
            desired_assignment_ids,
            None,
        ) {
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "permission_block",
                block_id.to_string(),
                Some(block_id),
                None,
                format!("removal of permission_block {block_id} blocked"),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_permission_block_in_tx(tx, block_id).await?;
        actually_removed_block_ids.push(block_id);
        items.push(diff_item(
            PlanAction::Remove,
            "permission_block",
            block_id.to_string(),
            Some(block_id),
            None,
            format!("remove permission_block {block_id}"),
        ));
    }

    let removed_group_ids: Vec<Uuid> = prev
        .object_group_ids
        .iter()
        .copied()
        .filter(|id| !desired_group_ids.contains(id))
        .collect();
    let mut actually_removed_group_ids = Vec::new();
    for &group_id in &removed_group_ids {
        let Some(row) = repo::find_object_group_by_id_in_tx(tx, group_id).await? else {
            continue;
        };
        if row.deleted_at.is_some() {
            continue;
        }
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "object_group",
                &row.name,
                Some(group_id),
                None,
                format!("cannot remove non-appspec object_group '{}'", row.name),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if desired_object_target_ids.contains(&group_id) {
            items.push(blocked_item(
                "object_group",
                &row.name,
                Some(group_id),
                None,
                format!(
                    "cannot remove object_group '{}': still referenced by a permission_block in spec",
                    row.name
                ),
                "remove or retarget the object-scoped permission_block referencing this object_group",
            ));
            continue;
        }
        if repo::object_group_has_external_references_in_tx(
            tx,
            group_id,
            &removed_group_ids,
            &actually_removed_block_ids,
        )
        .await?
        {
            items.push(blocked_item(
                "object_group",
                &row.name,
                Some(group_id),
                None,
                format!(
                    "cannot remove object_group '{}': live references exist",
                    row.name
                ),
                "object_group still has members, child groups, or permission blocks",
            ));
            continue;
        }
        let closure = expand_deletion_closure_in_tx(
            tx,
            DeletionSeeds {
                group_ids: vec![group_id],
                ..Default::default()
            },
        )
        .await?;
        if push_transitive_cascade_blocked(
            items,
            "object_group",
            &row.name,
            group_id,
            &closure,
            desired_retained_block_ids,
            desired_assignment_ids,
            None,
        ) {
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "object_group",
                &row.name,
                Some(group_id),
                None,
                format!("removal of object_group '{}' blocked", row.name),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_object_group_in_tx(tx, group_id).await?;
        actually_removed_group_ids.push(group_id);
        items.push(diff_item(
            PlanAction::Remove,
            "object_group",
            &row.name,
            Some(group_id),
            None,
            format!("remove object_group '{}'", row.name),
        ));
    }

    let mut purged_object_ids = Vec::with_capacity(
        actually_removed_endpoint_ids.len()
            + actually_removed_role_ids.len()
            + actually_removed_group_ids.len(),
    );
    purged_object_ids.extend_from_slice(&actually_removed_endpoint_ids);
    purged_object_ids.extend_from_slice(&actually_removed_role_ids);
    purged_object_ids.extend_from_slice(&actually_removed_group_ids);
    if !purged_object_ids.is_empty() {
        crate::authz::repo::purge_authz_references_for_ids(tx, &purged_object_ids).await?;
    }

    for &rule_id in &prev.action_assignment_rule_ids {
        if desired_rule_ids.contains(&rule_id) {
            continue;
        }
        let Some(row) = repo::find_assignment_rule_by_id_in_tx(tx, rule_id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "action_assignment_rule",
                rule_id.to_string(),
                Some(rule_id),
                None,
                format!("cannot remove non-appspec action_assignment_rule {rule_id}"),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "action_assignment_rule",
                rule_id.to_string(),
                Some(rule_id),
                None,
                format!("removal of action_assignment_rule {rule_id} blocked"),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_assignment_rule_in_tx(tx, rule_id).await?;
        items.push(diff_item(
            PlanAction::Remove,
            "action_assignment_rule",
            rule_id.to_string(),
            Some(rule_id),
            None,
            format!("remove action_assignment_rule {rule_id}"),
        ));
    }

    for &action_id in &prev.action_ids {
        if desired_action_ids.contains(&action_id) {
            continue;
        }
        let Some(row) = repo::find_action_by_id_in_tx(tx, action_id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "action",
                &row.name,
                Some(action_id),
                None,
                format!("cannot remove non-appspec action '{}'", row.name),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        if repo::action_has_external_references_in_tx(tx, action_id, &actually_removed_block_ids)
            .await?
        {
            items.push(blocked_item(
                "action",
                &row.name,
                Some(action_id),
                None,
                format!("cannot remove action '{}': still referenced", row.name),
                "action is still referenced by permission blocks or credential limits",
            ));
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "action",
                &row.name,
                Some(action_id),
                None,
                format!("removal of action '{}' blocked", row.name),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_action_in_tx(tx, action_id).await?;
        items.push(diff_item(
            PlanAction::Remove,
            "action",
            &row.name,
            Some(action_id),
            None,
            format!("remove action '{}'", row.name),
        ));
    }

    for &profile_id in &prev.profile_ids {
        if desired_profile_ids.contains(&profile_id) {
            continue;
        }
        let Some(row) = repo::find_profile_by_id_in_tx(tx, profile_id).await? else {
            continue;
        };
        if row.managed_by.as_deref() != Some(MANAGED_BY_APPSPEC) {
            items.push(blocked_item(
                "collection",
                &row.kind,
                Some(profile_id),
                None,
                format!("cannot remove non-appspec collection '{}'", row.kind),
                "row is not managed by AppSpec",
            ));
            continue;
        }
        let live_count =
            repo::count_live_resources_for_kind_in_tx(tx, tenant_id, &row.kind).await?;
        if live_count > 0 {
            items.push(PlanDiffItem {
                action: PlanAction::BlockedIncompatible,
                resource_kind: "collection".to_string(),
                key: row.kind.clone(),
                target_id: Some(profile_id),
                path: None,
                summary: format!(
                    "cannot remove collection '{}': {live_count} live resource(s) exist",
                    row.kind
                ),
                reason: Some(
                    "delete or migrate live resources before removing collection".to_string(),
                ),
                affected_count: Some(live_count),
                sample_ids: Vec::new(),
            });
            continue;
        }
        if repo::has_any_resource_fk_ref_to_profile_in_tx(tx, profile_id).await? {
            items.push(blocked_item(
                "collection",
                &row.kind,
                Some(profile_id),
                None,
                format!(
                    "cannot remove collection '{}': resource tombstones still reference profile",
                    row.kind
                ),
                "purge tombstoned resources referencing this profile before deleting it",
            ));
            continue;
        }
        if !allow_destructive {
            items.push(blocked_item(
                "collection",
                &row.kind,
                Some(profile_id),
                None,
                format!("removal of collection '{}' blocked", row.kind),
                "removal requires allowDestructive: true",
            ));
            continue;
        }
        repo::delete_appspec_profile_in_tx(tx, profile_id).await?;
        items.push(diff_item(
            PlanAction::Remove,
            "collection",
            &row.kind,
            Some(profile_id),
            None,
            format!("remove collection '{}'", row.kind),
        ));
    }

    Ok(())
}

fn normalize_json_obj(val: Option<&Value>) -> Value {
    match val {
        Some(v) if !v.is_null() => v.clone(),
        _ => json!({}),
    }
}

fn dedup_manifest(m: &mut ManagedObjectsManifest) {
    for vec in [
        &mut m.profile_ids,
        &mut m.profile_version_ids,
        &mut m.action_ids,
        &mut m.action_assignment_rule_ids,
        &mut m.object_group_ids,
        &mut m.permission_block_ids,
        &mut m.role_ids,
        &mut m.role_assignment_ids,
        &mut m.default_member_role_ids,
        &mut m.api_endpoint_ids,
    ] {
        vec.sort_unstable();
        vec.dedup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_v1_schema_matches_the_frozen_artifact_and_compiles() {
        let generated = v1_json_schema().expect("generate appspec schema");
        let committed: Value =
            serde_json::from_str(include_str!("../../api/v1/appspec.schema.json"))
                .expect("committed appspec schema");
        assert_eq!(generated, committed);
        jsonschema::JSONSchema::compile(&committed).expect("compile appspec schema");
    }
}

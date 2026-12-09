//! Backend-neutral repository facade for `AppSpec v1`.
//!
//! Native SQL lives strictly inside private `postgres` and `sqlite` modules
//! per `scripts/check-db-boundary.sh`.

mod postgres;
mod sqlite;

use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    db::{Database, DbTransaction},
    error::AppError,
    models::enums::{Effect, EntityKind, EntityStatus, ObjectKind, SubjectKind},
};

use super::model::{AppSpecState, ManagedObjectsManifest};

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct AppSpecRow {
    pub app_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub app_key: String,
    pub environment: String,
    pub current_revision: i64,
    pub current_spec: Value,
    pub spec_sha256: String,
    pub managed_objects: Value,
    pub created_by: Option<Uuid>,
    pub updated_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AppSpecRow {
    pub(super) fn into_state(self) -> Result<AppSpecState, AppError> {
        let managed_objects = serde_json::from_value::<ManagedObjectsManifest>(
            self.managed_objects,
        )
        .map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "stored appspecs.managed_objects is invalid: {e}"
            ))
        })?;
        Ok(AppSpecState {
            app_id: self.app_id,
            tenant_id: self.tenant_id,
            app_key: self.app_key,
            environment: self.environment,
            current_revision: self.current_revision,
            spec: self.current_spec,
            spec_sha256: self.spec_sha256,
            managed_objects,
            created_by: self.created_by,
            updated_by: self.updated_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct AppSpecReceiptRow {
    pub request_sha256: String,
    pub response: Value,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ProfileRow {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub object_kind: String,
    pub kind: String,
    pub key: String,
    pub display_name: String,
    pub description: Option<String>,
    pub status: String,
    pub enforced: bool,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ProfileVersionRow {
    pub id: Uuid,
    pub json_schema: Value,
    pub ui_schema: Value,
    pub status: String,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct LiveResourceRow {
    pub id: Uuid,
    pub attributes: Value,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ActionRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ActionApplicabilityRow {
    pub object_kind: String,
    pub object_type: Option<String>,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct AssignmentRuleRow {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub entity_kind: EntityKind,
    pub action_name: String,
    pub object_kind: ObjectKind,
    pub object_type: Option<String>,
    pub decision: String,
    pub is_absolute: bool,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ObjectGroupRow {
    pub id: Uuid,
    pub name: String,
    pub tenant_id: Option<Uuid>,
    pub description: Option<String>,
    pub status: String,
    pub attributes: Value,
    pub deleted_at: Option<DateTime<Utc>>,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct PermissionBlockRow {
    #[allow(dead_code)]
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub scope_mode: String,
    pub object_kind: Option<String>,
    pub object_type: Option<String>,
    pub object_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    pub effect: Effect,
    pub conditions: Value,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct RoleRow {
    pub id: Uuid,
    pub name: String,
    pub tenant_id: Option<Uuid>,
    pub description: Option<String>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct RoleAssignmentRow {
    #[allow(dead_code)]
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub subject_kind: SubjectKind,
    pub subject_id: Uuid,
    pub role_id: Uuid,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct DefaultMemberRoleRow {
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct ApiEndpointRow {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub method: String,
    pub path: String,
    pub operation_kind: String,
    pub graphql: String,
    pub auth_mode: String,
    pub service_entity_id: Option<Uuid>,
    pub variables_mapping: Value,
    pub request_schema: Value,
    pub response_mapping: Value,
    pub status: String,
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct EntityRow {
    #[allow(dead_code)]
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub status: EntityStatus,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct SubjectRefRow {
    pub subject_kind: SubjectKind,
    pub subject_id: Uuid,
}

pub(super) struct UpsertAppSpecParams<'a> {
    pub app_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub app_key: &'a str,
    pub environment: &'a str,
    pub current_revision: i64,
    pub current_spec: &'a Value,
    pub spec_sha256: &'a str,
    pub managed_objects: &'a Value,
    pub actor_id: Option<Uuid>,
}

pub(super) struct UpsertProfileParams<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub object_kind: &'a str,
    pub kind: &'a str,
    pub key: &'a str,
    pub display_name: &'a str,
    pub description: Option<&'a str>,
    pub status: &'a str,
    pub enforced: bool,
}

pub(super) struct UpsertProfileVersionParams<'a> {
    pub id: Uuid,
    pub profile_id: Uuid,
    pub version: i32,
    pub json_schema: &'a Value,
    pub ui_schema: &'a Value,
    pub status: &'a str,
}

pub(super) struct UpsertAssignmentRuleParams<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub entity_kind: &'a EntityKind,
    pub action_name: &'a str,
    pub object_kind: ObjectKind,
    pub object_type: Option<&'a str>,
    pub decision: &'a str,
    pub is_absolute: bool,
}

pub(super) struct UpsertPermissionBlockParams<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub scope_mode: &'a str,
    pub object_kind: Option<&'a str>,
    pub object_type: Option<&'a str>,
    pub object_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    pub effect: &'a Effect,
    pub conditions: &'a Value,
}

pub(super) struct UpsertApiEndpointParams<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub key: &'a str,
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub method: &'a str,
    pub path: &'a str,
    pub operation_kind: &'a str,
    pub graphql: &'a str,
    pub auth_mode: &'a str,
    pub service_entity_id: Option<Uuid>,
    pub variables_mapping: &'a Value,
    pub request_schema: &'a Value,
    pub response_mapping: &'a Value,
    pub status: &'a str,
    pub actor_id: Option<Uuid>,
}

pub(super) async fn lock_key(tx: &mut DbTransaction<'_>, key: &str) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::lock_key(conn, key).await,
        DbTransaction::Sqlite(_) => Ok(()),
    }
}

pub(super) async fn find_receipt(
    pool: &Database,
    actor_id: Uuid,
    request_id: Uuid,
) -> Result<Option<AppSpecReceiptRow>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::find_receipt(pool, actor_id, request_id).await,
        Database::Sqlite(db) => sqlite::find_receipt(&db.pool, actor_id, request_id).await,
    }
}

pub(super) async fn find_receipt_in_tx(
    tx: &mut DbTransaction<'_>,
    actor_id: Uuid,
    request_id: Uuid,
) -> Result<Option<AppSpecReceiptRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_receipt(&mut **conn, actor_id, request_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_receipt(&mut **conn, actor_id, request_id).await
        }
    }
}

pub(super) async fn record_receipt_in_tx(
    tx: &mut DbTransaction<'_>,
    actor_id: Uuid,
    request_id: Uuid,
    app_id: Uuid,
    request_sha256: &str,
    response: &Value,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::record_receipt(conn, actor_id, request_id, app_id, request_sha256, response)
                .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::record_receipt(conn, actor_id, request_id, app_id, request_sha256, response)
                .await
        }
    }
}

pub(super) async fn get_appspec_by_app_id(
    pool: &Database,
    app_id: Uuid,
) -> Result<Option<AppSpecState>, AppError> {
    let row = match pool {
        Database::Postgres(pool) => postgres::get_appspec_by_app_id(pool, app_id).await?,
        Database::Sqlite(db) => sqlite::get_appspec_by_app_id(&db.pool, app_id).await?,
    };
    row.map(AppSpecRow::into_state).transpose()
}

pub(super) async fn get_appspec_by_tenant(
    pool: &Database,
    tenant_id: Option<Uuid>,
) -> Result<Option<AppSpecState>, AppError> {
    let row = match pool {
        Database::Postgres(pool) => postgres::get_appspec_by_tenant(pool, tenant_id).await?,
        Database::Sqlite(db) => sqlite::get_appspec_by_tenant(&db.pool, tenant_id).await?,
    };
    row.map(AppSpecRow::into_state).transpose()
}

pub(super) async fn get_appspec_by_app_id_in_tx(
    tx: &mut DbTransaction<'_>,
    app_id: Uuid,
) -> Result<Option<AppSpecState>, AppError> {
    let row = match tx {
        DbTransaction::Postgres(conn) => postgres::lock_appspec_by_app_id(conn, app_id).await?,
        DbTransaction::Sqlite(conn) => sqlite::get_appspec_by_app_id(&mut **conn, app_id).await?,
    };
    row.map(AppSpecRow::into_state).transpose()
}

pub(super) async fn get_appspec_by_tenant_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
) -> Result<Option<AppSpecState>, AppError> {
    let row = match tx {
        DbTransaction::Postgres(conn) => postgres::lock_appspec_by_tenant(conn, tenant_id).await?,
        DbTransaction::Sqlite(conn) => {
            sqlite::get_appspec_by_tenant(&mut **conn, tenant_id).await?
        }
    };
    row.map(AppSpecRow::into_state).transpose()
}

pub(super) async fn upsert_appspec_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertAppSpecParams<'_>,
) -> Result<AppSpecState, AppError> {
    let row = match tx {
        DbTransaction::Postgres(conn) => postgres::upsert_appspec(conn, params).await?,
        DbTransaction::Sqlite(conn) => sqlite::upsert_appspec(conn, params).await?,
    };
    row.into_state()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_appspec_revision_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    app_id: Uuid,
    revision: i64,
    request_id: Uuid,
    spec: &Value,
    spec_sha256: &str,
    plan_summary: &Value,
    applied_by: Option<Uuid>,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::insert_appspec_revision(
                conn,
                id,
                app_id,
                revision,
                request_id,
                spec,
                spec_sha256,
                plan_summary,
                applied_by,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::insert_appspec_revision(
                conn,
                id,
                app_id,
                revision,
                request_id,
                spec,
                spec_sha256,
                plan_summary,
                applied_by,
            )
            .await
        }
    }
}

pub(super) async fn tenant_exists_and_active_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::tenant_exists_and_active(conn, tenant_id).await,
        DbTransaction::Sqlite(conn) => sqlite::tenant_exists_and_active(conn, tenant_id).await,
    }
}

pub(super) async fn collect_tenant_entity_ids_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::collect_tenant_entity_ids(conn, tenant_id).await,
        DbTransaction::Sqlite(conn) => sqlite::collect_tenant_entity_ids(conn, tenant_id).await,
    }
}

pub(super) async fn collect_group_member_entity_ids_in_tx(
    tx: &mut DbTransaction<'_>,
    group_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    if group_ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::collect_group_member_entity_ids(conn, group_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::collect_group_member_entity_ids(conn, group_ids).await
        }
    }
}

pub(super) async fn collect_cascade_permission_blocks_in_tx(
    tx: &mut DbTransaction<'_>,
    object_ids: &[Uuid],
    group_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    if object_ids.is_empty() && group_ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::collect_cascade_permission_blocks(conn, object_ids, group_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::collect_cascade_permission_blocks(conn, object_ids, group_ids).await
        }
    }
}

pub(super) async fn collect_cascade_direct_policies_in_tx(
    tx: &mut DbTransaction<'_>,
    block_ids: &[Uuid],
    subject_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    if block_ids.is_empty() && subject_ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::collect_cascade_direct_policies(conn, block_ids, subject_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::collect_cascade_direct_policies(conn, block_ids, subject_ids).await
        }
    }
}

pub(super) async fn collect_cascade_role_assignments_in_tx(
    tx: &mut DbTransaction<'_>,
    role_ids: &[Uuid],
    subject_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    if role_ids.is_empty() && subject_ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::collect_cascade_role_assignments(conn, role_ids, subject_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::collect_cascade_role_assignments(conn, role_ids, subject_ids).await
        }
    }
}

pub(super) async fn collect_grant_subjects_in_tx(
    tx: &mut DbTransaction<'_>,
    block_ids: &[Uuid],
    role_ids: &[Uuid],
    assignment_ids: &[Uuid],
) -> Result<Vec<SubjectRefRow>, AppError> {
    if block_ids.is_empty() && role_ids.is_empty() && assignment_ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::collect_grant_subjects(conn, block_ids, role_ids, assignment_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::collect_grant_subjects(conn, block_ids, role_ids, assignment_ids).await
        }
    }
}

// ─── Profiles / Collections ──────────────────────────────────────────────────

pub(super) async fn lock_enforced_profile_exclusive_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::lock_enforced_profile_exclusive(conn, tenant_id, object_kind, kind).await
        }
        DbTransaction::Sqlite(_) => Ok(()),
    }
}

pub(super) async fn peek_profile_targets_in_tx(
    tx: &mut DbTransaction<'_>,
    ids: &[Uuid],
) -> Result<Vec<(Option<Uuid>, String)>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    match tx {
        DbTransaction::Postgres(conn) => postgres::peek_profile_targets(conn, ids).await,
        DbTransaction::Sqlite(conn) => sqlite::peek_profile_targets(conn, ids).await,
    }
}

pub(super) async fn find_profile_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<ProfileRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_profile_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_profile_by_id(conn, id).await,
    }
}

pub(super) async fn find_profile_by_key_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
    key: &str,
) -> Result<Option<ProfileRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_profile_by_key(conn, tenant_id, object_kind, kind, key).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_profile_by_key(conn, tenant_id, object_kind, kind, key).await
        }
    }
}

pub(super) async fn find_other_enforced_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
    exclude_id: Uuid,
) -> Result<Option<ProfileRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_other_enforced_profile(conn, tenant_id, object_kind, kind, exclude_id)
                .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_other_enforced_profile(conn, tenant_id, object_kind, kind, exclude_id)
                .await
        }
    }
}

pub(super) async fn find_profile_version_in_tx(
    tx: &mut DbTransaction<'_>,
    profile_id: Uuid,
    version: i32,
) -> Result<Option<ProfileVersionRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_profile_version(conn, profile_id, version).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_profile_version(conn, profile_id, version).await
        }
    }
}

pub(super) async fn list_live_resources_for_collection_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    kind: &str,
) -> Result<Vec<(Uuid, Value)>, AppError> {
    let rows = match tx {
        DbTransaction::Postgres(conn) => {
            postgres::list_live_resources_for_collection(conn, tenant_id, kind).await?
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::list_live_resources_for_collection(conn, tenant_id, kind).await?
        }
    };
    Ok(rows.into_iter().map(|r| (r.id, r.attributes)).collect())
}

pub(super) async fn count_live_resources_for_kind_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    kind: &str,
) -> Result<i64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::count_live_resources_for_kind(conn, tenant_id, kind).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::count_live_resources_for_kind(conn, tenant_id, kind).await
        }
    }
}

pub(super) async fn has_any_resource_fk_ref_to_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    profile_id: Uuid,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::has_any_resource_fk_ref_to_profile(conn, profile_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::has_any_resource_fk_ref_to_profile(conn, profile_id).await
        }
    }
}

pub(super) async fn upsert_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertProfileParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::upsert_profile(conn, params, is_update).await,
        DbTransaction::Sqlite(conn) => sqlite::upsert_profile(conn, params, is_update).await,
    }
}

pub(super) async fn upsert_profile_version_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertProfileVersionParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_profile_version(conn, params, is_update).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_profile_version(conn, params, is_update).await
        }
    }
}

pub(super) async fn demote_appspec_enforced_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::demote_appspec_enforced_profile(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::demote_appspec_enforced_profile(conn, id).await,
    }
}

pub(super) async fn delete_appspec_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_profile(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_profile(conn, id).await,
    }
}

// ─── Actions ─────────────────────────────────────────────────────────────────

pub(super) async fn find_action_by_name_in_tx(
    tx: &mut DbTransaction<'_>,
    name: &str,
) -> Result<Option<ActionRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_action_by_name(conn, name).await,
        DbTransaction::Sqlite(conn) => sqlite::find_action_by_name(conn, name).await,
    }
}

pub(super) async fn find_action_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<ActionRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_action_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_action_by_id(conn, id).await,
    }
}

pub(super) async fn list_action_applicability_in_tx(
    tx: &mut DbTransaction<'_>,
    action_id: Uuid,
) -> Result<Vec<ActionApplicabilityRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::list_action_applicability(conn, action_id).await,
        DbTransaction::Sqlite(conn) => sqlite::list_action_applicability(conn, action_id).await,
    }
}

pub(super) async fn action_has_external_references_in_tx(
    tx: &mut DbTransaction<'_>,
    action_id: Uuid,
    ignored_block_ids: &[Uuid],
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::action_has_external_references(conn, action_id, ignored_block_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::action_has_external_references(conn, action_id, ignored_block_ids).await
        }
    }
}

pub(super) async fn insert_action_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    name: &str,
    description: Option<&str>,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::insert_action(conn, id, name, description).await,
        DbTransaction::Sqlite(conn) => sqlite::insert_action(conn, id, name, description).await,
    }
}

pub(super) async fn update_action_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    description: Option<&str>,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::update_action(conn, id, description).await,
        DbTransaction::Sqlite(conn) => sqlite::update_action(conn, id, description).await,
    }
}

pub(super) async fn sync_action_applicability_in_tx(
    tx: &mut DbTransaction<'_>,
    action_id: Uuid,
    desired: &[(String, Option<String>)],
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::sync_action_applicability(conn, action_id, desired).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::sync_action_applicability(conn, action_id, desired).await
        }
    }
}

pub(super) async fn delete_appspec_action_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_action(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_action(conn, id).await,
    }
}

// ─── Action Assignment Rules ─────────────────────────────────────────────────

pub(super) async fn find_assignment_rule_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<AssignmentRuleRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_assignment_rule_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_assignment_rule_by_id(conn, id).await,
    }
}

pub(super) async fn find_assignment_rule_by_tuple_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    entity_kind: &EntityKind,
    action_name: &str,
    object_kind: ObjectKind,
    object_type: Option<&str>,
) -> Result<Option<AssignmentRuleRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_assignment_rule_by_tuple(
                conn,
                tenant_id,
                entity_kind,
                action_name,
                object_kind,
                object_type,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_assignment_rule_by_tuple(
                conn,
                tenant_id,
                entity_kind,
                action_name,
                object_kind,
                object_type,
            )
            .await
        }
    }
}

pub(super) async fn upsert_assignment_rule_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertAssignmentRuleParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_assignment_rule(conn, params, is_update).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_assignment_rule(conn, params, is_update).await
        }
    }
}

pub(super) async fn delete_appspec_assignment_rule_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_assignment_rule(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_assignment_rule(conn, id).await,
    }
}

// ─── Object Groups ───────────────────────────────────────────────────────────

pub(super) async fn find_object_group_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<ObjectGroupRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_object_group_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_object_group_by_id(conn, id).await,
    }
}

pub(super) async fn find_object_group_by_name_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    name: &str,
) -> Result<Option<ObjectGroupRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_object_group_by_name(conn, tenant_id, name).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_object_group_by_name(conn, tenant_id, name).await
        }
    }
}

pub(super) async fn get_object_group_parent_in_tx(
    tx: &mut DbTransaction<'_>,
    group_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::get_object_group_parent(conn, group_id).await,
        DbTransaction::Sqlite(conn) => sqlite::get_object_group_parent(conn, group_id).await,
    }
}

pub(super) async fn object_group_has_external_references_in_tx(
    tx: &mut DbTransaction<'_>,
    group_id: Uuid,
    ignored_child_group_ids: &[Uuid],
    ignored_block_ids: &[Uuid],
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::object_group_has_external_references(
                conn,
                group_id,
                ignored_child_group_ids,
                ignored_block_ids,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::object_group_has_external_references(
                conn,
                group_id,
                ignored_child_group_ids,
                ignored_block_ids,
            )
            .await
        }
    }
}

pub(super) async fn upsert_object_group_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    tenant_id: Option<Uuid>,
    name: &str,
    description: Option<&str>,
    attributes: &Value,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_object_group(
                conn,
                id,
                tenant_id,
                name,
                description,
                attributes,
                is_update,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_object_group(
                conn,
                id,
                tenant_id,
                name,
                description,
                attributes,
                is_update,
            )
            .await
        }
    }
}

pub(super) async fn set_object_group_parent_in_tx(
    tx: &mut DbTransaction<'_>,
    child_id: Uuid,
    parent_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::set_object_group_parent(conn, child_id, parent_id, tenant_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::set_object_group_parent(conn, child_id, parent_id, tenant_id).await
        }
    }
}

pub(super) async fn delete_appspec_object_group_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_object_group(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_object_group(conn, id).await,
    }
}

// ─── Permission Blocks ───────────────────────────────────────────────────────

pub(super) async fn find_permission_block_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<PermissionBlockRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_permission_block_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_permission_block_by_id(conn, id).await,
    }
}

pub(super) async fn list_block_action_ids_in_tx(
    tx: &mut DbTransaction<'_>,
    block_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::list_block_action_ids(conn, block_id).await,
        DbTransaction::Sqlite(conn) => sqlite::list_block_action_ids(conn, block_id).await,
    }
}

pub(super) async fn permission_block_has_external_references_in_tx(
    tx: &mut DbTransaction<'_>,
    block_id: Uuid,
    ignored_role_ids: &[Uuid],
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::permission_block_has_external_references(conn, block_id, ignored_role_ids)
                .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::permission_block_has_external_references(conn, block_id, ignored_role_ids).await
        }
    }
}

pub(super) async fn upsert_permission_block_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertPermissionBlockParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_permission_block(conn, params, is_update).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_permission_block(conn, params, is_update).await
        }
    }
}

pub(super) async fn sync_permission_block_actions_in_tx(
    tx: &mut DbTransaction<'_>,
    block_id: Uuid,
    action_ids: &[Uuid],
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::sync_permission_block_actions(conn, block_id, action_ids).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::sync_permission_block_actions(conn, block_id, action_ids).await
        }
    }
}

pub(super) async fn delete_appspec_permission_block_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_permission_block(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_permission_block(conn, id).await,
    }
}

// ─── Roles ───────────────────────────────────────────────────────────────────

pub(super) async fn find_role_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<RoleRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_role_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_role_by_id(conn, id).await,
    }
}

pub(super) async fn find_role_by_name_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    name: &str,
) -> Result<Option<RoleRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_role_by_name(conn, tenant_id, name).await,
        DbTransaction::Sqlite(conn) => sqlite::find_role_by_name(conn, tenant_id, name).await,
    }
}

pub(super) async fn list_role_block_ids_in_tx(
    tx: &mut DbTransaction<'_>,
    role_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::list_role_block_ids(conn, role_id).await,
        DbTransaction::Sqlite(conn) => sqlite::list_role_block_ids(conn, role_id).await,
    }
}

pub(super) async fn role_has_external_references_in_tx(
    tx: &mut DbTransaction<'_>,
    role_id: Uuid,
    ignored_assignment_ids: &[Uuid],
    ignored_default_tenant_id: Option<Uuid>,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::role_has_external_references(
                conn,
                role_id,
                ignored_assignment_ids,
                ignored_default_tenant_id,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::role_has_external_references(
                conn,
                role_id,
                ignored_assignment_ids,
                ignored_default_tenant_id,
            )
            .await
        }
    }
}

pub(super) async fn upsert_role_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    tenant_id: Option<Uuid>,
    name: &str,
    description: Option<&str>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_role(conn, id, tenant_id, name, description, is_update).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_role(conn, id, tenant_id, name, description, is_update).await
        }
    }
}

pub(super) async fn sync_role_blocks_in_tx(
    tx: &mut DbTransaction<'_>,
    role_id: Uuid,
    block_ids: &[Uuid],
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::sync_role_blocks(conn, role_id, block_ids).await,
        DbTransaction::Sqlite(conn) => sqlite::sync_role_blocks(conn, role_id, block_ids).await,
    }
}

pub(super) async fn delete_appspec_role_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_role(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_role(conn, id).await,
    }
}

// ─── Role Assignments ────────────────────────────────────────────────────────

pub(super) async fn find_role_assignment_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<RoleAssignmentRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_role_assignment_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_role_assignment_by_id(conn, id).await,
    }
}

pub(super) async fn upsert_role_assignment_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    tenant_id: Option<Uuid>,
    subject_kind: &SubjectKind,
    subject_id: Uuid,
    role_id: Uuid,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_role_assignment(
                conn,
                id,
                tenant_id,
                subject_kind,
                subject_id,
                role_id,
                is_update,
            )
            .await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_role_assignment(
                conn,
                id,
                tenant_id,
                subject_kind,
                subject_id,
                role_id,
                is_update,
            )
            .await
        }
    }
}

pub(super) async fn delete_appspec_role_assignment_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_role_assignment(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_role_assignment(conn, id).await,
    }
}

// ─── Tenant Default Member Roles ─────────────────────────────────────────────

pub(super) async fn find_default_member_role_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<Option<DefaultMemberRoleRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_default_member_role(conn, tenant_id, role_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_default_member_role(conn, tenant_id, role_id).await
        }
    }
}

pub(super) async fn upsert_default_member_role_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_default_member_role(conn, tenant_id, role_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_default_member_role(conn, tenant_id, role_id).await
        }
    }
}

pub(super) async fn delete_appspec_default_member_role_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::delete_appspec_default_member_role(conn, tenant_id, role_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::delete_appspec_default_member_role(conn, tenant_id, role_id).await
        }
    }
}

// ─── API Endpoints ───────────────────────────────────────────────────────────

pub(super) async fn find_api_endpoint_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<ApiEndpointRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_api_endpoint_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_api_endpoint_by_id(conn, id).await,
    }
}

pub(super) async fn find_api_endpoint_by_key_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    key: &str,
) -> Result<Option<ApiEndpointRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_api_endpoint_by_key(conn, tenant_id, key).await
        }
        DbTransaction::Sqlite(conn) => sqlite::find_api_endpoint_by_key(conn, tenant_id, key).await,
    }
}

pub(super) async fn find_active_api_endpoint_by_method_path_in_tx(
    tx: &mut DbTransaction<'_>,
    method: &str,
    path: &str,
    exclude_id: Uuid,
) -> Result<Option<ApiEndpointRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::find_active_api_endpoint_by_method_path(conn, method, path, exclude_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::find_active_api_endpoint_by_method_path(conn, method, path, exclude_id).await
        }
    }
}

pub(super) async fn upsert_api_endpoint_in_tx(
    tx: &mut DbTransaction<'_>,
    params: UpsertApiEndpointParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_api_endpoint(conn, params, is_update).await
        }
        DbTransaction::Sqlite(conn) => sqlite::upsert_api_endpoint(conn, params, is_update).await,
    }
}

pub(super) async fn delete_appspec_api_endpoint_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_appspec_api_endpoint(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_appspec_api_endpoint(conn, id).await,
    }
}

pub(super) async fn find_entity_by_id_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<EntityRow>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::find_entity_by_id(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::find_entity_by_id(conn, id).await,
    }
}

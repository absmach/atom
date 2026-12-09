//! Native SQLite storage for `AppSpec v1`.

use serde_json::Value;
use sqlx::{Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::{
    error::{db_err, AppError},
    models::enums::{EntityKind, ObjectKind, SubjectKind},
};

use super::{
    ActionApplicabilityRow, ActionRow, ApiEndpointRow, AppSpecReceiptRow, AppSpecRow,
    AssignmentRuleRow, DefaultMemberRoleRow, EntityRow, LiveResourceRow, ObjectGroupRow,
    PermissionBlockRow, ProfileRow, ProfileVersionRow, RoleAssignmentRow, RoleRow, SubjectRefRow,
    UpsertApiEndpointParams, UpsertAppSpecParams, UpsertAssignmentRuleParams,
    UpsertPermissionBlockParams, UpsertProfileParams, UpsertProfileVersionParams,
};

const RECEIPT_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

const APPSPEC_COLS: &str = "app_id, tenant_id, app_key, environment, current_revision, current_spec, spec_sha256, managed_objects, created_by, updated_by, created_at, updated_at";

pub(super) async fn find_receipt<'e, E>(
    executor: E,
    actor_id: Uuid,
    request_id: Uuid,
) -> Result<Option<AppSpecReceiptRow>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query_as::<_, AppSpecReceiptRow>(
        r#"SELECT request_sha256, response
           FROM appspec_receipts
           WHERE actor_id = $1 AND request_id = $2"#,
    )
    .bind(actor_id)
    .bind(request_id)
    .fetch_optional(executor)
    .await
    .map_err(db_err)
}

pub(super) async fn record_receipt(
    conn: &mut SqliteConnection,
    actor_id: Uuid,
    request_id: Uuid,
    app_id: Uuid,
    request_sha256: &str,
    response: &Value,
) -> Result<(), AppError> {
    sqlx::query(
        r#"DELETE FROM appspec_receipts
           WHERE actor_id = $1
             AND created_at < atom_ts_add(now(), $2)"#,
    )
    .bind(actor_id)
    .bind(-RECEIPT_RETENTION_SECS)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;

    sqlx::query(
        r#"INSERT INTO appspec_receipts
               (actor_id, request_id, app_id, request_sha256, response)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (actor_id, request_id) DO NOTHING"#,
    )
    .bind(actor_id)
    .bind(request_id)
    .bind(app_id)
    .bind(request_sha256)
    .bind(response.to_string())
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn get_appspec_by_app_id<'e, E>(
    executor: E,
    app_id: Uuid,
) -> Result<Option<AppSpecRow>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query_as::<_, AppSpecRow>(&format!(
        "SELECT {APPSPEC_COLS} FROM appspecs WHERE app_id = $1"
    ))
    .bind(app_id)
    .fetch_optional(executor)
    .await
    .map_err(db_err)
}

pub(super) async fn get_appspec_by_tenant<'e, E>(
    executor: E,
    tenant_id: Option<Uuid>,
) -> Result<Option<AppSpecRow>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query_as::<_, AppSpecRow>(&format!(
        "SELECT {APPSPEC_COLS} FROM appspecs WHERE tenant_id IS NOT DISTINCT FROM $1"
    ))
    .bind(tenant_id)
    .fetch_optional(executor)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_appspec(
    conn: &mut SqliteConnection,
    params: UpsertAppSpecParams<'_>,
) -> Result<AppSpecRow, AppError> {
    sqlx::query_as::<_, AppSpecRow>(&format!(
        r#"INSERT INTO appspecs
               (app_id, tenant_id, app_key, environment, current_revision,
                current_spec, spec_sha256, managed_objects, created_by, updated_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)
           ON CONFLICT (app_id) DO UPDATE SET
               app_key          = excluded.app_key,
               environment      = excluded.environment,
               current_revision = excluded.current_revision,
               current_spec     = excluded.current_spec,
               spec_sha256      = excluded.spec_sha256,
               managed_objects  = excluded.managed_objects,
               updated_by       = excluded.updated_by,
               updated_at       = now()
           RETURNING {APPSPEC_COLS}"#
    ))
    .bind(params.app_id)
    .bind(params.tenant_id)
    .bind(params.app_key)
    .bind(params.environment)
    .bind(params.current_revision)
    .bind(params.current_spec.to_string())
    .bind(params.spec_sha256)
    .bind(params.managed_objects.to_string())
    .bind(params.actor_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_appspec_revision(
    conn: &mut SqliteConnection,
    id: Uuid,
    app_id: Uuid,
    revision: i64,
    request_id: Uuid,
    spec: &Value,
    spec_sha256: &str,
    plan_summary: &Value,
    applied_by: Option<Uuid>,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO appspec_revisions
               (id, app_id, revision, request_id, spec, spec_sha256, plan_summary, applied_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(id)
    .bind(app_id)
    .bind(revision)
    .bind(request_id)
    .bind(spec.to_string())
    .bind(spec_sha256)
    .bind(plan_summary.to_string())
    .bind(applied_by)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn tenant_exists_and_active(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
               SELECT 1 FROM tenants
               WHERE id = $1 AND status = 'active' AND deleted_at IS NULL
           )"#,
    )
    .bind(tenant_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn collect_tenant_entity_ids(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    match tenant_id {
        Some(tid) => sqlx::query_scalar(
            r#"SELECT id FROM entities
               WHERE deleted_at IS NULL
                 AND (
                     tenant_id = $1
                     OR id IN (SELECT entity_id FROM tenant_memberships WHERE tenant_id = $1)
                 )
               ORDER BY id"#,
        )
        .bind(tid)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err),
        None => sqlx::query_scalar(
            r#"SELECT id FROM entities
               WHERE deleted_at IS NULL
               ORDER BY id"#,
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err),
    }
}

pub(super) async fn collect_group_member_entity_ids(
    conn: &mut SqliteConnection,
    group_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"WITH RECURSIVE descendants(id) AS (
               SELECT id FROM principal_groups
               WHERE id IN (SELECT unhex(value) FROM json_each($1)) AND deleted_at IS NULL
               UNION
               SELECT h.child_id
               FROM principal_group_hierarchy h
               JOIN descendants d ON h.parent_id = d.id
           )
           SELECT DISTINCT m.entity_id
           FROM principal_group_members m
           JOIN descendants d ON d.id = m.group_id
           ORDER BY m.entity_id"#,
    )
    .bind(crate::db::native::uuid_array_json(group_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn collect_cascade_permission_blocks(
    conn: &mut SqliteConnection,
    object_ids: &[Uuid],
    group_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT id
           FROM permission_blocks
           WHERE object_id IN (SELECT unhex(value) FROM json_each($1))
              OR group_id IN (SELECT unhex(value) FROM json_each($2))
           ORDER BY id"#,
    )
    .bind(crate::db::native::uuid_array_json(object_ids))
    .bind(crate::db::native::uuid_array_json(group_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn collect_cascade_direct_policies(
    conn: &mut SqliteConnection,
    block_ids: &[Uuid],
    subject_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT id
           FROM direct_policies
           WHERE permission_block_id IN (SELECT unhex(value) FROM json_each($1))
              OR subject_id IN (SELECT unhex(value) FROM json_each($2))
           ORDER BY id"#,
    )
    .bind(crate::db::native::uuid_array_json(block_ids))
    .bind(crate::db::native::uuid_array_json(subject_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn collect_cascade_role_assignments(
    conn: &mut SqliteConnection,
    role_ids: &[Uuid],
    subject_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT id
           FROM role_assignments
           WHERE role_id IN (SELECT unhex(value) FROM json_each($1))
              OR subject_id IN (SELECT unhex(value) FROM json_each($2))
           ORDER BY id"#,
    )
    .bind(crate::db::native::uuid_array_json(role_ids))
    .bind(crate::db::native::uuid_array_json(subject_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn collect_grant_subjects(
    conn: &mut SqliteConnection,
    block_ids: &[Uuid],
    role_ids: &[Uuid],
    assignment_ids: &[Uuid],
) -> Result<Vec<SubjectRefRow>, AppError> {
    sqlx::query_as::<_, SubjectRefRow>(
        r#"SELECT DISTINCT subject_kind, subject_id
           FROM (
               SELECT dp.subject_kind, dp.subject_id
               FROM direct_policies dp
               WHERE dp.permission_block_id IN (SELECT unhex(value) FROM json_each($1))
               UNION
               SELECT ra.subject_kind, ra.subject_id
               FROM role_assignments ra
               JOIN role_permission_blocks rpb ON rpb.role_id = ra.role_id
               WHERE rpb.permission_block_id IN (SELECT unhex(value) FROM json_each($1))
               UNION
               SELECT ra.subject_kind, ra.subject_id
               FROM role_assignments ra
               WHERE ra.role_id IN (SELECT unhex(value) FROM json_each($2))
                  OR ra.id IN (SELECT unhex(value) FROM json_each($3))
           ) s"#,
    )
    .bind(crate::db::native::uuid_array_json(block_ids))
    .bind(crate::db::native::uuid_array_json(role_ids))
    .bind(crate::db::native::uuid_array_json(assignment_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

// ─── Profiles / Collections ──────────────────────────────────────────────────

pub(super) async fn peek_profile_targets(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<(Option<Uuid>, String)>, AppError> {
    sqlx::query_as(
        r#"SELECT tenant_id, kind
           FROM profiles
           WHERE id IN (SELECT unhex(value) FROM json_each($1))
             AND object_kind = 'resource'"#,
    )
    .bind(crate::db::native::uuid_array_json(ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_profile_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<ProfileRow>, AppError> {
    sqlx::query_as::<_, ProfileRow>(
        r#"SELECT id, tenant_id, object_kind, kind, key, display_name,
                  description, status, enforced, managed_by
           FROM profiles
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_profile_by_key(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
    key: &str,
) -> Result<Option<ProfileRow>, AppError> {
    sqlx::query_as::<_, ProfileRow>(
        r#"SELECT id, tenant_id, object_kind, kind, key, display_name,
                  description, status, enforced, managed_by
           FROM profiles
           WHERE tenant_id IS NOT DISTINCT FROM $1
             AND object_kind = $2
             AND kind = $3
             AND key = $4"#,
    )
    .bind(tenant_id)
    .bind(object_kind)
    .bind(kind)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_other_enforced_profile(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
    exclude_id: Uuid,
) -> Result<Option<ProfileRow>, AppError> {
    sqlx::query_as::<_, ProfileRow>(
        r#"SELECT id, tenant_id, object_kind, kind, key, display_name,
                  description, status, enforced, managed_by
           FROM profiles
           WHERE tenant_id IS NOT DISTINCT FROM $1
             AND object_kind = $2
             AND kind = $3
             AND enforced = 1
             AND status = 'active'
             AND id <> $4"#,
    )
    .bind(tenant_id)
    .bind(object_kind)
    .bind(kind)
    .bind(exclude_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_profile_version(
    conn: &mut SqliteConnection,
    profile_id: Uuid,
    version: i32,
) -> Result<Option<ProfileVersionRow>, AppError> {
    sqlx::query_as::<_, ProfileVersionRow>(
        r#"SELECT id, json_schema, ui_schema, status, managed_by
           FROM profile_versions
           WHERE profile_id = $1 AND version = $2"#,
    )
    .bind(profile_id)
    .bind(version)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn list_live_resources_for_collection(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    kind: &str,
) -> Result<Vec<LiveResourceRow>, AppError> {
    match tenant_id {
        Some(tid) => sqlx::query_as::<_, LiveResourceRow>(
            r#"SELECT id, attributes
               FROM resources
               WHERE deleted_at IS NULL
                 AND kind = $1
                 AND tenant_id = $2
               ORDER BY id"#,
        )
        .bind(kind)
        .bind(tid)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err),
        None => sqlx::query_as::<_, LiveResourceRow>(
            r#"SELECT r.id, r.attributes
               FROM resources r
               WHERE r.deleted_at IS NULL
                 AND r.kind = $1
                 AND (
                     r.tenant_id IS NULL
                     OR NOT EXISTS (
                         SELECT 1 FROM profiles p
                         WHERE p.tenant_id = r.tenant_id
                           AND p.object_kind = 'resource'
                           AND p.kind = r.kind
                           AND p.status = 'active'
                           AND p.enforced = 1
                     )
                 )
               ORDER BY r.id"#,
        )
        .bind(kind)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err),
    }
}

pub(super) async fn count_live_resources_for_kind(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    kind: &str,
) -> Result<i64, AppError> {
    sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM resources
           WHERE deleted_at IS NULL
             AND kind = $1
             AND tenant_id IS NOT DISTINCT FROM $2"#,
    )
    .bind(kind)
    .bind(tenant_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn has_any_resource_fk_ref_to_profile(
    conn: &mut SqliteConnection,
    profile_id: Uuid,
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
               SELECT 1 FROM resources WHERE profile_id = $1
           )"#,
    )
    .bind(profile_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_profile(
    conn: &mut SqliteConnection,
    params: UpsertProfileParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE profiles
               SET display_name = $2,
                   description  = $3,
                   status       = $4,
                   enforced     = $5,
                   updated_at   = now()
               WHERE id = $1 AND managed_by = 'appspec'"#,
        )
        .bind(params.id)
        .bind(params.display_name)
        .bind(params.description)
        .bind(params.status)
        .bind(params.enforced)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO profiles
                   (id, tenant_id, object_kind, kind, key, display_name,
                    description, status, enforced, managed_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'appspec')"#,
        )
        .bind(params.id)
        .bind(params.tenant_id)
        .bind(params.object_kind)
        .bind(params.kind)
        .bind(params.key)
        .bind(params.display_name)
        .bind(params.description)
        .bind(params.status)
        .bind(params.enforced)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn upsert_profile_version(
    conn: &mut SqliteConnection,
    params: UpsertProfileVersionParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE profile_versions
               SET status = $2
               WHERE id = $1 AND managed_by = 'appspec'"#,
        )
        .bind(params.id)
        .bind(params.status)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO profile_versions
                   (id, profile_id, version, json_schema, ui_schema, status, managed_by)
               VALUES ($1, $2, $3, $4, $5, $6, 'appspec')"#,
        )
        .bind(params.id)
        .bind(params.profile_id)
        .bind(params.version)
        .bind(params.json_schema.to_string())
        .bind(params.ui_schema.to_string())
        .bind(params.status)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn demote_appspec_enforced_profile(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"UPDATE profiles
           SET enforced   = 0,
               status     = 'disabled',
               updated_at = now()
           WHERE id = $1 AND managed_by = 'appspec'"#,
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn delete_appspec_profile(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM profiles WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Actions ─────────────────────────────────────────────────────────────────

pub(super) async fn find_action_by_name(
    conn: &mut SqliteConnection,
    name: &str,
) -> Result<Option<ActionRow>, AppError> {
    sqlx::query_as::<_, ActionRow>(
        r#"SELECT id, name, description, managed_by
           FROM actions
           WHERE name = $1"#,
    )
    .bind(name)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_action_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<ActionRow>, AppError> {
    sqlx::query_as::<_, ActionRow>(
        r#"SELECT id, name, description, managed_by
           FROM actions
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn list_action_applicability(
    conn: &mut SqliteConnection,
    action_id: Uuid,
) -> Result<Vec<ActionApplicabilityRow>, AppError> {
    sqlx::query_as::<_, ActionApplicabilityRow>(
        r#"SELECT object_kind, object_type, managed_by
           FROM action_applicability
           WHERE action_id = $1
           ORDER BY object_kind, object_type NULLS FIRST"#,
    )
    .bind(action_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn action_has_external_references(
    conn: &mut SqliteConnection,
    action_id: Uuid,
    ignored_block_ids: &[Uuid],
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
               SELECT 1 FROM permission_block_actions
               WHERE action_id = $1
                 AND permission_block_id NOT IN (SELECT unhex(value) FROM json_each($2))
           )
           OR EXISTS (
               SELECT 1 FROM credential_permission_limit_actions WHERE action_id = $1
           )
           OR EXISTS (
               SELECT 1 FROM tenant_admin_default_actions WHERE action_id = $1
           )
           OR EXISTS (
               SELECT 1 FROM action_assignment_rules r
               JOIN actions a ON a.name = r.action_name
               WHERE a.id = $1
           )"#,
    )
    .bind(action_id)
    .bind(crate::db::native::uuid_array_json(ignored_block_ids))
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn insert_action(
    conn: &mut SqliteConnection,
    id: Uuid,
    name: &str,
    description: Option<&str>,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO actions (id, name, description, managed_by)
           VALUES ($1, $2, $3, 'appspec')"#,
    )
    .bind(id)
    .bind(name)
    .bind(description)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn update_action(
    conn: &mut SqliteConnection,
    id: Uuid,
    description: Option<&str>,
) -> Result<(), AppError> {
    sqlx::query(
        r#"UPDATE actions
           SET description = $2, updated_at = now()
           WHERE id = $1 AND managed_by = 'appspec'"#,
    )
    .bind(id)
    .bind(description)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn sync_action_applicability(
    conn: &mut SqliteConnection,
    action_id: Uuid,
    desired: &[(String, Option<String>)],
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM action_applicability WHERE action_id = $1")
        .bind(action_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    for (object_kind, object_type) in desired {
        sqlx::query(
            r#"INSERT INTO action_applicability (action_id, object_kind, object_type, managed_by)
               VALUES ($1, $2, $3, 'appspec')
               ON CONFLICT DO NOTHING"#,
        )
        .bind(action_id)
        .bind(object_kind)
        .bind(object_type)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_action(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM actions WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Action Assignment Rules ─────────────────────────────────────────────────

pub(super) async fn find_assignment_rule_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<AssignmentRuleRow>, AppError> {
    sqlx::query_as::<_, AssignmentRuleRow>(
        r#"SELECT id, tenant_id, entity_kind, action_name, object_kind,
                  object_type, decision, is_absolute, managed_by
           FROM action_assignment_rules
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_assignment_rule_by_tuple(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    entity_kind: &EntityKind,
    action_name: &str,
    object_kind: ObjectKind,
    object_type: Option<&str>,
) -> Result<Option<AssignmentRuleRow>, AppError> {
    sqlx::query_as::<_, AssignmentRuleRow>(
        r#"SELECT id, tenant_id, entity_kind, action_name, object_kind,
                  object_type, decision, is_absolute, managed_by
           FROM action_assignment_rules
           WHERE tenant_id IS NOT DISTINCT FROM $1
             AND entity_kind = $2
             AND action_name = $3
             AND object_kind = $4
             AND object_type IS NOT DISTINCT FROM $5"#,
    )
    .bind(tenant_id)
    .bind(entity_kind)
    .bind(action_name)
    .bind(object_kind)
    .bind(object_type)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_assignment_rule(
    conn: &mut SqliteConnection,
    params: UpsertAssignmentRuleParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE action_assignment_rules
               SET entity_kind = $2,
                   action_name = $3,
                   object_kind = $4,
                   object_type = $5,
                   decision    = $6,
                   is_absolute = $7
               WHERE id = $1 AND managed_by = 'appspec'"#,
        )
        .bind(params.id)
        .bind(params.entity_kind)
        .bind(params.action_name)
        .bind(params.object_kind)
        .bind(params.object_type)
        .bind(params.decision)
        .bind(params.is_absolute)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO action_assignment_rules
                   (id, tenant_id, entity_kind, action_name, object_kind,
                    object_type, decision, is_absolute, managed_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'appspec')"#,
        )
        .bind(params.id)
        .bind(params.tenant_id)
        .bind(params.entity_kind)
        .bind(params.action_name)
        .bind(params.object_kind)
        .bind(params.object_type)
        .bind(params.decision)
        .bind(params.is_absolute)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_assignment_rule(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM action_assignment_rules WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Object Groups ───────────────────────────────────────────────────────────

pub(super) async fn find_object_group_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<ObjectGroupRow>, AppError> {
    sqlx::query_as::<_, ObjectGroupRow>(
        r#"SELECT id, name, tenant_id, description, status, attributes, deleted_at, managed_by
           FROM object_groups
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_object_group_by_name(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    name: &str,
) -> Result<Option<ObjectGroupRow>, AppError> {
    sqlx::query_as::<_, ObjectGroupRow>(
        r#"SELECT id, name, tenant_id, description, status, attributes, deleted_at, managed_by
           FROM object_groups
           WHERE name = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND deleted_at IS NULL"#,
    )
    .bind(name)
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn get_object_group_parent(
    conn: &mut SqliteConnection,
    group_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar("SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1")
        .bind(group_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn object_group_has_external_references(
    conn: &mut SqliteConnection,
    group_id: Uuid,
    ignored_child_group_ids: &[Uuid],
    ignored_block_ids: &[Uuid],
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM object_group_entities WHERE group_id = $1)
           OR EXISTS (SELECT 1 FROM object_group_resources WHERE group_id = $1)
           OR EXISTS (
               SELECT 1 FROM object_group_hierarchy
               WHERE parent_id = $1
                 AND child_id NOT IN (SELECT unhex(value) FROM json_each($2))
           )
           OR EXISTS (
               SELECT 1 FROM permission_blocks
               WHERE group_id = $1
                 AND id NOT IN (SELECT unhex(value) FROM json_each($3))
           )"#,
    )
    .bind(group_id)
    .bind(crate::db::native::uuid_array_json(ignored_child_group_ids))
    .bind(crate::db::native::uuid_array_json(ignored_block_ids))
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_object_group(
    conn: &mut SqliteConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
    name: &str,
    description: Option<&str>,
    attributes: &Value,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE object_groups
               SET name        = $2,
                   description = $3,
                   attributes  = $4,
                   updated_at  = now()
               WHERE id = $1 AND managed_by = 'appspec' AND deleted_at IS NULL"#,
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(attributes.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO object_groups
                   (id, name, tenant_id, description, attributes, managed_by)
               VALUES ($1, $2, $3, $4, $5, 'appspec')"#,
        )
        .bind(id)
        .bind(name)
        .bind(tenant_id)
        .bind(description)
        .bind(attributes.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn set_object_group_parent(
    conn: &mut SqliteConnection,
    child_id: Uuid,
    parent_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM object_group_hierarchy WHERE child_id = $1")
        .bind(child_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    if let Some(pid) = parent_id {
        sqlx::query(
            r#"INSERT INTO object_group_hierarchy (parent_id, child_id, tenant_id)
               VALUES ($1, $2, $3)"#,
        )
        .bind(pid)
        .bind(child_id)
        .bind(tenant_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_object_group(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM object_groups WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Permission Blocks ───────────────────────────────────────────────────────

pub(super) async fn find_permission_block_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<PermissionBlockRow>, AppError> {
    sqlx::query_as::<_, PermissionBlockRow>(
        r#"SELECT id, tenant_id, scope_mode, object_kind, object_type,
                  object_id, group_id, effect, conditions, managed_by
           FROM permission_blocks
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn list_block_action_ids(
    conn: &mut SqliteConnection,
    block_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT action_id FROM permission_block_actions
           WHERE permission_block_id = $1
           ORDER BY action_id"#,
    )
    .bind(block_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn permission_block_has_external_references(
    conn: &mut SqliteConnection,
    block_id: Uuid,
    ignored_role_ids: &[Uuid],
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
               SELECT 1 FROM role_permission_blocks
               WHERE permission_block_id = $1
                 AND role_id NOT IN (SELECT unhex(value) FROM json_each($2))
           )
           OR EXISTS (
               SELECT 1 FROM direct_policies WHERE permission_block_id = $1
           )"#,
    )
    .bind(block_id)
    .bind(crate::db::native::uuid_array_json(ignored_role_ids))
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_permission_block(
    conn: &mut SqliteConnection,
    params: UpsertPermissionBlockParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE permission_blocks
               SET scope_mode  = $3,
                   object_kind = $4,
                   object_type = $5,
                   object_id   = $6,
                   group_id    = $7,
                   effect      = $8,
                   conditions  = $9,
                   updated_at  = now()
               WHERE id = $1
                 AND tenant_id IS NOT DISTINCT FROM $2
                 AND managed_by = 'appspec'"#,
        )
        .bind(params.id)
        .bind(params.tenant_id)
        .bind(params.scope_mode)
        .bind(params.object_kind)
        .bind(params.object_type)
        .bind(params.object_id)
        .bind(params.group_id)
        .bind(params.effect)
        .bind(params.conditions.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO permission_blocks
                   (id, tenant_id, scope_mode, object_kind, object_type,
                    object_id, group_id, effect, conditions, managed_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'appspec')"#,
        )
        .bind(params.id)
        .bind(params.tenant_id)
        .bind(params.scope_mode)
        .bind(params.object_kind)
        .bind(params.object_type)
        .bind(params.object_id)
        .bind(params.group_id)
        .bind(params.effect)
        .bind(params.conditions.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn sync_permission_block_actions(
    conn: &mut SqliteConnection,
    block_id: Uuid,
    action_ids: &[Uuid],
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM permission_block_actions WHERE permission_block_id = $1")
        .bind(block_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    for action_id in action_ids {
        sqlx::query(
            r#"INSERT INTO permission_block_actions (permission_block_id, action_id)
               VALUES ($1, $2)
               ON CONFLICT DO NOTHING"#,
        )
        .bind(block_id)
        .bind(action_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_permission_block(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM permission_blocks WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Roles ───────────────────────────────────────────────────────────────────

pub(super) async fn find_role_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<RoleRow>, AppError> {
    sqlx::query_as::<_, RoleRow>(
        r#"SELECT id, name, tenant_id, description, deleted_at, managed_by
           FROM roles
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_role_by_name(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    name: &str,
) -> Result<Option<RoleRow>, AppError> {
    sqlx::query_as::<_, RoleRow>(
        r#"SELECT id, name, tenant_id, description, deleted_at, managed_by
           FROM roles
           WHERE name = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND deleted_at IS NULL"#,
    )
    .bind(name)
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn list_role_block_ids(
    conn: &mut SqliteConnection,
    role_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT permission_block_id FROM role_permission_blocks
           WHERE role_id = $1
           ORDER BY permission_block_id"#,
    )
    .bind(role_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn role_has_external_references(
    conn: &mut SqliteConnection,
    role_id: Uuid,
    ignored_assignment_ids: &[Uuid],
    ignored_default_tenant_id: Option<Uuid>,
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
               SELECT 1 FROM role_assignments
               WHERE role_id = $1
                 AND id NOT IN (SELECT unhex(value) FROM json_each($2))
           )
           OR EXISTS (
               SELECT 1 FROM tenant_default_member_roles
               WHERE role_id = $1
                 AND ($3 IS NULL OR tenant_id <> $3)
           )"#,
    )
    .bind(role_id)
    .bind(crate::db::native::uuid_array_json(ignored_assignment_ids))
    .bind(ignored_default_tenant_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_role(
    conn: &mut SqliteConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
    name: &str,
    description: Option<&str>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE roles
               SET name        = $2,
                   description = $3,
                   updated_at  = now()
               WHERE id = $1 AND managed_by = 'appspec' AND deleted_at IS NULL"#,
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO roles (id, name, tenant_id, description, managed_by)
               VALUES ($1, $2, $3, $4, 'appspec')"#,
        )
        .bind(id)
        .bind(name)
        .bind(tenant_id)
        .bind(description)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn sync_role_blocks(
    conn: &mut SqliteConnection,
    role_id: Uuid,
    block_ids: &[Uuid],
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM role_permission_blocks WHERE role_id = $1")
        .bind(role_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    for block_id in block_ids {
        sqlx::query(
            r#"INSERT INTO role_permission_blocks (role_id, permission_block_id)
               VALUES ($1, $2)
               ON CONFLICT DO NOTHING"#,
        )
        .bind(role_id)
        .bind(block_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_role(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM role_permission_blocks WHERE role_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    sqlx::query("DELETE FROM roles WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Role Assignments ────────────────────────────────────────────────────────

pub(super) async fn find_role_assignment_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<RoleAssignmentRow>, AppError> {
    sqlx::query_as::<_, RoleAssignmentRow>(
        r#"SELECT id, tenant_id, subject_kind, subject_id, role_id, managed_by
           FROM role_assignments
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_role_assignment(
    conn: &mut SqliteConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
    subject_kind: &SubjectKind,
    subject_id: Uuid,
    role_id: Uuid,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE role_assignments
               SET subject_kind = $3,
                   subject_id   = $4,
                   role_id      = $5
               WHERE id = $1
                 AND tenant_id IS NOT DISTINCT FROM $2
                 AND managed_by = 'appspec'"#,
        )
        .bind(id)
        .bind(tenant_id)
        .bind(subject_kind)
        .bind(subject_id)
        .bind(role_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO role_assignments
                   (id, tenant_id, subject_kind, subject_id, role_id, managed_by)
               VALUES ($1, $2, $3, $4, $5, 'appspec')"#,
        )
        .bind(id)
        .bind(tenant_id)
        .bind(subject_kind)
        .bind(subject_id)
        .bind(role_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_role_assignment(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM role_assignments WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

// ─── Tenant Default Member Roles ─────────────────────────────────────────────

pub(super) async fn find_default_member_role(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<Option<DefaultMemberRoleRow>, AppError> {
    sqlx::query_as::<_, DefaultMemberRoleRow>(
        r#"SELECT managed_by
           FROM tenant_default_member_roles
           WHERE tenant_id = $1 AND role_id = $2"#,
    )
    .bind(tenant_id)
    .bind(role_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_default_member_role(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO tenant_default_member_roles (tenant_id, role_id, managed_by)
           VALUES ($1, $2, 'appspec')
           ON CONFLICT (tenant_id, role_id) DO NOTHING"#,
    )
    .bind(tenant_id)
    .bind(role_id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub(super) async fn delete_appspec_default_member_role(
    conn: &mut SqliteConnection,
    tenant_id: Uuid,
    role_id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query(
        r#"DELETE FROM tenant_default_member_roles
           WHERE tenant_id = $1 AND role_id = $2 AND managed_by = 'appspec'"#,
    )
    .bind(tenant_id)
    .bind(role_id)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
    .map_err(db_err)
}

// ─── API Endpoints ───────────────────────────────────────────────────────────

pub(super) async fn find_api_endpoint_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<ApiEndpointRow>, AppError> {
    sqlx::query_as::<_, ApiEndpointRow>(
        r#"SELECT id, tenant_id, key, name, description, method, path,
                  operation_kind, graphql, auth_mode, service_entity_id,
                  variables_mapping, request_schema, response_mapping, status, managed_by
           FROM api_endpoints
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_api_endpoint_by_key(
    conn: &mut SqliteConnection,
    tenant_id: Option<Uuid>,
    key: &str,
) -> Result<Option<ApiEndpointRow>, AppError> {
    sqlx::query_as::<_, ApiEndpointRow>(
        r#"SELECT id, tenant_id, key, name, description, method, path,
                  operation_kind, graphql, auth_mode, service_entity_id,
                  variables_mapping, request_schema, response_mapping, status, managed_by
           FROM api_endpoints
           WHERE tenant_id IS NOT DISTINCT FROM $1
             AND key = $2"#,
    )
    .bind(tenant_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn find_active_api_endpoint_by_method_path(
    conn: &mut SqliteConnection,
    method: &str,
    path: &str,
    exclude_id: Uuid,
) -> Result<Option<ApiEndpointRow>, AppError> {
    sqlx::query_as::<_, ApiEndpointRow>(
        r#"SELECT id, tenant_id, key, name, description, method, path,
                  operation_kind, graphql, auth_mode, service_entity_id,
                  variables_mapping, request_schema, response_mapping, status, managed_by
           FROM api_endpoints
           WHERE method = $1
             AND path = $2
             AND status = 'active'
             AND id <> $3"#,
    )
    .bind(method)
    .bind(path)
    .bind(exclude_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_api_endpoint(
    conn: &mut SqliteConnection,
    params: UpsertApiEndpointParams<'_>,
    is_update: bool,
) -> Result<(), AppError> {
    if is_update {
        sqlx::query(
            r#"UPDATE api_endpoints
               SET key               = $2,
                   name              = $3,
                   description       = $4,
                   method            = $5,
                   path              = $6,
                   operation_kind    = $7,
                   graphql           = $8,
                   auth_mode         = $9,
                   service_entity_id = $10,
                   variables_mapping = $11,
                   request_schema    = $12,
                   response_mapping  = $13,
                   status            = $14,
                   updated_by        = $15,
                   updated_at        = now()
               WHERE id = $1 AND managed_by = 'appspec'"#,
        )
        .bind(params.id)
        .bind(params.key)
        .bind(params.name)
        .bind(params.description)
        .bind(params.method)
        .bind(params.path)
        .bind(params.operation_kind)
        .bind(params.graphql)
        .bind(params.auth_mode)
        .bind(params.service_entity_id)
        .bind(params.variables_mapping.to_string())
        .bind(params.request_schema.to_string())
        .bind(params.response_mapping.to_string())
        .bind(params.status)
        .bind(params.actor_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    } else {
        sqlx::query(
            r#"INSERT INTO api_endpoints
                   (id, tenant_id, key, name, description, method, path,
                    operation_kind, graphql, auth_mode, service_entity_id,
                    variables_mapping, request_schema, response_mapping, status,
                    created_by, updated_by, managed_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $16, 'appspec')"#,
        )
        .bind(params.id)
        .bind(params.tenant_id)
        .bind(params.key)
        .bind(params.name)
        .bind(params.description)
        .bind(params.method)
        .bind(params.path)
        .bind(params.operation_kind)
        .bind(params.graphql)
        .bind(params.auth_mode)
        .bind(params.service_entity_id)
        .bind(params.variables_mapping.to_string())
        .bind(params.request_schema.to_string())
        .bind(params.response_mapping.to_string())
        .bind(params.status)
        .bind(params.actor_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn delete_appspec_api_endpoint(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<u64, AppError> {
    sqlx::query("DELETE FROM api_endpoints WHERE id = $1 AND managed_by = 'appspec'")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(db_err)
}

pub(super) async fn find_entity_by_id(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<EntityRow>, AppError> {
    sqlx::query_as::<_, EntityRow>(
        r#"SELECT id, tenant_id, status, deleted_at
           FROM entities
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

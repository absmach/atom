//! Native postgres storage for profiles and their versions.

use sqlx::{PgConnection as Connection, PgPool as Database};
use uuid::Uuid;

use crate::{
    error::{db_err, AppError},
    models::profile::{
        CreateProfile, CreateProfileVersion, ListProfiles, Profile, ProfileList, ProfileVersion,
        UpdateProfile, UpdateProfileVersion,
    },
};

use super::{LockedProfile, LockedProfileVersion};

pub(super) async fn get_profile(pool: &Database, id: Uuid) -> Result<Profile, AppError> {
    sqlx::query_as::<_, Profile>(
        r#"SELECT id, tenant_id, object_kind, kind, key, display_name, description,
                  status, enforced, created_at, updated_at, managed_by
           FROM profiles
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("profile {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn list_profiles(
    pool: &Database,
    params: ListProfiles,
) -> Result<ProfileList, AppError> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let tenant_id = params.tenant_id;
    let object_kind = params.object_kind;
    let kind = params.kind;
    let key = params.key;
    let status = params.status;

    let items = sqlx::query_as::<_, Profile>(
        r#"SELECT id, tenant_id, object_kind, kind, key, display_name, description,
                  status, enforced, created_at, updated_at, managed_by
           FROM profiles
           WHERE ($1::uuid IS NULL OR tenant_id = $1)
             AND ($2::text IS NULL OR object_kind = $2)
             AND ($3::text IS NULL OR kind = $3)
             AND ($4::text IS NULL OR key = $4)
             AND ($5::text IS NULL OR status = $5)
           ORDER BY object_kind, kind, key
           LIMIT $6 OFFSET $7"#,
    )
    .bind(tenant_id)
    .bind(object_kind.clone())
    .bind(kind.clone())
    .bind(key.clone())
    .bind(status.clone())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM profiles
           WHERE ($1::uuid IS NULL OR tenant_id = $1)
             AND ($2::text IS NULL OR object_kind = $2)
             AND ($3::text IS NULL OR kind = $3)
             AND ($4::text IS NULL OR key = $4)
             AND ($5::text IS NULL OR status = $5)"#,
    )
    .bind(tenant_id)
    .bind(object_kind)
    .bind(kind)
    .bind(key)
    .bind(status)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;

    Ok(ProfileList { items, total })
}

pub(super) async fn get_profile_version(
    pool: &Database,
    id: Uuid,
) -> Result<ProfileVersion, AppError> {
    sqlx::query_as::<_, ProfileVersion>(
        r#"SELECT id, profile_id, version, json_schema, ui_schema, status, created_at, managed_by
           FROM profile_versions
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("profile version {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn get_active_profile_version(
    pool: &Database,
    profile_id: Uuid,
) -> Result<Option<ProfileVersion>, AppError> {
    sqlx::query_as::<_, ProfileVersion>(
        r#"SELECT id, profile_id, version, json_schema, ui_schema, status, created_at, managed_by
           FROM profile_versions
           WHERE profile_id = $1
             AND status = 'active'
           ORDER BY version DESC
           LIMIT 1"#,
    )
    .bind(profile_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err)
}

pub(super) async fn list_profile_versions(
    pool: &Database,
    profile_id: Uuid,
) -> Result<Vec<ProfileVersion>, AppError> {
    sqlx::query_as::<_, ProfileVersion>(
        r#"SELECT id, profile_id, version, json_schema, ui_schema, status, created_at, managed_by
           FROM profile_versions
           WHERE profile_id = $1
           ORDER BY version DESC"#,
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
    .map_err(db_err)
}
/// Lock order for enforced resource profiles:
/// 1. `pg_advisory_xact_lock[_shared]` on `enforced_profile:global:resource:<kind>`
/// 2. `pg_advisory_xact_lock[_shared]` on `enforced_profile:<tenant_id>:resource:<kind>` (if tenant-scoped)
/// 3. `profiles` row locks (`FOR SHARE` / `UPDATE`)
/// 4. `profile_versions` row locks (`FOR SHARE`)
///
/// Advisory locks MUST always precede `profiles` row locks so concurrent
/// profile writes and resource writes can never invert lock order.
fn enforced_profile_lock_key(tenant_id: Option<Uuid>, object_kind: &str, kind: &str) -> String {
    match tenant_id {
        Some(tid) => format!("enforced_profile:{tid}:{object_kind}:{kind}"),
        None => format!("enforced_profile:global:{object_kind}:{kind}"),
    }
}

async fn lock_enforced_profile_shared(
    conn: &mut Connection,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtextextended($1, 0))")
        .bind(enforced_profile_lock_key(None, object_kind, kind))
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    if let Some(tid) = tenant_id {
        sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtextextended($1, 0))")
            .bind(enforced_profile_lock_key(Some(tid), object_kind, kind))
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
    }
    Ok(())
}

pub(super) async fn lock_enforced_profile_exclusive(
    conn: &mut Connection,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(enforced_profile_lock_key(tenant_id, object_kind, kind))
        .execute(conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn insert_profile(
    conn: &mut Connection,
    id: Uuid,
    req: CreateProfile,
) -> Result<Profile, AppError> {
    if req.object_kind == "resource" && req.enforced == Some(true) {
        lock_enforced_profile_exclusive(conn, req.tenant_id, &req.object_kind, &req.kind).await?;
    }
    sqlx::query_as::<_, Profile>(
        r#"INSERT INTO profiles
           (id, tenant_id, object_kind, kind, key, display_name, description, status, enforced)
           VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE($8, 'active'), COALESCE($9, false))
           RETURNING id, tenant_id, object_kind, kind, key, display_name, description,
                     status, enforced, created_at, updated_at, managed_by"#,
    )
    .bind(id)
    .bind(req.tenant_id)
    .bind(req.object_kind)
    .bind(req.kind)
    .bind(req.key)
    .bind(req.display_name)
    .bind(req.description)
    .bind(req.status)
    .bind(req.enforced)
    .fetch_one(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn update_profile(
    conn: &mut Connection,
    id: Uuid,
    existing: &LockedProfile,
    req: UpdateProfile,
) -> Result<Profile, AppError> {
    if existing.object_kind == "resource" && (req.enforced.is_some() || req.status.is_some()) {
        lock_enforced_profile_exclusive(
            conn,
            existing.tenant_id,
            &existing.object_kind,
            &existing.kind,
        )
        .await?;
    }
    sqlx::query_as::<_, Profile>(
        r#"UPDATE profiles
           SET display_name = COALESCE($2, display_name),
               description  = COALESCE($3, description),
               status       = COALESCE($4, status),
               enforced     = COALESCE($5, enforced),
               updated_at   = now()
           WHERE id = $1
           RETURNING id, tenant_id, object_kind, kind, key, display_name, description,
                     status, enforced, created_at, updated_at, managed_by"#,
    )
    .bind(id)
    .bind(req.display_name)
    .bind(req.description)
    .bind(req.status)
    .bind(req.enforced)
    .fetch_one(conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("profile {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn insert_profile_version(
    conn: &mut Connection,
    id: Uuid,
    profile_id: Uuid,
    req: CreateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    sqlx::query_as::<_, ProfileVersion>(
        r#"INSERT INTO profile_versions
           (id, profile_id, version, json_schema, ui_schema, status)
           VALUES ($1, $2, $3, $4, $5, COALESCE($6, 'active'))
           RETURNING id, profile_id, version, json_schema, ui_schema, status, created_at, managed_by"#,
    )
    .bind(id)
    .bind(profile_id)
    .bind(req.version)
    .bind(req.json_schema)
    .bind(req.ui_schema)
    .bind(req.status)
    .fetch_one(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn version_profile_id(
    conn: &mut Connection,
    id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar("SELECT profile_id FROM profile_versions WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
}

pub(super) async fn update_profile_version(
    conn: &mut Connection,
    id: Uuid,
    req: UpdateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    sqlx::query_as::<_, ProfileVersion>(
        r#"UPDATE profile_versions
           SET json_schema = COALESCE($2, json_schema),
               ui_schema   = COALESCE($3, ui_schema),
               status      = COALESCE($4, status)
           WHERE id = $1
           RETURNING id, profile_id, version, json_schema, ui_schema, status, created_at, managed_by"#,
    )
    .bind(id)
    .bind(req.json_schema)
    .bind(req.ui_schema)
    .bind(req.status)
    .fetch_one(conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("profile version {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn profile_tenant_target(
    pool: &Database,
    id: Uuid,
) -> std::result::Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar("SELECT tenant_id FROM profiles WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db_err)
}

pub(super) async fn profile_version_tenant_target(
    pool: &Database,
    id: Uuid,
) -> std::result::Result<Option<(Uuid, Option<Uuid>)>, AppError> {
    sqlx::query_as(
        r#"SELECT version.profile_id, profile.tenant_id
           FROM profile_versions version
           JOIN profiles profile ON profile.id = version.profile_id
           WHERE version.id = $1"#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err)
}

pub(super) async fn peek_profile(
    conn: &mut Connection,
    id: Uuid,
) -> Result<Option<LockedProfile>, AppError> {
    sqlx::query_as::<_, LockedProfile>(
        r#"SELECT id, tenant_id, object_kind, kind, status
           FROM profiles
           WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_profile(
    conn: &mut Connection,
    id: Uuid,
) -> Result<Option<LockedProfile>, AppError> {
    sqlx::query_as::<_, LockedProfile>(
        r#"SELECT id, tenant_id, object_kind, kind, status
           FROM profiles
           WHERE id = $1
           FOR SHARE"#,
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_enforced_profile(
    conn: &mut Connection,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
) -> Result<Option<LockedProfile>, AppError> {
    lock_enforced_profile_shared(conn, tenant_id, object_kind, kind).await?;
    sqlx::query_as::<_, LockedProfile>(
        r#"SELECT id, tenant_id, object_kind, kind, status
           FROM profiles
           WHERE object_kind = $2
             AND kind = $3
             AND status = 'active'
             AND enforced = true
             AND (($1::uuid IS NOT NULL AND (tenant_id = $1 OR tenant_id IS NULL))
                  OR ($1::uuid IS NULL AND tenant_id IS NULL))
           ORDER BY (tenant_id IS NULL) ASC
           LIMIT 1
           FOR SHARE"#,
    )
    .bind(tenant_id)
    .bind(object_kind)
    .bind(kind)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_profile_version(
    conn: &mut Connection,
    id: Uuid,
) -> Result<Option<LockedProfileVersion>, AppError> {
    sqlx::query_as::<_, LockedProfileVersion>(
        r#"SELECT id, profile_id, status, json_schema
           FROM profile_versions
           WHERE id = $1
           FOR SHARE"#,
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_latest_active_profile_version(
    conn: &mut Connection,
    profile_id: Uuid,
) -> Result<Option<LockedProfileVersion>, AppError> {
    sqlx::query_as::<_, LockedProfileVersion>(
        r#"SELECT id, profile_id, status, json_schema
           FROM profile_versions
           WHERE profile_id = $1
             AND status = 'active'
           ORDER BY version DESC
           LIMIT 1
           FOR SHARE"#,
    )
    .bind(profile_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

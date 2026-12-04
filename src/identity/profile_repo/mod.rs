//! Profile domain operations and shared mutation/event orchestration.
//! Native storage is private to each backend; writes borrow the caller transaction.

mod postgres;
mod sqlite;

use crate::db::Database;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    error::{db_err, AppError},
    models::profile::{
        CreateProfile, CreateProfileVersion, ListProfiles, Profile, ProfileList, ProfileVersion,
        UpdateProfile, UpdateProfileVersion,
    },
};

pub async fn create_profile(pool: &Database, req: CreateProfile) -> Result<Profile, AppError> {
    create_profile_with_audit(pool, false, None, req).await
}

pub async fn create_profile_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    req: CreateProfile,
) -> Result<Profile, AppError> {
    if req.enforced == Some(true) && req.object_kind != "resource" {
        return Err(AppError::bad_request(
            "enforced profiles are currently supported only for object_kind 'resource'",
        ));
    }
    if req.object_kind == "resource"
        && (req.kind.is_empty() || req.kind.trim() != req.kind || req.kind.len() > 255)
    {
        return Err(AppError::bad_request(
            "resource profile kind must be non-empty, without leading or trailing whitespace, and at most 255 bytes",
        ));
    }
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.map_err(db_err)?;
    let profile = match &mut tx {
        crate::db::DbTransaction::Postgres(conn) => postgres::insert_profile(conn, id, req).await?,
        crate::db::DbTransaction::Sqlite(conn) => sqlite::insert_profile(conn, id, req).await?,
    };
    crate::audit::commit_with_observation(
        tx,
        events_enabled,
        &crate::audit::AuditMeta {
            actor_entity_id: actor_id,
            tenant_id: profile.tenant_id,
            target_kind: "profile",
            target_id: Some(profile.id),
            event: "profile.create",
        },
        &serde_json::json!({}),
    )
    .await?;
    Ok(profile)
}

pub async fn get_profile(pool: &Database, id: Uuid) -> Result<Profile, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::get_profile(pool, id).await,
        Database::Sqlite(db) => sqlite::get_profile(&db.pool, id).await,
    }
}

pub async fn list_profiles(pool: &Database, params: ListProfiles) -> Result<ProfileList, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::list_profiles(pool, params).await,
        Database::Sqlite(db) => sqlite::list_profiles(&db.pool, params).await,
    }
}

pub async fn update_profile(
    pool: &Database,
    id: Uuid,
    req: UpdateProfile,
) -> Result<Profile, AppError> {
    update_profile_with_audit(pool, false, None, id, req).await
}

pub async fn update_profile_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    id: Uuid,
    req: UpdateProfile,
) -> Result<Profile, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    // Read immutable `(tenant_id, object_kind, kind)` without locking the row so
    // the enforced-profile advisory lock is acquired before any `profiles` row lock
    // (including `ensure_not_config_managed_in_tx`).
    let existing = peek_profile_in_tx(&mut tx, id)
        .await?
        .ok_or_else(|| AppError::not_found(format!("profile {id} not found")))?;
    if req.enforced == Some(true) && existing.object_kind != "resource" {
        return Err(AppError::bad_request(
            "enforced profiles are currently supported only for object_kind 'resource'",
        ));
    }
    if existing.object_kind == "resource" && (req.enforced.is_some() || req.status.is_some()) {
        if let crate::db::DbTransaction::Postgres(conn) = &mut tx {
            postgres::lock_enforced_profile_exclusive(
                conn,
                existing.tenant_id,
                &existing.object_kind,
                &existing.kind,
            )
            .await?;
        }
    }
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "profiles", id).await?;
    let profile = match &mut tx {
        crate::db::DbTransaction::Postgres(conn) => {
            postgres::update_profile(conn, id, &existing, req).await?
        }
        crate::db::DbTransaction::Sqlite(conn) => {
            sqlite::update_profile(conn, id, &existing, req).await?
        }
    };
    crate::audit::commit_with_observation(
        tx,
        events_enabled,
        &crate::audit::AuditMeta {
            actor_entity_id: actor_id,
            tenant_id: profile.tenant_id,
            target_kind: "profile",
            target_id: Some(id),
            event: "profile.update",
        },
        &serde_json::json!({}),
    )
    .await?;
    Ok(profile)
}

pub async fn create_profile_version(
    pool: &Database,
    profile_id: Uuid,
    req: CreateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    create_profile_version_with_audit(pool, false, None, None, profile_id, req).await
}

pub async fn create_profile_version_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    profile_id: Uuid,
    req: CreateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    let id = Uuid::new_v4();
    let json_schema = json_object_or_default(req.json_schema);
    crate::schema::validate_schema_definition(&json_schema)?;
    let req = CreateProfileVersion {
        json_schema,
        ui_schema: json_object_or_default(req.ui_schema),
        ..req
    };

    let mut tx = pool.begin().await.map_err(db_err)?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "profiles", profile_id).await?;
    let version = match &mut tx {
        crate::db::DbTransaction::Postgres(conn) => {
            postgres::insert_profile_version(conn, id, profile_id, req).await?
        }
        crate::db::DbTransaction::Sqlite(conn) => {
            sqlite::insert_profile_version(conn, id, profile_id, req).await?
        }
    };
    crate::audit::commit_with_observation(
        tx,
        events_enabled,
        &crate::audit::AuditMeta {
            actor_entity_id: actor_id,
            tenant_id,
            target_kind: "profile_version",
            target_id: Some(version.id),
            event: "profile_version.create",
        },
        &serde_json::json!({ "profile_id": profile_id }),
    )
    .await?;
    Ok(version)
}

pub async fn update_profile_version(
    pool: &Database,
    id: Uuid,
    req: UpdateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    update_profile_version_with_audit(pool, false, None, None, id, req).await
}

pub async fn update_profile_version_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    id: Uuid,
    req: UpdateProfileVersion,
) -> Result<ProfileVersion, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let profile_id = match &mut tx {
        crate::db::DbTransaction::Postgres(conn) => postgres::version_profile_id(conn, id).await?,
        crate::db::DbTransaction::Sqlite(conn) => sqlite::version_profile_id(conn, id).await?,
    }
    .ok_or_else(|| AppError::not_found(format!("profile version {id} not found")))?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "profiles", profile_id).await?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "profile_versions", id).await?;
    let version = match &mut tx {
        crate::db::DbTransaction::Postgres(conn) => {
            postgres::update_profile_version(conn, id, req).await?
        }
        crate::db::DbTransaction::Sqlite(conn) => {
            sqlite::update_profile_version(conn, id, req).await?
        }
    };
    crate::audit::commit_with_observation(
        tx,
        events_enabled,
        &crate::audit::AuditMeta {
            actor_entity_id: actor_id,
            tenant_id,
            target_kind: "profile_version",
            target_id: Some(id),
            event: "profile_version.update",
        },
        &serde_json::json!({}),
    )
    .await?;
    Ok(version)
}

pub async fn get_profile_version(pool: &Database, id: Uuid) -> Result<ProfileVersion, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::get_profile_version(pool, id).await,
        Database::Sqlite(db) => sqlite::get_profile_version(&db.pool, id).await,
    }
}

pub async fn get_active_profile_version(
    pool: &Database,
    profile_id: Uuid,
) -> Result<Option<ProfileVersion>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::get_active_profile_version(pool, profile_id).await,
        Database::Sqlite(db) => sqlite::get_active_profile_version(&db.pool, profile_id).await,
    }
}

pub async fn list_profile_versions(
    pool: &Database,
    profile_id: Uuid,
) -> Result<Vec<ProfileVersion>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::list_profile_versions(pool, profile_id).await,
        Database::Sqlite(db) => sqlite::list_profile_versions(&db.pool, profile_id).await,
    }
}

fn json_object_or_default(value: Value) -> Value {
    if value.is_null() {
        serde_json::json!({})
    } else {
        value
    }
}

pub(crate) async fn profile_tenant_target(
    pool: &Database,
    id: Uuid,
) -> std::result::Result<Option<Option<Uuid>>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::profile_tenant_target(pool, id).await,
        Database::Sqlite(db) => sqlite::profile_tenant_target(&db.pool, id).await,
    }
}

pub(crate) async fn profile_version_tenant_target(
    pool: &Database,
    id: Uuid,
) -> std::result::Result<Option<(Uuid, Option<Uuid>)>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::profile_version_tenant_target(pool, id).await,
        Database::Sqlite(db) => sqlite::profile_version_tenant_target(&db.pool, id).await,
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct LockedProfile {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub object_kind: String,
    pub kind: String,
    pub status: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct LockedProfileVersion {
    pub id: Uuid,
    pub profile_id: Uuid,
    pub status: String,
    pub json_schema: Value,
}

pub(crate) async fn peek_profile_in_tx(
    tx: &mut crate::db::DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<LockedProfile>, AppError> {
    match tx {
        crate::db::DbTransaction::Postgres(conn) => postgres::peek_profile(conn, id).await,
        crate::db::DbTransaction::Sqlite(conn) => sqlite::peek_profile(conn, id).await,
    }
}

pub(crate) async fn lock_profile_in_tx(
    tx: &mut crate::db::DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<LockedProfile>, AppError> {
    match tx {
        crate::db::DbTransaction::Postgres(conn) => postgres::lock_profile(conn, id).await,
        crate::db::DbTransaction::Sqlite(conn) => sqlite::lock_profile(conn, id).await,
    }
}

pub(crate) async fn lock_enforced_profile_in_tx(
    tx: &mut crate::db::DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    object_kind: &str,
    kind: &str,
) -> Result<Option<LockedProfile>, AppError> {
    match tx {
        crate::db::DbTransaction::Postgres(conn) => {
            postgres::lock_enforced_profile(conn, tenant_id, object_kind, kind).await
        }
        crate::db::DbTransaction::Sqlite(conn) => {
            sqlite::lock_enforced_profile(conn, tenant_id, object_kind, kind).await
        }
    }
}

pub(crate) async fn lock_profile_version_in_tx(
    tx: &mut crate::db::DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<LockedProfileVersion>, AppError> {
    match tx {
        crate::db::DbTransaction::Postgres(conn) => postgres::lock_profile_version(conn, id).await,
        crate::db::DbTransaction::Sqlite(conn) => sqlite::lock_profile_version(conn, id).await,
    }
}

pub(crate) async fn lock_latest_active_profile_version_in_tx(
    tx: &mut crate::db::DbTransaction<'_>,
    profile_id: Uuid,
) -> Result<Option<LockedProfileVersion>, AppError> {
    match tx {
        crate::db::DbTransaction::Postgres(conn) => {
            postgres::lock_latest_active_profile_version(conn, profile_id).await
        }
        crate::db::DbTransaction::Sqlite(conn) => {
            sqlite::lock_latest_active_profile_version(conn, profile_id).await
        }
    }
}

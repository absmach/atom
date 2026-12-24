//! Domain storage operations borrowing the caller transaction.

mod postgres;
mod sqlite;
use super::*;

pub(super) async fn fetch_entity<'e, E: crate::db::IntoTarget<'e>>(
    executor: E,
    id: Uuid,
) -> Result<Entity, AppError> {
    match executor.into_target() {
        crate::db::Target::PoolPostgres(executor) => postgres::fetch_entity(executor, id).await,
        crate::db::Target::ConnectionPostgres(executor) => {
            postgres::fetch_entity(executor, id).await
        }
        crate::db::Target::PoolSqlite(executor) => sqlite::fetch_entity(executor, id).await,
        crate::db::Target::ConnectionSqlite(executor) => sqlite::fetch_entity(executor, id).await,
    }
}

pub(super) async fn get_session(pool: &Database, id: Uuid) -> Result<Session, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::get_session(pool, id).await,
        Database::Sqlite(db) => sqlite::get_session(&db.pool, id).await,
    }
}

pub(super) async fn revoke_session_in_tx(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::revoke_session_in_tx(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::revoke_session_in_tx(conn, id).await,
    }
}

pub(super) async fn add_authenticated_user_membership_in_tx(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<(), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::add_authenticated_user_membership_in_tx(conn, entity_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::add_authenticated_user_membership_in_tx(conn, entity_id).await
        }
    }
}

pub(super) async fn insert_session(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::insert_session(conn, id, entity_id, expires_at).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::insert_session(conn, id, entity_id, expires_at).await
        }
    }
}

pub(super) async fn extend_session(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::extend_session(conn, id, entity_id, expires_at).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::extend_session(conn, id, entity_id, expires_at).await
        }
    }
}

pub(super) async fn active_entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::active_entity_tenant(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::active_entity_tenant(conn, id).await,
    }
}

pub(super) async fn lock_active_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<(EntityKind, Option<Uuid>)>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::lock_active_entity(conn, id, tenant_id).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_active_entity(conn, id, tenant_id).await,
    }
}

pub(super) struct NewEntity {
    pub id: Uuid,
    pub kind: EntityKind,
    pub name: String,
    pub alias: Option<String>,
    pub external_id: Option<String>,
    pub tenant_id: Option<Uuid>,
    pub attributes: Value,
}

pub(super) async fn insert_entity(
    conn: &mut DbTransaction<'_>,
    entity: NewEntity,
) -> Result<Entity, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::insert_entity(conn, entity).await,
        DbTransaction::Sqlite(conn) => sqlite::insert_entity(conn, entity).await,
    }
}

/// The entities matching `params`; with `within`, only those the caller may
/// read, filtered, ordered, paged and counted on the same snapshot.
pub(super) async fn list_entities(
    tx: &mut DbTransaction<'_>,
    params: ListEntities,
    within: Option<&atom_app::Readable>,
) -> Result<EntityList, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::list_entities(conn, params, within).await,
        DbTransaction::Sqlite(conn) => sqlite::list_entities(conn, params, within).await,
    }
}

pub(super) async fn entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::entity_tenant(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::entity_tenant(conn, id).await,
    }
}

pub(super) async fn lock_entity_update(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    current_tenant_id: Option<Uuid>,
) -> Result<Option<LockedEntityUpdate>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::lock_entity_update(conn, id, current_tenant_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::lock_entity_update(conn, id, current_tenant_id).await
        }
    }
}

pub(super) async fn name_is_in_use(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    name: &str,
) -> Result<bool, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::name_is_in_use(conn, id, name).await,
        DbTransaction::Sqlite(conn) => sqlite::name_is_in_use(conn, id, name).await,
    }
}

pub(super) struct EntityChanges {
    pub id: Uuid,
    pub request: UpdateEntity,
    pub attributes: Option<Value>,
    pub alias_is_set: bool,
    pub alias: Option<String>,
    pub external_id_is_set: bool,
    pub external_id: Option<String>,
}

pub(super) async fn update_entity(
    conn: &mut DbTransaction<'_>,
    changes: EntityChanges,
) -> Result<Entity, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::update_entity(conn, changes).await,
        DbTransaction::Sqlite(conn) => sqlite::update_entity(conn, changes).await,
    }
}

pub(super) async fn lock_entity(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::lock_entity(conn, entity_id, tenant_id).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_entity(conn, entity_id, tenant_id).await,
    }
}

pub(super) async fn deactivate_entity_email_in_tx(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<(), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::deactivate_entity_email_in_tx(conn, entity_id).await
        }
        DbTransaction::Sqlite(conn) => sqlite::deactivate_entity_email_in_tx(conn, entity_id).await,
    }
}

pub(super) async fn invalidate_email_tokens_in_tx(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
) -> Result<(), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::invalidate_email_tokens_in_tx(conn, email_id).await
        }
        DbTransaction::Sqlite(conn) => sqlite::invalidate_email_tokens_in_tx(conn, email_id).await,
    }
}

pub(super) async fn sync_entity_email(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    email: String,
) -> Result<(), AppError> {
    let existing = match conn {
        DbTransaction::Postgres(c) => postgres::email_for_sync(c, entity_id).await?,
        DbTransaction::Sqlite(c) => sqlite::email_for_sync(c, entity_id).await?,
    };
    match existing {
        Some((email_id, current_email)) if current_email != email => {
            invalidate_email_tokens_in_tx(conn, email_id).await?;
            match conn {
                DbTransaction::Postgres(c) => {
                    postgres::replace_email(c, entity_id, email_id, &email).await
                }
                DbTransaction::Sqlite(c) => {
                    sqlite::replace_email(c, entity_id, email_id, &email).await
                }
            }
        }
        Some((email_id, _)) => match conn {
            DbTransaction::Postgres(c) => postgres::reactivate_email(c, email_id).await,
            DbTransaction::Sqlite(c) => sqlite::reactivate_email(c, email_id).await,
        },
        None => match conn {
            DbTransaction::Postgres(c) => postgres::insert_email(c, entity_id, &email).await,
            DbTransaction::Sqlite(c) => sqlite::insert_email(c, entity_id, &email).await,
        },
    }
}

pub(super) async fn list_owned(pool: &Database, owner_id: Uuid) -> Result<Vec<Entity>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::list_owned(pool, owner_id).await,
        Database::Sqlite(db) => sqlite::list_owned(&db.pool, owner_id).await,
    }
}

/// The relation of the ownership removed, if there was one.
pub(super) async fn delete_ownership(
    tx: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Option<String>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::delete_ownership(conn, owner_id, owned_id).await,
        DbTransaction::Sqlite(conn) => sqlite::delete_ownership(conn, owner_id, owned_id).await,
    }
}

pub(super) async fn entity_tenant_including_deleted(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::entity_tenant_including_deleted(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::entity_tenant_including_deleted(conn, id).await,
    }
}

pub(super) async fn entity_revocation_ids(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(Vec<Uuid>, Vec<Uuid>), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::entity_revocation_ids(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::entity_revocation_ids(conn, id).await,
    }
}

pub(super) async fn deactivate_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    actor_id: Option<Uuid>,
    deleted_by: Option<Uuid>,
) -> Result<(Option<Uuid>, Vec<(Uuid, String, Option<Uuid>)>), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::deactivate_entity(conn, id, actor_id, deleted_by).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::deactivate_entity(conn, id, actor_id, deleted_by).await
        }
    }
}

pub(super) async fn deleted_entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::deleted_entity_tenant(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::deleted_entity_tenant(conn, id).await,
    }
}

pub(super) async fn entity_restore_snapshot(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    expected_tenant_id: Option<Uuid>,
) -> Result<Option<(Option<Uuid>, bool, DateTime<Utc>)>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::entity_restore_snapshot(conn, id, expected_tenant_id).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::entity_restore_snapshot(conn, id, expected_tenant_id).await
        }
    }
}

pub(super) async fn restore_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_deleted_at: DateTime<Utc>,
) -> Result<(), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::restore_entity(conn, id, entity_deleted_at).await
        }
        DbTransaction::Sqlite(conn) => sqlite::restore_entity(conn, id, entity_deleted_at).await,
    }
}

pub(super) async fn purge_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(Option<Uuid>, Vec<Uuid>), AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::purge_entity(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::purge_entity(conn, id).await,
    }
}

pub(super) async fn ownership_entities(
    conn: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Vec<(Uuid, Option<Uuid>)>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::ownership_entities(conn, owner_id, owned_id).await
        }
        DbTransaction::Sqlite(conn) => sqlite::ownership_entities(conn, owner_id, owned_id).await,
    }
}

pub(super) async fn lock_ownership_entities(
    conn: &mut DbTransaction<'_>,
    entity_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => postgres::lock_ownership_entities(conn, entity_ids).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_ownership_entities(conn, entity_ids).await,
    }
}

pub(super) async fn upsert_ownership(
    conn: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
    relation: String,
) -> Result<Ownership, AppError> {
    match conn {
        DbTransaction::Postgres(conn) => {
            postgres::upsert_ownership(conn, owner_id, owned_id, relation).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::upsert_ownership(conn, owner_id, owned_id, relation).await
        }
    }
}

pub(super) async fn credential_tenant_id(
    pool: &Database,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    match pool {
        Database::Postgres(pool) => {
            postgres::credential_tenant_id(pool, entity_id, credential_id).await
        }
        Database::Sqlite(db) => {
            sqlite::credential_tenant_id(&db.pool, entity_id, credential_id).await
        }
    }
}

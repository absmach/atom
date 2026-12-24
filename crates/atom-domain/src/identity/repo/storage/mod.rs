//! Domain storage operations borrowing the caller transaction.

mod postgres;
mod sqlite;
use super::*;
use crate::db::{on_db, on_pool, on_tx};

pub(super) async fn fetch_entity<'e, E: crate::db::IntoTarget<'e>>(
    executor: E,
    id: Uuid,
) -> Result<Entity, AppError> {
    on_db!(executor, |executor| {
        sqlx::query_as::<_, Entity>(
        r#"SELECT id, kind, name, alias, external_id, tenant_id, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by, revision
           FROM entities
           WHERE id = $1 AND deleted_at IS NULL"#,
    )
    .bind(id)
    .fetch_one(executor)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("entity {id} not found")),
        other => AppError::Database(other),
    })
    })
}

pub(super) async fn get_session(pool: &Database, id: Uuid) -> Result<Session, AppError> {
    on_pool!(pool, get_session(id))
}

pub(super) async fn revoke_session_in_tx(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(), AppError> {
    on_tx!(conn, revoke_session_in_tx(id))
}

pub(super) async fn add_authenticated_user_membership_in_tx(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(conn, |conn| {
        sqlx::query(
            r#"INSERT INTO principal_group_members (group_id, entity_id)
           VALUES ($1, $2)
           ON CONFLICT DO NOTHING"#,
        )
        .bind(AUTHENTICATED_USERS_GROUP_ID)
        .bind(entity_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn insert_session(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    on_tx!(conn, insert_session(id, entity_id, expires_at))
}

pub(super) async fn extend_session(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    on_tx!(conn, extend_session(id, entity_id, expires_at))
}

pub(super) async fn active_entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    on_tx!(conn, |conn| sqlx::query_scalar(
        r#"SELECT tenant_id
           FROM entities
           WHERE id = $1 AND status = 'active' AND deleted_at IS NULL"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err))
}

pub(super) async fn lock_active_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<(EntityKind, Option<Uuid>)>, AppError> {
    on_tx!(conn, lock_active_entity(id, tenant_id))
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
    on_tx!(conn, insert_entity(entity))
}

/// The entities matching `params`; with `within`, only those the caller may
/// read, filtered, ordered, paged and counted on the same snapshot.
pub(super) async fn list_entities(
    tx: &mut DbTransaction<'_>,
    params: ListEntities,
    within: Option<&atom_app::Readable>,
) -> Result<EntityList, AppError> {
    on_tx!(tx, list_entities(params, within))
}

pub(super) async fn entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    on_tx!(conn, |conn| sqlx::query_scalar(
        "SELECT tenant_id FROM entities WHERE id = $1 AND deleted_at IS NULL"
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err))
}

pub(super) async fn lock_entity_update(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    current_tenant_id: Option<Uuid>,
) -> Result<Option<LockedEntityUpdate>, AppError> {
    on_tx!(conn, lock_entity_update(id, current_tenant_id))
}

pub(super) async fn name_is_in_use(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    name: &str,
) -> Result<bool, AppError> {
    on_tx!(conn, name_is_in_use(id, name))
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
    on_tx!(conn, update_entity(changes))
}

pub(super) async fn lock_entity(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
    on_tx!(conn, lock_entity(entity_id, tenant_id))
}

pub(super) async fn deactivate_entity_email_in_tx(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(conn, |conn| {
        sqlx::query(
            "UPDATE email_verification_tokens
         SET consumed_at = now()
         WHERE email_id IN (SELECT id FROM entity_emails WHERE entity_id = $1)
           AND consumed_at IS NULL",
        )
        .bind(entity_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE password_reset_tokens
         SET consumed_at = now()
         WHERE email_id IN (SELECT id FROM entity_emails WHERE entity_id = $1)
           AND consumed_at IS NULL",
        )
        .bind(entity_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE entity_emails SET deleted_at = now(), updated_at = now()
         WHERE entity_id = $1 AND deleted_at IS NULL",
        )
        .bind(entity_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn invalidate_email_tokens_in_tx(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
) -> Result<(), AppError> {
    on_tx!(conn, |conn| {
        sqlx::query(
            "UPDATE email_verification_tokens SET consumed_at = now()
         WHERE email_id = $1 AND consumed_at IS NULL",
        )
        .bind(email_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE password_reset_tokens SET consumed_at = now()
         WHERE email_id = $1 AND consumed_at IS NULL",
        )
        .bind(email_id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn sync_entity_email(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    email: String,
) -> Result<(), AppError> {
    let existing: Option<(Uuid, String)> = on_tx!(conn, |conn, locking| {
        sqlx::query_as(&format!(
            "SELECT id,email FROM entity_emails WHERE entity_id=$1 {}",
            locking("FOR UPDATE")
        ))
        .bind(entity_id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
    })?;
    match existing {
        Some((email_id, current_email)) if current_email != email => {
            invalidate_email_tokens_in_tx(conn, email_id).await?;
            on_tx!(conn, |conn| {
                sqlx::query("UPDATE entity_emails SET email=$2, verified_at=NULL, deleted_at=NULL, updated_at=now() WHERE id=$1").bind(email_id).bind(&email).execute(&mut *conn).await.map_err(entity_write_conflict)?;
                sqlx::query("UPDATE credentials SET identifier=$2 WHERE entity_id=$1 AND kind='password' AND status='active'").bind(entity_id).bind(&email).execute(conn).await.map_err(db_err)?;
                Ok(())
            })
        }
        Some((email_id, _)) => on_tx!(conn, |conn| {
            sqlx::query("UPDATE entity_emails SET deleted_at=NULL, updated_at=now() WHERE id=$1")
                .bind(email_id)
                .execute(conn)
                .await
                .map_err(db_err)?;
            Ok(())
        }),
        None => on_tx!(conn, |conn| {
            sqlx::query("INSERT INTO entity_emails (id,entity_id,email) VALUES ($1,$2,$3)")
                .bind(Uuid::new_v4())
                .bind(entity_id)
                .bind(&email)
                .execute(conn)
                .await
                .map_err(entity_write_conflict)?;
            Ok(())
        }),
    }
}

pub(super) async fn list_owned(pool: &Database, owner_id: Uuid) -> Result<Vec<Entity>, AppError> {
    on_pool!(pool, |pool| {
        sqlx::query_as::<_, Entity>(
        r#"SELECT e.id, e.kind, e.name, e.alias, e.external_id, e.tenant_id, e.status, e.attributes, e.deleted_at, e.deleted_by,
                  e.created_at, e.updated_at, e.managed_by, e.revision
           FROM entities e
           JOIN ownerships o ON o.owned_id = e.id
           WHERE o.owner_id = $1 AND e.deleted_at IS NULL
           ORDER BY e.created_at DESC"#,
    )
    .bind(owner_id)
    .fetch_all(pool)
    .await
    .map_err(db_err)
    })
}

/// The relation of the ownership removed, if there was one.
pub(super) async fn delete_ownership(
    tx: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Option<String>, AppError> {
    on_tx!(tx, |conn| sqlx::query_scalar(
        "DELETE FROM ownerships WHERE owner_id = $1 AND owned_id = $2 RETURNING relation",
    )
    .bind(owner_id)
    .bind(owned_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err))
}

pub(super) async fn entity_tenant_including_deleted(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    on_tx!(conn, entity_tenant_including_deleted(id))
}

pub(super) async fn entity_revocation_ids(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(Vec<Uuid>, Vec<Uuid>), AppError> {
    on_tx!(conn, entity_revocation_ids(id))
}

pub(super) async fn deactivate_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    actor_id: Option<Uuid>,
    deleted_by: Option<Uuid>,
) -> Result<(Option<Uuid>, Vec<(Uuid, String, Option<Uuid>)>), AppError> {
    on_tx!(conn, deactivate_entity(id, actor_id, deleted_by))
}

pub(super) async fn deleted_entity_tenant(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    on_tx!(conn, deleted_entity_tenant(id))
}

pub(super) async fn entity_restore_snapshot(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    expected_tenant_id: Option<Uuid>,
) -> Result<Option<(Option<Uuid>, bool, DateTime<Utc>)>, AppError> {
    on_tx!(conn, |conn| sqlx::query_as(
        "SELECT e.tenant_id, (t.deleted_at IS NOT NULL), e.deleted_at
         FROM entities e
         LEFT JOIN tenants t ON t.id = e.tenant_id
         WHERE e.id = $1
           AND e.tenant_id IS NOT DISTINCT FROM $2
           AND e.deleted_at IS NOT NULL",
    )
    .bind(id)
    .bind(expected_tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err))
}

pub(super) async fn restore_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_deleted_at: DateTime<Utc>,
) -> Result<(), AppError> {
    on_tx!(conn, restore_entity(id, entity_deleted_at))
}

pub(super) async fn purge_entity(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<(Option<Uuid>, Vec<Uuid>), AppError> {
    on_tx!(conn, purge_entity(id))
}

pub(super) async fn ownership_entities(
    conn: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Vec<(Uuid, Option<Uuid>)>, AppError> {
    on_tx!(conn, ownership_entities(owner_id, owned_id))
}

pub(super) async fn lock_ownership_entities(
    conn: &mut DbTransaction<'_>,
    entity_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    on_tx!(conn, lock_ownership_entities(entity_ids))
}

pub(super) async fn upsert_ownership(
    conn: &mut DbTransaction<'_>,
    owner_id: Uuid,
    owned_id: Uuid,
    relation: String,
) -> Result<Ownership, AppError> {
    on_tx!(conn, |conn| sqlx::query_as::<_, Ownership>(
        r#"INSERT INTO ownerships (owner_id, owned_id, relation)
           VALUES ($1, $2, $3)
           ON CONFLICT (owner_id, owned_id) DO UPDATE SET relation = EXCLUDED.relation
           RETURNING owner_id, owned_id, relation, created_at"#,
    )
    .bind(owner_id)
    .bind(owned_id)
    .bind(relation)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err))
}

pub(super) async fn credential_tenant_id(
    pool: &Database,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    on_pool!(pool, |pool| {
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT e.tenant_id FROM credentials c JOIN entities e ON e.id = c.entity_id WHERE c.id = $1 AND c.entity_id = $2").bind(credential_id).bind(entity_id).fetch_optional(pool).await.map_err(db_err)?.ok_or_else(||AppError::not_found("credential not found"))
    })
}

fn entity_order_by(order: EntityOrderField, dir: SortDir) -> &'static str {
    match (order, dir) {
        (EntityOrderField::CreatedAt, SortDir::Asc) => "e.created_at ASC, e.id ASC",
        (EntityOrderField::CreatedAt, SortDir::Desc) => "e.created_at DESC, e.id ASC",
        (EntityOrderField::UpdatedAt, SortDir::Asc) => "e.updated_at ASC NULLS LAST, e.id ASC",
        (EntityOrderField::UpdatedAt, SortDir::Desc) => "e.updated_at DESC NULLS LAST, e.id ASC",
        (EntityOrderField::Name, SortDir::Asc) => "lower(e.name) ASC, e.id ASC",
        (EntityOrderField::Name, SortDir::Desc) => "lower(e.name) DESC, e.id ASC",
        (EntityOrderField::Username, SortDir::Asc) => "lower(e.name) ASC, e.id ASC",
        (EntityOrderField::Username, SortDir::Desc) => "lower(e.name) DESC, e.id ASC",
        (EntityOrderField::FirstName, SortDir::Asc) => {
            "lower(COALESCE(e.attributes->>'first_name', '')) ASC, e.id ASC"
        }
        (EntityOrderField::FirstName, SortDir::Desc) => {
            "lower(COALESCE(e.attributes->>'first_name', '')) DESC, e.id ASC"
        }
        (EntityOrderField::LastName, SortDir::Asc) => {
            "lower(COALESCE(e.attributes->>'last_name', '')) ASC, e.id ASC"
        }
        (EntityOrderField::LastName, SortDir::Desc) => {
            "lower(COALESCE(e.attributes->>'last_name', '')) DESC, e.id ASC"
        }
        (EntityOrderField::Email, SortDir::Asc) => {
            "lower(COALESCE(e.attributes->>'email', '')) ASC, e.id ASC"
        }
        (EntityOrderField::Email, SortDir::Desc) => {
            "lower(COALESCE(e.attributes->>'email', '')) DESC, e.id ASC"
        }
        (EntityOrderField::Kind, SortDir::Asc) => "e.kind ASC, e.id ASC",
        (EntityOrderField::Kind, SortDir::Desc) => "e.kind DESC, e.id ASC",
        (EntityOrderField::Status, SortDir::Asc) => "e.status ASC, e.id ASC",
        (EntityOrderField::Status, SortDir::Desc) => "e.status DESC, e.id ASC",
    }
}

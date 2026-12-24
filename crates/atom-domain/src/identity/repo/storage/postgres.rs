use super::*;

pub(super) async fn fetch_entity<'e, E: sqlx::Executor<'e, Database = sqlx::Postgres>>(
    executor: E,
    id: Uuid,
) -> Result<Entity, AppError> {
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
}

pub(super) async fn get_session(pool: &sqlx::PgPool, id: Uuid) -> Result<Session, AppError> {
    sqlx::query_as::<_, Session>(
        "SELECT id, entity_id, expires_at, revoked_at, created_at FROM sessions WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("session {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn revoke_session_in_tx(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<(), AppError> {
    let result =
        sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found(format!(
            "session {id} not found or already revoked"
        )));
    }
    Ok(())
}

pub(super) async fn add_authenticated_user_membership_in_tx(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
) -> Result<(), AppError> {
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
}

pub(super) async fn insert_session(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    sqlx::query_as::<_, Session>(
        r#"INSERT INTO sessions (id, entity_id, expires_at)
           VALUES ($1, $2, $3)
           RETURNING id, entity_id, expires_at, revoked_at, created_at"#,
    )
    .bind(id)
    .bind(entity_id)
    .bind(expires_at)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn extend_session(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    sqlx::query_as::<_, Session>(
        r#"UPDATE sessions
           SET expires_at = GREATEST(expires_at, $3)
           WHERE id = $1
             AND entity_id = $2
             AND revoked_at IS NULL
             AND expires_at > now()
           RETURNING id, entity_id, expires_at, revoked_at, created_at"#,
    )
    .bind(id)
    .bind(entity_id)
    .bind(expires_at)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::unauthorized("session is not refreshable"))
}

pub(super) async fn active_entity_tenant(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar(
        r#"SELECT tenant_id
           FROM entities
           WHERE id = $1 AND status = 'active' AND deleted_at IS NULL"#,
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_active_entity(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<(EntityKind, Option<Uuid>)>, AppError> {
    // Guard status and ownership without conflicting with the KEY SHARE locks
    // taken by audit_logs foreign keys after another mutation commits. An
    // exclusive entity lock here can deadlock with that audit insert: this
    // transaction already holds the tenant lock, while the insert holds the
    // entity key lock and next needs the tenant key lock. NO KEY UPDATE still
    // serializes every entity update/delete and other active-entity guards.
    //
    // Lock the caller's registry row first, then read its state in a second
    // statement: its status lives in its kind's table, and only a statement
    // started after the lock is granted sees a write that held it (a
    // deactivation, say).
    sqlx::query("SELECT 1 FROM principals WHERE id = $1 FOR NO KEY UPDATE")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    sqlx::query_as(
        r#"SELECT kind, tenant_id
           FROM entities
           WHERE id = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND status = 'active'
             AND deleted_at IS NULL"#,
    )
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn insert_entity(
    conn: &mut sqlx::PgConnection,
    entity: NewEntity,
) -> Result<Entity, AppError> {
    sqlx::query_as::<_, Entity>(
        r#"INSERT INTO entities
           (id, kind, name, alias, external_id, tenant_id, attributes)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           RETURNING id, kind, name, alias, external_id, tenant_id, status, attributes, deleted_at, deleted_by,
                     created_at, updated_at, managed_by, revision"#,
    )
    .bind(entity.id)
    .bind(entity.kind)
    .bind(entity.name)
    .bind(entity.alias)
    .bind(entity.external_id)
    .bind(entity.tenant_id)
    .bind(entity.attributes)
    .fetch_one(&mut *conn)
    .await
    .map_err(entity_write_conflict)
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

pub(super) async fn list_entities(
    conn: &mut sqlx::PgConnection,
    params: ListEntities,
    within: Option<&atom_app::Readable>,
) -> Result<EntityList, AppError> {
    // What the caller may read, after the query's own values.
    let readable = |before| within.map_or("TRUE".to_string(), |r| r.filter("e.id", before));
    let (items_within, total_within) = (readable(9), readable(7));
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let kind = params.kind;
    let tenant_id = params.tenant_id;
    let status = params.status;
    let deleted = params.deleted.as_str();
    let id = search_pattern(params.id);
    let q = search_pattern(params.q);
    let external_id = crate::models::external_id::normalize_external_id(params.external_id);
    let order_by = entity_order_by(params.order, params.dir);

    let items_sql = format!(
        r#"SELECT e.id, e.kind, e.name, e.alias, e.external_id, e.tenant_id, e.status, e.attributes, e.deleted_at, e.deleted_by,
                  e.created_at, e.updated_at, e.managed_by, e.revision
           FROM entities e
           WHERE ($1::text IS NULL OR e.kind = $1)
             AND ($2::uuid IS NULL OR e.tenant_id = $2)
             AND ($3::text IS NULL OR e.status = $3)
             AND ($4::text IS NULL OR e.name ILIKE $4 OR e.alias ILIKE $4)
             AND ($7::text = 'all'
                  OR ($7::text = 'live' AND e.deleted_at IS NULL)
                  OR ($7::text = 'deleted' AND e.deleted_at IS NOT NULL))
             AND ($8::text IS NULL OR e.external_id = $8)
             AND ($9::text IS NULL OR e.id::text ILIKE $9)
             AND ({items_within})
           ORDER BY {order_by}
           LIMIT $5 OFFSET $6"#,
    );
    let items = sqlx::query_as::<_, Entity>(&items_sql)
        .bind(kind.clone())
        .bind(tenant_id)
        .bind(status.clone())
        .bind(q.clone())
        .bind(limit)
        .bind(offset)
        .bind(deleted)
        .bind(external_id.clone())
        .bind(id.clone());
    let items = bind_readable!(items, within)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;

    let total_sql = format!(
        r#"SELECT COUNT(*)
           FROM entities e
           WHERE ($1::text IS NULL OR e.kind = $1)
             AND ($2::uuid IS NULL OR e.tenant_id = $2)
             AND ($3::text IS NULL OR e.status = $3)
             AND ($4::text IS NULL OR e.name ILIKE $4 OR e.alias ILIKE $4)
             AND ($5::text = 'all'
                  OR ($5::text = 'live' AND e.deleted_at IS NULL)
                  OR ($5::text = 'deleted' AND e.deleted_at IS NOT NULL))
             AND ($6::text IS NULL OR e.external_id = $6)
             AND ($7::text IS NULL OR e.id::text ILIKE $7)
             AND ({total_within})"#,
    );
    let total = sqlx::query_scalar::<_, i64>(&total_sql)
        .bind(kind)
        .bind(tenant_id)
        .bind(status)
        .bind(q)
        .bind(deleted)
        .bind(external_id)
        .bind(id);
    let total: i64 = bind_readable!(total, within)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;

    Ok(EntityList { items, total })
}

pub(super) async fn entity_tenant(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar("SELECT tenant_id FROM entities WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn lock_entity_update(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    current_tenant_id: Option<Uuid>,
) -> Result<Option<LockedEntityUpdate>, AppError> {
    sqlx::query(atom_app::LOCK_CALLERS)
        .bind([id].as_slice())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    sqlx::query_as::<_, LockedEntityUpdate>(
        r#"SELECT kind, name, attributes FROM entities
           WHERE id = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND deleted_at IS NULL"#,
    )
    .bind(id)
    .bind(current_tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn name_is_in_use(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    name: &str,
) -> Result<bool, AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(name)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    let name_in_use: bool = sqlx::query_scalar(
        "SELECT EXISTS (
                    SELECT 1 FROM entities
                    WHERE id <> $1 AND name = $2 AND deleted_at IS NULL
                )",
    )
    .bind(id)
    .bind(name)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;

    Ok(name_in_use)
}

pub(super) async fn update_entity(
    conn: &mut sqlx::PgConnection,
    changes: EntityChanges,
) -> Result<Entity, AppError> {
    let EntityChanges {
        id,
        request: req,
        attributes,
        alias_is_set,
        alias,
        external_id_is_set,
        external_id,
    } = changes;
    sqlx::query_as::<_, Entity>(
        r#"UPDATE entities
           SET name               = COALESCE($2, name),
               kind               = COALESCE($3, kind),
               tenant_id          = COALESCE($4, tenant_id),
               status             = COALESCE($5, status),
               attributes         = COALESCE($6, attributes),
               alias              = CASE WHEN $7 THEN $8 ELSE alias END,
               external_id        = CASE WHEN $9 THEN $10 ELSE external_id END,
               revision = revision + 1,
               updated_at         = now()
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING id, kind, name, alias, external_id, tenant_id, status, attributes, deleted_at, deleted_by,
                     created_at, updated_at, managed_by, revision"#,
    )
    .bind(id)
    .bind(req.name)
    .bind(req.kind)
    .bind(req.tenant_id)
    .bind(req.status)
    .bind(attributes)
    .bind(alias_is_set)
    .bind(alias)
    .bind(external_id_is_set)
    .bind(external_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("entity {id} not found")),
        other => entity_write_conflict(other),
    })
}

pub(super) async fn lock_entity(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query(atom_app::LOCK_CALLERS)
        .bind([entity_id].as_slice())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    sqlx::query_scalar(
        r#"SELECT id FROM entities
           WHERE id = $1
             AND tenant_id IS NOT DISTINCT FROM $2
             AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn deactivate_entity_email_in_tx(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
) -> Result<(), AppError> {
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
}

pub(super) async fn invalidate_email_tokens_in_tx(
    conn: &mut sqlx::PgConnection,
    email_id: Uuid,
) -> Result<(), AppError> {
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
}

pub(super) async fn email_for_sync(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
) -> Result<Option<(Uuid, String)>, AppError> {
    sqlx::query_as("SELECT id,email FROM entity_emails WHERE entity_id=$1 FOR UPDATE")
        .bind(entity_id)
        .fetch_optional(conn)
        .await
        .map_err(db_err)
}
pub(super) async fn replace_email(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
    email_id: Uuid,
    email: &str,
) -> Result<(), AppError> {
    sqlx::query("UPDATE entity_emails SET email=$2, verified_at=NULL, deleted_at=NULL, updated_at=now() WHERE id=$1").bind(email_id).bind(email).execute(&mut *conn).await.map_err(entity_write_conflict)?;
    sqlx::query("UPDATE credentials SET identifier=$2 WHERE entity_id=$1 AND kind='password' AND status='active'").bind(entity_id).bind(email).execute(conn).await.map_err(db_err)?;
    Ok(())
}
pub(super) async fn reactivate_email(
    conn: &mut sqlx::PgConnection,
    email_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("UPDATE entity_emails SET deleted_at=NULL, updated_at=now() WHERE id=$1")
        .bind(email_id)
        .execute(conn)
        .await
        .map_err(db_err)?;
    Ok(())
}
pub(super) async fn insert_email(
    conn: &mut sqlx::PgConnection,
    entity_id: Uuid,
    email: &str,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO entity_emails (id,entity_id,email) VALUES ($1,$2,$3)")
        .bind(Uuid::new_v4())
        .bind(entity_id)
        .bind(email)
        .execute(conn)
        .await
        .map_err(entity_write_conflict)?;
    Ok(())
}

pub(super) async fn list_owned(
    pool: &sqlx::PgPool,
    owner_id: Uuid,
) -> Result<Vec<Entity>, AppError> {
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
}

pub(super) async fn delete_ownership(
    conn: &mut sqlx::PgConnection,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Option<String>, AppError> {
    sqlx::query_scalar(
        "DELETE FROM ownerships WHERE owner_id = $1 AND owned_id = $2 RETURNING relation",
    )
    .bind(owner_id)
    .bind(owned_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn entity_tenant_including_deleted(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar("SELECT tenant_id FROM entities WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn entity_revocation_ids(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<(Vec<Uuid>, Vec<Uuid>), AppError> {
    let session_ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM sessions WHERE entity_id = $1 AND revoked_at IS NULL")
            .bind(id)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    // Restricted to the one credential kind this codebase caches under
    // `CacheCategory::Credential` (certificates are tracked via the CRL
    // instead, not this cache).
    let credential_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM credentials WHERE entity_id = $1 AND status = 'active' AND kind = $2",
    )
    .bind(id)
    .bind(crate::models::enums::CredentialKind::AccessToken)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;

    Ok((session_ids, credential_ids))
}

pub(super) async fn deactivate_entity(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    actor_id: Option<Uuid>,
    deleted_by: Option<Uuid>,
) -> Result<(Option<Uuid>, Vec<(Uuid, String, Option<Uuid>)>), AppError> {
    let tenant_id: Option<Uuid> = sqlx::query_scalar(
        "UPDATE entities
         SET status = 'inactive', deleted_at = now(), deleted_by = $2, updated_at = now()
         WHERE id = $1 AND deleted_at IS NULL
         RETURNING tenant_id",
    )
    .bind(id)
    .bind(deleted_by)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::not_found(format!("entity {id} not found")))?;

    let revoked: Vec<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
        r#"UPDATE credentials
           SET status = 'revoked',
               metadata = CASE
                   WHEN kind = 'certificate'
                   THEN metadata || jsonb_build_object(
                       'revoked_at', now(),
                       'revocation_reason', 'entity_deleted',
                       'revoked_by_entity_id', $2::uuid
                   )
                   ELSE metadata
               END
           WHERE entity_id = $1 AND status = 'active'
           RETURNING id, kind, issuer_id"#,
    )
    .bind(id)
    .bind(actor_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE sessions SET revoked_at = now() WHERE entity_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;

    sqlx::query(
        "UPDATE entity_emails
         SET deleted_at = (SELECT deleted_at FROM entities WHERE id = $1), updated_at = now()
         WHERE entity_id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;

    Ok((tenant_id, revoked))
}

pub(super) async fn deleted_entity_tenant(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar("SELECT tenant_id FROM entities WHERE id = $1 AND deleted_at IS NOT NULL")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn entity_restore_snapshot(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    expected_tenant_id: Option<Uuid>,
) -> Result<Option<(Option<Uuid>, bool, DateTime<Utc>)>, AppError> {
    sqlx::query_as(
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
    .map_err(db_err)
}

pub(super) async fn restore_entity(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    entity_deleted_at: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE entity_emails
         SET deleted_at = NULL, updated_at = now()
         WHERE entity_id = $1 AND deleted_at = $2",
    )
    .bind(id)
    .bind(entity_deleted_at)
    .execute(&mut *conn)
    .await
    .map_err(restore_conflict)?;

    sqlx::query(
        "UPDATE entities
         SET status = 'active', deleted_at = NULL, deleted_by = NULL, updated_at = now()
         WHERE id = $1 AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(restore_conflict)?;

    Ok(())
}

pub(super) async fn purge_entity(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<(Option<Uuid>, Vec<Uuid>), AppError> {
    let credential_ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM credentials WHERE entity_id = $1")
            .bind(id)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;

    // Enrollment counters intentionally have no FK because a scope may be
    // admitted before all subject reads finish. Purge them explicitly so a
    // one-time subject cannot leave durable abuse-control state behind.
    sqlx::query(
        "DELETE FROM pki_enrollment_rate_windows
         WHERE scope_kind = 'entity' AND scope_id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;

    let purged_tenant_id: Option<Option<Uuid>> = sqlx::query_scalar(
        "DELETE FROM entities WHERE id = $1 AND deleted_at IS NOT NULL RETURNING tenant_id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    let tenant_id = purged_tenant_id
        .ok_or_else(|| AppError::not_found(format!("no soft-deleted entity {id} to purge")))?;

    Ok((tenant_id, credential_ids))
}

pub(super) async fn ownership_entities(
    conn: &mut sqlx::PgConnection,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Vec<(Uuid, Option<Uuid>)>, AppError> {
    sqlx::query_as(
        r#"SELECT id, tenant_id FROM entities
           WHERE id = ANY($1::uuid[]) AND status = 'active' AND deleted_at IS NULL"#,
    )
    .bind(vec![owner_id, owned_id])
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_ownership_entities(
    conn: &mut sqlx::PgConnection,
    entity_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query(atom_app::LOCK_CALLERS)
        .bind(entity_ids)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    sqlx::query_scalar(
        r#"SELECT id FROM entities
           WHERE id = ANY($1::uuid[]) AND status = 'active' AND deleted_at IS NULL
           ORDER BY id"#,
    )
    .bind(entity_ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn upsert_ownership(
    conn: &mut sqlx::PgConnection,
    owner_id: Uuid,
    owned_id: Uuid,
    relation: String,
) -> Result<Ownership, AppError> {
    sqlx::query_as::<_, Ownership>(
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
    .map_err(db_err)
}

pub(super) async fn credential_tenant_id(
    pool: &sqlx::PgPool,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar::<_, Option<Uuid>>("SELECT e.tenant_id FROM credentials c JOIN entities e ON e.id = c.entity_id WHERE c.id = $1 AND c.entity_id = $2").bind(credential_id).bind(entity_id).fetch_optional(pool).await.map_err(db_err)?.ok_or_else(||AppError::not_found("credential not found"))
}

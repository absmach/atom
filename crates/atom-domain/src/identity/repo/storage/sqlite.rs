use super::*;

pub(super) async fn get_session(pool: &sqlx::SqlitePool, id: Uuid) -> Result<Session, AppError> {
    sqlx::query_as::<_, Session>(
        r#"SELECT id, entity_id, expires_at, revoked_at, created_at FROM sessions WHERE id = $1"#,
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
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<(), AppError> {
    let result = sqlx::query(
        r#"UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL"#,
    )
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

pub(super) async fn insert_session(
    conn: &mut sqlx::SqliteConnection,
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
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn extend_session(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    entity_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<Session, AppError> {
    sqlx::query_as::<_, Session>(
        r#"UPDATE sessions
           SET expires_at = max(expires_at, $3)
           WHERE id = $1
             AND entity_id = $2
             AND revoked_at IS NULL
             AND expires_at > now()
           RETURNING id, entity_id, expires_at, revoked_at, created_at"#,
    )
    .bind(id)
    .bind(entity_id)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::unauthorized("session is not refreshable"))
}

pub(super) async fn lock_active_entity(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<(EntityKind, Option<Uuid>)>, AppError> {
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
    conn: &mut sqlx::SqliteConnection,
    entity: NewEntity,
) -> Result<Entity, AppError> {
    // The view's insert trigger fills in what the caller's table defaults;
    // `RETURNING` would give back only what was written, so read it back.
    let id = entity.id;
    sqlx::query(
        r#"INSERT INTO entities
           (id, kind, name, alias, external_id, tenant_id, attributes)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(entity.id)
    .bind(entity.kind)
    .bind(entity.name)
    .bind(entity.alias)
    .bind(entity.external_id)
    .bind(entity.tenant_id)
    .bind(entity.attributes.to_string())
    .execute(&mut *conn)
    .await
    .map_err(entity_write_conflict)?;
    sqlx::query_as::<_, Entity>(
        r#"SELECT id, kind, name, alias, external_id, tenant_id, status, attributes, deleted_at, deleted_by,
                  created_at, updated_at, managed_by, revision
           FROM entities WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(entity_write_conflict)
}

pub(super) async fn list_entities(
    conn: &mut sqlx::SqliteConnection,
    params: ListEntities,
    within: Option<&atom_app::Readable>,
) -> Result<EntityList, AppError> {
    // What the caller may read, after the query's own values.
    let readable = |before| within.map_or("1".to_string(), |r| r.filter("e.id", before));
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
    // Native predicate selection exposes exact matches and the live-row
    // predicate to SQLite's planner, so the partial external-id index is
    // usable. Keep every bind slot present in both query variants.
    let (external_id_predicate, external_id_count_predicate) = if external_id.is_some() {
        ("e.external_id = $8", "e.external_id = $6")
    } else {
        ("$8 IS NULL", "$6 IS NULL")
    };
    let (deleted_predicate, deleted_count_predicate) = match params.deleted {
        crate::models::enums::DeletedFilter::Live => (
            "e.deleted_at IS NULL AND $7 = 'live'",
            "e.deleted_at IS NULL AND $5 = 'live'",
        ),
        crate::models::enums::DeletedFilter::Deleted => (
            "e.deleted_at IS NOT NULL AND $7 = 'deleted'",
            "e.deleted_at IS NOT NULL AND $5 = 'deleted'",
        ),
        crate::models::enums::DeletedFilter::All => ("$7 = 'all'", "$5 = 'all'"),
    };

    let items_sql = format!(
        r#"SELECT e.id, e.kind, e.name, e.alias, e.external_id, e.tenant_id, e.status, e.attributes, e.deleted_at, e.deleted_by,
                  e.created_at, e.updated_at, e.managed_by, e.revision
           FROM entities e
           WHERE ($1 IS NULL OR e.kind = $1)
             AND ($2 IS NULL OR e.tenant_id = $2)
             AND ($3 IS NULL OR e.status = $3)
             AND ($4 IS NULL OR e.name LIKE $4 OR e.alias LIKE $4)
             AND ({deleted_predicate})
             AND ({external_id_predicate})
             AND ($9 IS NULL OR atom_text(e.id) LIKE $9)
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
           WHERE ($1 IS NULL OR e.kind = $1)
             AND ($2 IS NULL OR e.tenant_id = $2)
             AND ($3 IS NULL OR e.status = $3)
             AND ($4 IS NULL OR e.name LIKE $4 OR e.alias LIKE $4)
             AND ({deleted_count_predicate})
             AND ({external_id_count_predicate})
             AND ($7 IS NULL OR atom_text(e.id) LIKE $7)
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

pub(super) async fn lock_entity_update(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    current_tenant_id: Option<Uuid>,
) -> Result<Option<LockedEntityUpdate>, AppError> {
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
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    name: &str,
) -> Result<bool, AppError> {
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
    conn: &mut sqlx::SqliteConnection,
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
    // SQLite's revision trigger runs AFTER UPDATE, so RETURNING must receive
    // the increment explicitly. The trigger recognizes this value and does
    // not increment it again.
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
    .bind(attributes.map(|v| v.to_string()))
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
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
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

pub(super) async fn entity_tenant_including_deleted(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar(r#"SELECT tenant_id FROM entities WHERE id = $1"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn entity_revocation_ids(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<(Vec<Uuid>, Vec<Uuid>), AppError> {
    let session_ids: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT id FROM sessions WHERE entity_id = $1 AND revoked_at IS NULL"#,
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    // Restricted to the one credential kind this codebase caches under
    // `CacheCategory::Credential` (certificates are tracked via the CRL
    // instead, not this cache).
    let credential_ids: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT id FROM credentials WHERE entity_id = $1 AND status = 'active' AND kind = $2"#,
    )
    .bind(id)
    .bind(crate::models::enums::CredentialKind::AccessToken)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;

    Ok((session_ids, credential_ids))
}

pub(super) async fn deactivate_entity(
    conn: &mut sqlx::SqliteConnection,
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
                   THEN atom_json_merge(metadata, json_object(
                       'revoked_at', now(),
                       'revocation_reason', 'entity_deleted',
                       'revoked_by_entity_id',atom_text($2)))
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
        r#"UPDATE sessions SET revoked_at = now() WHERE entity_id = $1 AND revoked_at IS NULL"#,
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
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar(r#"SELECT tenant_id FROM entities WHERE id = $1 AND deleted_at IS NOT NULL"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn restore_entity(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    entity_deleted_at: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE entity_emails
         SET deleted_at = NULL, updated_at = now()
         WHERE entity_id = $1 AND deleted_at = $2",
    )
    .bind(id)
    .bind(entity_deleted_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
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
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<(Option<Uuid>, Vec<Uuid>), AppError> {
    let credential_ids: Vec<Uuid> =
        sqlx::query_scalar(r#"SELECT id FROM credentials WHERE entity_id = $1"#)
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
        r#"DELETE FROM entities WHERE id = $1 AND deleted_at IS NOT NULL RETURNING tenant_id"#,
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
    conn: &mut sqlx::SqliteConnection,
    owner_id: Uuid,
    owned_id: Uuid,
) -> Result<Vec<(Uuid, Option<Uuid>)>, AppError> {
    sqlx::query_as(
        r#"SELECT id, tenant_id FROM entities
           WHERE id IN (SELECT unhex(value) FROM json_each($1)) AND status = 'active' AND deleted_at IS NULL"#,
    )
    .bind(crate::db::native::uuid_array_json(&[owner_id, owned_id]))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_ownership_entities(
    conn: &mut sqlx::SqliteConnection,
    entity_ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(
        r#"SELECT id FROM entities
           WHERE id IN (SELECT unhex(value) FROM json_each($1)) AND status = 'active' AND deleted_at IS NULL
           ORDER BY id"#,
    )
    .bind(crate::db::native::uuid_array_json(entity_ids))
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

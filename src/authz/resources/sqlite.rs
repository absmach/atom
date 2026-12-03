//! SQLite implementation of the resource repository contract declared in
//! [`super`] (`create_resource_with_audit`, `get_resource`, `list_resources`, …).
//! Owns its native SQL, independent of the PostgreSQL adapter in
//! [`super::postgres`].
//!
//! Encodings match the rest of the SQLite backend (see
//! `product-docs/development/database-backends/`): UUIDs are 16-byte BLOBs,
//! JSON columns are `TEXT`, booleans are `INTEGER` 0/1. `atom_json_contains`
//! is the jsonb `@>` equivalent, registered on every connection
//! (`crate::db::sqlite_functions`).

use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::{
    db::native::uuid_array_json,
    error::{db_err, AppError},
    models::{
        enums::{ResourceOrderField, SortDir},
        resource::{ListResources, Resource, ResourceList},
    },
};

pub(super) fn order_by(order: ResourceOrderField, dir: SortDir) -> &'static str {
    // SQLite has supported NULLS FIRST/LAST natively since 3.30 (2019),
    // well below the bundled 3.46/3.47 — identical to the PostgreSQL clause.
    match (order, dir) {
        (ResourceOrderField::CreatedAt, SortDir::Asc) => "r.created_at ASC, r.id ASC",
        (ResourceOrderField::CreatedAt, SortDir::Desc) => "r.created_at DESC, r.id ASC",
        (ResourceOrderField::UpdatedAt, SortDir::Asc) => "r.updated_at ASC NULLS LAST, r.id ASC",
        (ResourceOrderField::UpdatedAt, SortDir::Desc) => "r.updated_at DESC NULLS LAST, r.id ASC",
        (ResourceOrderField::Name, SortDir::Asc) => "lower(r.name) ASC NULLS LAST, r.id ASC",
        (ResourceOrderField::Name, SortDir::Desc) => "lower(r.name) DESC NULLS LAST, r.id ASC",
        (ResourceOrderField::Kind, SortDir::Asc) => "r.kind ASC, r.id ASC",
        (ResourceOrderField::Kind, SortDir::Desc) => "r.kind DESC, r.id ASC",
    }
}

pub(super) async fn insert(
    tx: &mut SqliteConnection,
    new: super::NewResource<'_>,
) -> Result<Resource, AppError> {
    sqlx::query_as::<_, Resource>(
        r#"INSERT INTO resources
               (id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id, attributes)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
           RETURNING id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id,
                     attributes, deleted_at, deleted_by, created_at, updated_at, revision"#,
    )
    .bind(new.id)
    .bind(new.kind)
    .bind(new.profile_id)
    .bind(new.profile_version_id)
    .bind(new.name)
    .bind(new.alias)
    .bind(new.tenant_id)
    .bind(new.owner_id)
    .bind(new.attributes.to_string())
    .fetch_one(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn get(pool: &SqlitePool, id: Uuid) -> Result<Resource, AppError> {
    sqlx::query_as::<_, Resource>(
        "SELECT id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id, \
         attributes, deleted_at, deleted_by, created_at, updated_at, managed_by, revision \
         FROM resources WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("resource {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn list_by_ids(
    pool: &SqlitePool,
    ids: &[Uuid],
) -> Result<Vec<Resource>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = uuid_array_json(ids);
    sqlx::query_as::<_, Resource>(
        r#"SELECT id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id,
                  attributes, deleted_at, deleted_by, created_at, updated_at, managed_by, revision
           FROM resources
           WHERE id IN (SELECT unhex(value) FROM json_each($1)) AND deleted_at IS NULL
           ORDER BY NULLIF(instr($1, lower(hex(id))), 0)"#,
    )
    .bind(ids_json)
    .fetch_all(pool)
    .await
    .map_err(db_err)
}

pub(super) async fn list(
    pool: &SqlitePool,
    params: &ListResources,
) -> Result<ResourceList, AppError> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let q = super::search_pattern(params.q.clone());
    let attributes_contains = params
        .attributes_contains
        .clone()
        .filter(|attrs| !attrs.is_null())
        .map(|v| v.to_string());
    let deleted = params.deleted.as_str();
    let attributes_in = params.attrs.attributes_in().map(|v| v.to_string());
    let order_path = params
        .attrs
        .order_attribute()
        .map(crate::authz::sql::sqlite::attribute_json_path);
    let order_by = match &order_path {
        Some(_) => crate::authz::sql::sqlite::attribute_order_by(
            "r.attributes",
            "$11",
            params.attrs.order_type(),
            params.dir,
            "r.created_at",
            "r.id",
        ),
        None => order_by(params.order, params.dir).to_string(),
    };
    let attributes_in_items =
        crate::authz::sql::sqlite::attributes_in_predicate("r.attributes", "$10");
    let attributes_in_total =
        crate::authz::sql::sqlite::attributes_in_predicate("r.attributes", "$8");

    // `LIKE` is case-insensitive over ASCII by default in SQLite, matching
    // PostgreSQL's ILIKE closely enough for these search filters. jsonb `@>`
    // becomes `atom_json_contains`; casts are unnecessary (every column here
    // is already the right native SQLite type) and simply dropped.
    let items_sql = format!(
        r#"WITH RECURSIVE target_groups(id) AS (
               SELECT $4 WHERE $4 IS NOT NULL
               UNION ALL
               SELECT gh.child_id
               FROM group_hierarchy gh
               JOIN target_groups tg ON tg.id = gh.parent_id
               WHERE $5
           )
           SELECT r.id, r.kind, r.profile_id, r.profile_version_id, r.name, r.alias, r.tenant_id,
                  r.owner_id, r.attributes, r.deleted_at, r.deleted_by, r.created_at, r.updated_at,
                  r.managed_by, r.revision
           FROM resources r
           WHERE ($1 IS NULL OR r.kind = $1)
             AND ($2 IS NULL OR r.tenant_id = $2)
             AND ($3 IS NULL OR r.name LIKE $3 OR r.alias LIKE $3 OR r.attributes LIKE $3)
             AND ($4 IS NULL OR EXISTS (
                     SELECT 1 FROM group_resource_parents grp
                     WHERE grp.resource_id = r.id
                       AND grp.group_id IN (SELECT id FROM target_groups)))
             AND ($9 IS NULL OR atom_json_contains(r.attributes, $9))
             AND {attributes_in_items}
             AND ($8 = 'all'
                  OR ($8 = 'live' AND r.deleted_at IS NULL)
                  OR ($8 = 'deleted' AND r.deleted_at IS NOT NULL))
           ORDER BY {order_by}
           LIMIT $6 OFFSET $7"#,
    );
    let mut items_query = sqlx::query_as::<_, Resource>(&items_sql)
        .bind(params.kind.clone())
        .bind(params.tenant_id)
        .bind(q.clone())
        .bind(params.parent_group_id)
        .bind(params.include_descendants)
        .bind(limit)
        .bind(offset)
        .bind(deleted)
        .bind(attributes_contains.clone())
        .bind(attributes_in.clone());
    if let Some(path) = order_path {
        items_query = items_query.bind(path);
    }
    let items = items_query.fetch_all(pool).await.map_err(db_err)?;

    let total_sql = format!(
        r#"WITH RECURSIVE target_groups(id) AS (
               SELECT $4 WHERE $4 IS NOT NULL
               UNION ALL
               SELECT gh.child_id
               FROM group_hierarchy gh
               JOIN target_groups tg ON tg.id = gh.parent_id
               WHERE $5
           )
           SELECT COUNT(*)
           FROM resources r
           WHERE ($1 IS NULL OR r.kind = $1)
             AND ($2 IS NULL OR r.tenant_id = $2)
             AND ($3 IS NULL OR r.name LIKE $3 OR r.alias LIKE $3 OR r.attributes LIKE $3)
             AND ($4 IS NULL OR EXISTS (
                     SELECT 1 FROM group_resource_parents grp
                     WHERE grp.resource_id = r.id
                       AND grp.group_id IN (SELECT id FROM target_groups)))
             AND ($7 IS NULL OR atom_json_contains(r.attributes, $7))
             AND {attributes_in_total}
             AND ($6 = 'all'
                  OR ($6 = 'live' AND r.deleted_at IS NULL)
                  OR ($6 = 'deleted' AND r.deleted_at IS NOT NULL))"#,
    );
    let total: i64 = sqlx::query_scalar::<_, i64>(&total_sql)
        .bind(params.kind.clone())
        .bind(params.tenant_id)
        .bind(q)
        .bind(params.parent_group_id)
        .bind(params.include_descendants)
        .bind(deleted)
        .bind(attributes_contains)
        .bind(attributes_in)
        .fetch_one(pool)
        .await
        .map_err(db_err)?;

    Ok(ResourceList { items, total })
}

pub(super) async fn live_tenant_id(
    tx: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT tenant_id FROM resources WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn touch_and_fetch(
    tx: &mut SqliteConnection,
    id: Uuid,
) -> Result<Resource, AppError> {
    sqlx::query_as::<_, Resource>(
        r#"UPDATE resources
           SET updated_at = now(),
               -- The revision trigger runs AFTER the update, which RETURNING
               -- cannot see; bumping here returns the new revision (the
               -- trigger's WHEN guard then skips its own bump).
               revision   = revision + 1
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id,
                     attributes, deleted_at, deleted_by, created_at, updated_at, managed_by, revision"#,
    )
    .bind(id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::not_found(format!("resource {id} not found")))
}

pub(super) async fn lock_live_row(
    tx: &mut SqliteConnection,
    id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Option<super::LockedResourceRow>, AppError> {
    // No FOR UPDATE: SQLite has no row locks — the write transaction
    // (BEGIN IMMEDIATE) already serialises every mutation. `IS` is SQLite's
    // NULL-safe equality, i.e. PostgreSQL's IS NOT DISTINCT FROM.
    sqlx::query_as::<_, super::LockedResourceRow>(
        r#"SELECT kind, profile_id, profile_version_id, attributes
           FROM resources
           WHERE id = $1
             AND tenant_id IS $2
             AND deleted_at IS NULL"#,
    )
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn apply_update(
    tx: &mut SqliteConnection,
    update: super::ResourceUpdate<'_>,
) -> Result<Resource, AppError> {
    let id = update.id;
    sqlx::query_as::<_, Resource>(
        r#"UPDATE resources
           SET name               = COALESCE($2, name),
               profile_id         = COALESCE($3, profile_id),
               profile_version_id = COALESCE($4, profile_version_id),
               attributes         = COALESCE($5, attributes),
               alias              = CASE WHEN $6 THEN $7 ELSE alias END,
               updated_at         = now(),
               -- The revision trigger runs AFTER the update, which RETURNING
               -- cannot see; bumping here returns the new revision (the
               -- trigger's WHEN guard then skips its own bump).
               revision           = revision + 1
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING id, kind, profile_id, profile_version_id, name, alias, tenant_id, owner_id,
                     attributes, deleted_at, deleted_by, created_at, updated_at, revision"#,
    )
    .bind(id)
    .bind(update.name)
    .bind(update.profile_id)
    .bind(update.profile_version_id)
    .bind(update.attributes.map(|attrs| attrs.to_string()))
    .bind(update.alias_is_set)
    .bind(update.alias)
    .fetch_one(tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("resource {id} not found")),
        other => AppError::Database(other),
    })
}

pub(super) async fn is_live(tx: &mut SqliteConnection, id: Uuid) -> Result<bool, AppError> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM resources WHERE id = $1 AND deleted_at IS NULL)",
    )
    .bind(id)
    .fetch_one(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn soft_delete(
    tx: &mut SqliteConnection,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<u64, AppError> {
    sqlx::query(
        "UPDATE resources SET deleted_at = now(), deleted_by = $2
         WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(deleted_by)
    .execute(tx)
    .await
    .map(|result| result.rows_affected())
    .map_err(db_err)
}

pub(super) async fn deleted_tenant_id(
    tx: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT tenant_id FROM resources WHERE id = $1 AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn deleted_tenant_info(
    tx: &mut SqliteConnection,
    id: Uuid,
    expected_tenant_id: Option<Uuid>,
) -> Result<Option<(Option<Uuid>, bool)>, AppError> {
    sqlx::query_as::<_, (Option<Uuid>, bool)>(
        "SELECT r.tenant_id, (t.deleted_at IS NOT NULL)
         FROM resources r
         LEFT JOIN tenants t ON t.id = r.tenant_id
         WHERE r.id = $1
           AND r.tenant_id IS $2
           AND r.deleted_at IS NOT NULL",
    )
    .bind(id)
    .bind(expected_tenant_id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn restore_row(tx: &mut SqliteConnection, id: Uuid) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE resources SET deleted_at = NULL, deleted_by = NULL
         WHERE id = $1 AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .execute(tx)
    .await
    .map_err(crate::error::restore_conflict)?;
    Ok(())
}

pub(super) async fn any_tenant_id(
    tx: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar::<_, Option<Uuid>>("SELECT tenant_id FROM resources WHERE id = $1")
        .bind(id)
        .fetch_optional(tx)
        .await
        .map_err(db_err)
}

pub(super) async fn purge_row(
    tx: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "DELETE FROM resources WHERE id = $1 AND deleted_at IS NOT NULL RETURNING tenant_id",
    )
    .bind(id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)
}

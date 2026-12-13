use sqlx::{Executor, Sqlite, SqlitePool};
use uuid::Uuid;

use super::{
    repo::{IndexKey, Passage, Source},
    Scope, PARSER,
};

pub(super) async fn active_owner<'e>(
    conn: impl Executor<'e, Database = Sqlite>,
    scope: &Scope,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM tenants t JOIN entities e ON e.id = ?2
            WHERE t.id = ?1 AND t.status = 'active' AND t.deleted_at IS NULL
              AND e.kind = 'human' AND e.status = 'active' AND e.deleted_at IS NULL
              AND (e.tenant_id IS NULL OR e.tenant_id = t.id) AND EXISTS(
                  SELECT 1 FROM tenant_memberships m
                  WHERE m.tenant_id = t.id AND m.entity_id = e.id AND m.status = 'active'
              )
         )",
    )
    .bind(scope.tenant_id)
    .bind(scope.owner_id)
    .fetch_one(conn)
    .await
}

pub(super) async fn source<'e>(
    conn: impl Executor<'e, Database = Sqlite>,
    scope: &Scope,
    id: Uuid,
) -> Result<Option<Source>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.revision, f.sha256, f.size_bytes, f.content_type, f.public
         FROM resources r JOIN file_objects f ON f.resource_id = r.id
         JOIN tenants t ON t.id = r.tenant_id
         WHERE r.id = ?2 AND r.tenant_id = ?1 AND f.tenant_id = r.tenant_id
           AND r.kind = 'file' AND r.deleted_at IS NULL
           AND t.status = 'active' AND t.deleted_at IS NULL",
    )
    .bind(scope.tenant_id)
    .bind(id)
    .fetch_optional(conn)
    .await
}

pub(super) async fn indexed(
    pool: &SqlitePool,
    scope: &Scope,
    id: Uuid,
    version: &Source,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM agent_chunks
          WHERE tenant_id = ?1 AND owner_id = ?2 AND source_id = ?3
            AND revision = ?4 AND sha256 = ?5 AND parser = ?6)",
    )
    .bind(scope.tenant_id)
    .bind(scope.owner_id)
    .bind(id)
    .bind(version.revision)
    .bind(&version.sha256)
    .bind(PARSER)
    .fetch_one(pool)
    .await
}

pub(super) async fn passages(
    pool: &SqlitePool,
    scope: &Scope,
    id: Uuid,
    version: &Source,
) -> Result<Vec<Passage>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.start_offset AS start, c.end_offset AS end, c.body AS text
         FROM agent_chunks c
         JOIN resources r ON r.id = c.source_id AND r.tenant_id = c.tenant_id
         JOIN file_objects f ON f.resource_id = r.id AND f.tenant_id = r.tenant_id
         JOIN tenants t ON t.id = r.tenant_id
         WHERE c.tenant_id = ?1 AND c.owner_id = ?2 AND c.source_id = ?3
           AND c.revision = ?4 AND c.sha256 = ?5 AND c.parser = ?6
           AND r.revision = c.revision AND r.deleted_at IS NULL AND r.kind = 'file'
           AND f.sha256 = c.sha256 AND f.public = 0
           AND t.status = 'active' AND t.deleted_at IS NULL
         ORDER BY c.start_offset",
    )
    .bind(scope.tenant_id)
    .bind(scope.owner_id)
    .bind(id)
    .bind(version.revision)
    .bind(&version.sha256)
    .bind(PARSER)
    .fetch_all(pool)
    .await
}

pub(super) async fn insert<'e>(
    conn: impl Executor<'e, Database = Sqlite>,
    key: IndexKey,
    version: &Source,
    parts: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO agent_chunks
         (tenant_id, owner_id, source_id, revision, sha256, parser, start_offset, end_offset, body)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6,
                json_extract(value, '$.start'), json_extract(value, '$.end'), json_extract(value, '$.text')
         FROM json_each(?7)",
    )
    .bind(key.tenant_id)
    .bind(key.owner_id)
    .bind(key.source_id)
    .bind(version.revision)
    .bind(&version.sha256)
    .bind(PARSER)
    .bind(parts)
    .execute(conn)
    .await?;
    Ok(())
}

pub(super) async fn cleanup_keys(
    pool: &SqlitePool,
    after: Option<IndexKey>,
    limit: i64,
) -> Result<Vec<IndexKey>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT tenant_id, owner_id, source_id FROM agent_chunks
         WHERE ?1 IS NULL OR (tenant_id, owner_id, source_id) > (?1, ?2, ?3)
         ORDER BY tenant_id, owner_id, source_id LIMIT ?4",
    )
    .bind(after.map(|key| key.tenant_id))
    .bind(after.map(|key| key.owner_id))
    .bind(after.map(|key| key.source_id))
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub(super) async fn remove_stale(pool: &SqlitePool, key: IndexKey) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "DELETE FROM agent_chunks AS c
         WHERE c.tenant_id = ?1 AND c.owner_id = ?2 AND c.source_id = ?3
           AND (c.parser <> ?4 OR NOT EXISTS(
               SELECT 1 FROM resources r
               JOIN file_objects f ON f.resource_id = r.id AND f.tenant_id = r.tenant_id
               JOIN tenants t ON t.id = r.tenant_id
               WHERE r.id = c.source_id AND r.tenant_id = c.tenant_id
                 AND r.revision = c.revision AND f.sha256 = c.sha256
                 AND r.kind = 'file' AND r.deleted_at IS NULL AND f.public = 0
                 AND t.status = 'active' AND t.deleted_at IS NULL
           ) OR NOT EXISTS(
               SELECT 1 FROM agent_definitions d, json_each(d.data, '$.source_ids') AS ids
               WHERE d.tenant_id = c.tenant_id AND d.owner_id = c.owner_id AND d.paused = 0
                 AND unhex(REPLACE(ids.value, '-', '')) = c.source_id
           ))",
    )
    .bind(key.tenant_id)
    .bind(key.owner_id)
    .bind(key.source_id)
    .bind(PARSER)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub(super) async fn remove_index<'e>(
    conn: impl Executor<'e, Database = Sqlite>,
    key: IndexKey,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM agent_chunks WHERE tenant_id = ?1 AND owner_id = ?2 AND source_id = ?3",
    )
    .bind(key.tenant_id)
    .bind(key.owner_id)
    .bind(key.source_id)
    .execute(conn)
    .await?;
    Ok(())
}

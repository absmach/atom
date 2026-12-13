use sqlx::{Executor, PgPool, Postgres};
use uuid::Uuid;

use super::{
    ranking::DIMENSIONS,
    repo::{IndexKey, Passage, Source},
    Scope, PARSER,
};

pub(super) async fn active_owner<'e>(
    conn: impl Executor<'e, Database = Postgres>,
    scope: &Scope,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM tenants t JOIN entities e ON e.id = $2
            WHERE t.id = $1 AND t.status = 'active' AND t.deleted_at IS NULL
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

const SOURCE: &str = "SELECT r.revision, f.sha256, f.size_bytes, f.content_type, f.public
        FROM resources r JOIN file_objects f ON f.resource_id = r.id
        JOIN tenants t ON t.id = r.tenant_id
        WHERE r.id = $2 AND r.tenant_id = $1 AND f.tenant_id = r.tenant_id
          AND r.kind = 'file' AND r.deleted_at IS NULL
          AND t.status = 'active' AND t.deleted_at IS NULL";

pub(super) async fn source<'e>(
    conn: impl Executor<'e, Database = Postgres>,
    scope: &Scope,
    id: Uuid,
    lock: bool,
) -> Result<Option<Source>, sqlx::Error> {
    // File writes lock the resource before replacing its blob and advancing
    // its revision. Taking that same lock serializes index replacements.
    let query = if lock {
        format!("{SOURCE} FOR UPDATE OF r")
    } else {
        SOURCE.to_owned()
    };
    sqlx::query_as(&query)
        .bind(scope.tenant_id)
        .bind(id)
        .fetch_optional(conn)
        .await
}

pub(super) async fn indexed(
    pool: &PgPool,
    scope: &Scope,
    id: Uuid,
    version: &Source,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM agent_chunks
          WHERE tenant_id = $1 AND owner_id = $2 AND source_id = $3
            AND revision = $4 AND sha256 = $5 AND parser = $6)",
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
    pool: &PgPool,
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
         WHERE c.tenant_id = $1 AND c.owner_id = $2 AND c.source_id = $3
           AND c.revision = $4 AND c.sha256 = $5 AND c.parser = $6
           AND r.revision = c.revision AND r.deleted_at IS NULL AND r.kind = 'file'
           AND f.sha256 = c.sha256 AND NOT f.public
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
    conn: impl Executor<'e, Database = Postgres>,
    key: IndexKey,
    version: &Source,
    parts: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO agent_chunks
         (tenant_id, owner_id, source_id, revision, sha256, parser, start_offset, end_offset, body)
         SELECT $1, $2, $3, $4, $5, $6, p.start, p.\"end\", p.text
         FROM jsonb_to_recordset($7::text::jsonb) AS p(start bigint, \"end\" bigint, text text)",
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
    pool: &PgPool,
    after: Option<IndexKey>,
    limit: i64,
) -> Result<Vec<IndexKey>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT tenant_id, owner_id, source_id FROM agent_chunks
         WHERE $1::uuid IS NULL OR (tenant_id, owner_id, source_id) > ($1, $2, $3)
         ORDER BY tenant_id, owner_id, source_id LIMIT $4",
    )
    .bind(after.map(|key| key.tenant_id))
    .bind(after.map(|key| key.owner_id))
    .bind(after.map(|key| key.source_id))
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub(super) async fn remove_stale(pool: &PgPool, key: IndexKey) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "DELETE FROM agent_chunks c
         WHERE c.tenant_id = $1 AND c.owner_id = $2 AND c.source_id = $3
           AND (c.parser <> $4 OR NOT EXISTS(
               SELECT 1 FROM resources r
               JOIN file_objects f ON f.resource_id = r.id AND f.tenant_id = r.tenant_id
               JOIN tenants t ON t.id = r.tenant_id
               WHERE r.id = c.source_id AND r.tenant_id = c.tenant_id
                 AND r.revision = c.revision AND f.sha256 = c.sha256
                 AND r.kind = 'file' AND r.deleted_at IS NULL AND NOT f.public
                 AND t.status = 'active' AND t.deleted_at IS NULL
           ) OR NOT EXISTS(
               SELECT 1 FROM agent_definitions d
               WHERE d.tenant_id = c.tenant_id AND d.owner_id = c.owner_id AND d.paused = 0
                 AND (d.data::jsonb -> 'source_ids') ? c.source_id::text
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
    conn: impl Executor<'e, Database = Postgres>,
    key: IndexKey,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM agent_chunks WHERE tenant_id = $1 AND owner_id = $2 AND source_id = $3",
    )
    .bind(key.tenant_id)
    .bind(key.owner_id)
    .bind(key.source_id)
    .execute(conn)
    .await?;
    Ok(())
}

pub(super) async fn similarities(
    pool: &PgPool,
    query_vector: String,
    vectors: Vec<Option<String>>,
) -> Result<Option<Vec<(i64, f64)>>, sqlx::Error> {
    // The schema name is quoted by Postgres. This works even when the optional
    // extension is installed outside the application's search path.
    let schema: Option<String> = sqlx::query_scalar(
        "SELECT pg_catalog.quote_ident(n.nspname)
         FROM pg_catalog.pg_extension e
         JOIN pg_catalog.pg_namespace n ON n.oid = e.extnamespace
         WHERE e.extname = 'vector' AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')",
    )
    .fetch_optional(pool)
    .await?;
    let Some(schema) = schema else {
        return Ok(None);
    };
    let vector = format!("{schema}.vector({DIMENSIONS})");
    let query = format!(
        "SELECT ordinal - 1,
                1.0 - (embedding::{vector} OPERATOR({schema}.<=>) $1::text::{vector})
         FROM unnest($2::text[]) WITH ORDINALITY AS candidate(embedding, ordinal)
         WHERE embedding IS NOT NULL"
    );
    let scores = sqlx::query_as(&query)
        .bind(query_vector)
        .bind(vectors)
        .fetch_all(pool)
        .await;
    match scores {
        Ok(scores) => Ok(Some(scores)),
        // The extension or access to its schema may disappear between the
        // capability check and the distance calculation.
        Err(sqlx::Error::Database(error))
            if matches!(
                error.code().as_deref(),
                Some("42704" | "3F000" | "42883" | "42501")
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

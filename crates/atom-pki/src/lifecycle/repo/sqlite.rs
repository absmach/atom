//! Native sqlite certificate lifecycle storage.
use super::{
    AuthorityMetricRow, AuthorityWindowCandidate, BulkCandidate, BulkRevocationSelector,
    CertificateWindowCandidate, ExpiryMetricRow,
};
use crate::error::{db_err, AppError};
use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection as Connection, SqlitePool as Database};
use uuid::Uuid;

pub(super) async fn due_certificate_windows(
    tx: &mut Connection,
    now: DateTime<Utc>,
    expiry_warning_secs: u64,
    limit: i64,
) -> Result<Vec<CertificateWindowCandidate>, AppError> {
    let expiry_warning_secs = i64::try_from(expiry_warning_secs)
        .map_err(|_| AppError::bad_request("certificate expiry warning is too large"))?;
    sqlx::query_as::<_, CertificateWindowCandidate>(
        r#"
        WITH certificate_windows AS (
            SELECT c.id AS credential_id,
                   c.issuer_id,
                   c.entity_id,
                   e.tenant_id,
                   c.expires_at,
                   COALESCE(
                       CASE
                           WHEN json_type(c.metadata, '$.renewal_due_at') = 'text'
                           THEN atom_timestamp(c.metadata ->> 'renewal_due_at')
                       END,
                       atom_ts_add(c.expires_at, -(
                           COALESCE(
                               CASE
                                   WHEN (c.metadata ->> 'renewal_threshold_seconds') <> '' AND (c.metadata ->> 'renewal_threshold_seconds') NOT GLOB '*[^0-9]*'
                                   THEN CAST(c.metadata ->> 'renewal_threshold_seconds' AS INTEGER)
                               END,
                               referenced.renewal_threshold_seconds,
                               (
                SELECT p.renewal_threshold_seconds
                FROM certificate_profiles p
                WHERE p.name = COALESCE(NULLIF(c.metadata ->> 'profile_name', ''), 'client')
                  AND (p.tenant_id IS NULL OR p.tenant_id = e.tenant_id)
                ORDER BY (p.tenant_id IS NULL) ASC
                LIMIT 1
            )
                           )
                       ))
                   ) AS renewal_at
            FROM credentials c
            JOIN entities e ON e.id = c.entity_id
            LEFT JOIN certificate_profiles referenced
                   ON atom_text(referenced.id) = c.metadata ->> 'profile_id'

            WHERE c.kind = 'certificate'
              AND c.status = 'active'
              AND c.expires_at IS NOT NULL
        ), due AS (
            SELECT credential_id, issuer_id, entity_id, tenant_id, expires_at,
                   'renewal' AS window_kind, renewal_at AS window_at
            FROM certificate_windows w
            WHERE renewal_at IS NOT NULL
              AND renewal_at <= $1
              AND NOT EXISTS (
                  SELECT 1 FROM pki_lifecycle_notifications n
                  WHERE n.subject_kind = 'credential'
                    AND n.subject_id = w.credential_id
                    AND n.window_kind = 'renewal'
              )
            UNION ALL
            SELECT credential_id, issuer_id, entity_id, tenant_id, expires_at,
                   'expiry' AS window_kind,
                   atom_ts_add(expires_at, -$2) AS window_at
            FROM certificate_windows w
            WHERE atom_ts_add(expires_at, -$2) <= $1
              AND NOT EXISTS (
                  SELECT 1 FROM pki_lifecycle_notifications n
                  WHERE n.subject_kind = 'credential'
                    AND n.subject_id = w.credential_id
                    AND n.window_kind = 'expiry'
              )
        )
        SELECT credential_id, issuer_id, entity_id, tenant_id, expires_at,
               window_kind, window_at
        FROM due
        ORDER BY window_at ASC, credential_id ASC, window_kind ASC
        LIMIT $3
        "#,
    )
    .bind(now.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .bind(expiry_warning_secs)
    .bind(limit)
    .fetch_all(&mut *tx)
    .await
    .map_err(AppError::Database)
}

pub(super) async fn due_authority_windows(
    tx: &mut Connection,
    now: DateTime<Utc>,
    warning_secs: u64,
    limit: i64,
) -> Result<Vec<AuthorityWindowCandidate>, AppError> {
    let warning_secs = i64::try_from(warning_secs)
        .map_err(|_| AppError::bad_request("authority expiry warning is too large"))?;
    sqlx::query_as::<_, AuthorityWindowCandidate>(
        r#"
        SELECT a.id AS issuer_id,
               a.tenant_id,
               a.kind,
               a.not_after AS expires_at,
               atom_ts_add(a.not_after, -$2) AS window_at
        FROM pki_authorities a
        WHERE a.status IN ('active', 'retiring')
          AND atom_ts_add(a.not_after, -$2) <= $1
          AND NOT EXISTS (
              SELECT 1 FROM pki_lifecycle_notifications n
              WHERE n.subject_kind = 'authority'
                AND n.subject_id = a.id
                AND n.window_kind = 'authority_expiry'
          )
        ORDER BY window_at ASC, a.id ASC
        LIMIT $3
        "#,
    )
    .bind(now.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .bind(warning_secs)
    .bind(limit)
    .fetch_all(&mut *tx)
    .await
    .map_err(AppError::Database)
}

pub(super) async fn claim_notification(
    tx: &mut Connection,
    subject_kind: &str,
    subject_id: Uuid,
    window_kind: &str,
    window_at: DateTime<Utc>,
) -> Result<bool, AppError> {
    let claimed: Option<bool> = sqlx::query_scalar(
        r#"
        INSERT INTO pki_lifecycle_notifications (
            subject_kind, subject_id, window_kind, window_at
        ) VALUES ($1, $2, $3, $4)
        ON CONFLICT DO NOTHING
        RETURNING true
        "#,
    )
    .bind(subject_kind)
    .bind(subject_id)
    .bind(window_kind)
    .bind(window_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_optional(&mut *tx)
    .await
    .map_err(AppError::Database)?;
    Ok(claimed.unwrap_or(false))
}

pub(super) async fn expiry_metrics(
    tx: &mut Connection,
    now: DateTime<Utc>,
) -> Result<Vec<ExpiryMetricRow>, AppError> {
    sqlx::query_as::<_, ExpiryMetricRow>(
        r#"
        SELECT c.status,
               CASE
                   WHEN c.expires_at <= $1 THEN 'expired'
                   WHEN c.expires_at <= atom_ts_add($1, 3600) THEN 'lt_1h'
                   WHEN c.expires_at <= atom_ts_add($1, 86400) THEN 'lt_24h'
                   WHEN c.expires_at <= atom_ts_add($1, 604800) THEN 'lt_7d'
                   ELSE 'gte_7d'
               END AS bucket,
               COUNT(*) AS count
        FROM credentials c
        WHERE c.kind = 'certificate' AND c.expires_at IS NOT NULL
        GROUP BY c.status, bucket
        "#,
    )
    .bind(now.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_all(&mut *tx)
    .await
    .map_err(AppError::Database)
}

pub(super) async fn authority_metrics(
    tx: &mut Connection,
    now: DateTime<Utc>,
) -> Result<Vec<AuthorityMetricRow>, AppError> {
    sqlx::query_as::<_, AuthorityMetricRow>(
        r#"
        SELECT kind,
               COALESCE(max(MIN(atom_ts_diff(not_after, $1)), 0.0), 0.0) AS seconds
        FROM pki_authorities
        WHERE status IN ('active', 'retiring')
        GROUP BY kind
        "#,
    )
    .bind(now.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_all(&mut *tx)
    .await
    .map_err(AppError::Database)
}

pub(super) async fn selector_tenant_id(
    pool: &Database,
    selector: BulkRevocationSelector,
) -> Result<Option<Uuid>, AppError> {
    match selector {
        BulkRevocationSelector::Tenant(tenant_id) => sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM tenants WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .map(Some)
        .map_err(db_err),
        BulkRevocationSelector::Issuer(issuer_id) => {
            sqlx::query_scalar("SELECT tenant_id FROM pki_authorities WHERE id = $1")
                .bind(issuer_id)
                .fetch_one(pool)
                .await
                .map_err(db_err)
        }
        BulkRevocationSelector::PrincipalGroup(group_id) => sqlx::query_scalar(
            "SELECT tenant_id FROM principal_groups WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(group_id)
        .fetch_one(pool)
        .await
        .map_err(db_err),
    }
}

pub(super) async fn bulk_snapshot_at(pool: &Database) -> Result<DateTime<Utc>, AppError> {
    sqlx::query_scalar("SELECT now()")
        .fetch_one(pool)
        .await
        .map_err(AppError::Database)
}

pub(super) async fn bulk_candidates(
    pool: &Database,
    selector: BulkRevocationSelector,
    after: Option<Uuid>,
    snapshot_at: &DateTime<Utc>,
    limit: i64,
) -> Result<Vec<BulkCandidate>, AppError> {
    match selector {
        BulkRevocationSelector::PrincipalGroup(group_id) => sqlx::query_as::<_, BulkCandidate>(
            r#"
                WITH RECURSIVE root_group(id, tenant_id) AS (
                    SELECT id, tenant_id
                    FROM principal_groups
                    WHERE id = $1 AND deleted_at IS NULL
                ), selected_groups(id) AS (
                    SELECT id FROM root_group
                    UNION
                    SELECT h.child_id
                    FROM principal_group_hierarchy h
                    JOIN selected_groups parent ON parent.id = h.parent_id
                    JOIN principal_groups child ON child.id = h.child_id
                    CROSS JOIN root_group root
                    WHERE child.deleted_at IS NULL
                      AND child.tenant_id IS NOT DISTINCT FROM root.tenant_id
                )
                SELECT c.id AS credential_id, c.issuer_id, c.entity_id, e.tenant_id
                FROM credentials c
                JOIN entities e ON e.id = c.entity_id
                CROSS JOIN root_group root
                WHERE c.kind = 'certificate'
                  AND c.status = 'active'
                  AND c.created_at <= $3
                  AND e.tenant_id IS NOT DISTINCT FROM root.tenant_id
                  AND ($2 IS NULL OR c.id > $2)
                  AND c.entity_id IN (
                      SELECT gm.entity_id
                      FROM principal_group_members gm
                      JOIN selected_groups sg ON sg.id = gm.group_id
                  )
                ORDER BY c.id ASC
                LIMIT $4
                "#,
        )
        .bind(group_id)
        .bind(after)
        .bind(snapshot_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(AppError::Database),
        selector => {
            let mut query = sqlx::QueryBuilder::new(
                r#"
                SELECT c.id AS credential_id, c.issuer_id, c.entity_id, e.tenant_id
                FROM credentials c
                JOIN entities e ON e.id = c.entity_id
                WHERE c.kind = 'certificate'
                  AND c.status = 'active'
                "#,
            );
            query.push(" AND c.created_at <= ");
            query.push_bind(snapshot_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true));
            match selector {
                BulkRevocationSelector::Tenant(tenant_id) => {
                    query.push(" AND e.tenant_id = ");
                    query.push_bind(tenant_id);
                }
                BulkRevocationSelector::Issuer(issuer_id) => {
                    query.push(" AND c.issuer_id = ");
                    query.push_bind(issuer_id);
                    query.push(
                        " AND EXISTS (SELECT 1 FROM pki_authorities a WHERE a.id = c.issuer_id AND e.tenant_id IS NOT DISTINCT FROM a.tenant_id)",
                    );
                }
                BulkRevocationSelector::PrincipalGroup(_) => unreachable!(),
            }
            if let Some(after) = after {
                query.push(" AND c.id > ");
                query.push_bind(after);
            }
            query.push(" ORDER BY c.id ASC LIMIT ");
            query.push_bind(limit);
            query
                .build_query_as::<BulkCandidate>()
                .fetch_all(pool)
                .await
                .map_err(AppError::Database)
        }
    }
}

pub(super) async fn claim_sweep(_conn: &mut Connection) -> Result<bool, AppError> {
    // BEGIN IMMEDIATE already serializes the sweep with other writers.
    Ok(true)
}

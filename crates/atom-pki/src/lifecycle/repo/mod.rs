mod postgres;
mod sqlite;

use crate::db::{on_pool, on_tx, Database};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{db::DbTransaction, error::AppError};

use super::BulkRevocationSelector;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CertificateWindowCandidate {
    pub credential_id: Uuid,
    pub issuer_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
    pub window_kind: String,
    pub window_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AuthorityWindowCandidate {
    pub issuer_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub kind: String,
    pub expires_at: DateTime<Utc>,
    pub window_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BulkCandidate {
    pub credential_id: Uuid,
    pub issuer_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
}

use crate::error::db_err;
/// The rows the certificate gauges are refreshed from; defined beside them.
pub use crate::metrics::{AuthorityMetricRow, ExpiryMetricRow};

/// Select due certificate windows that do not already have a durable marker.
/// The stored PR-007 snapshot wins; pre-PR-007 rows fall back to their
/// referenced/effective profile, never to a process-wide renewal constant.
pub async fn due_certificate_windows(
    tx: &mut DbTransaction<'_>,
    now: DateTime<Utc>,
    expiry_warning_secs: u64,
    limit: i64,
) -> Result<Vec<CertificateWindowCandidate>, AppError> {
    on_tx!(tx, due_certificate_windows(now, expiry_warning_secs, limit))
}

pub async fn due_authority_windows(
    tx: &mut DbTransaction<'_>,
    now: DateTime<Utc>,
    warning_secs: u64,
    limit: i64,
) -> Result<Vec<AuthorityWindowCandidate>, AppError> {
    on_tx!(tx, due_authority_windows(now, warning_secs, limit))
}

pub async fn claim_notification(
    tx: &mut DbTransaction<'_>,
    subject_kind: &str,
    subject_id: Uuid,
    window_kind: &str,
    window_at: DateTime<Utc>,
) -> Result<bool, AppError> {
    on_tx!(
        tx,
        claim_notification(subject_kind, subject_id, window_kind, window_at)
    )
}

pub async fn expiry_metrics(
    tx: &mut DbTransaction<'_>,
    now: DateTime<Utc>,
) -> Result<Vec<ExpiryMetricRow>, AppError> {
    on_tx!(tx, expiry_metrics(now))
}

pub async fn authority_metrics(
    tx: &mut DbTransaction<'_>,
    now: DateTime<Utc>,
) -> Result<Vec<AuthorityMetricRow>, AppError> {
    on_tx!(tx, authority_metrics(now))
}

pub async fn selector_tenant_id(
    pool: &Database,
    selector: BulkRevocationSelector,
) -> Result<Option<Uuid>, AppError> {
    on_pool!(pool, |pool| match selector {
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
    })
}

/// Database-clock cutoff used to freeze the membership of a paginated bulk
/// operation. Credential creation also uses the database clock, avoiding
/// process/DB clock skew at the page boundary.
pub async fn bulk_snapshot_at(pool: &Database) -> Result<DateTime<Utc>, AppError> {
    on_pool!(pool, bulk_snapshot_at())
}

pub async fn bulk_candidates(
    pool: &Database,
    selector: BulkRevocationSelector,
    after: Option<Uuid>,
    snapshot_at: &DateTime<Utc>,
    limit: i64,
) -> Result<Vec<BulkCandidate>, AppError> {
    on_pool!(pool, bulk_candidates(selector, after, snapshot_at, limit))
}

pub(crate) async fn claim_sweep(tx: &mut DbTransaction<'_>) -> Result<bool, AppError> {
    on_tx!(tx, claim_sweep())
}

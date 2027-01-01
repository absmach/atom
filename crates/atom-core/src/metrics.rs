//! Metrics façade.
//!
//! The rest of the codebase only ever calls the semantic functions here
//! (`record_decision`, `record_audit_failure`, `record_audit_db_suppressed`,
//! `record_rate_limit_rejection`) and never imports the `metrics` crate
//! directly. The backend (the `metrics` facade + Prometheus exporter) is
//! confined to this file and gated behind the `metrics` cargo feature, so:
//!
//! - `--no-default-features` → every function below compiles to an inlined
//!   no-op and the metrics crates are not linked (true zero cost).
//! - feature on but `ATOM_METRICS_ENABLED=false` → the recorder is never
//!   installed and `/metrics` is not mounted; the facade macros fall through to
//!   the global no-op recorder.
//!
//! Swapping Prometheus pull for OTLP push later is an exporter change in
//! `init`/`render` only — call sites do not move.

use crate::db::Database;
use std::time::Duration;

/// Certificates per status and expiry bucket, read for the certificate gauges.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ExpiryMetricRow {
    pub status: String,
    pub bucket: String,
    pub count: i64,
}

/// Seconds until the first active or retiring authority of each kind expires,
/// read for the authority gauge.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AuthorityMetricRow {
    pub kind: String,
    pub seconds: f64,
}

/// Time spent in individual stages of a Proton operation. Only fixed
/// stage names and database kinds are labels, never app or caller data.
pub const APP_STAGE_DURATION: &str = "atom_app_stage_duration_seconds";

pub struct AppTimer {
    #[cfg(feature = "metrics")]
    start: Option<(std::time::Instant, crate::db::DatabaseKind, &'static str)>,
}

impl AppTimer {
    #[inline]
    pub fn start(db: crate::db::DatabaseKind, stage: &'static str) -> Self {
        #[cfg(not(feature = "metrics"))]
        let _ = (db, stage);
        Self {
            #[cfg(feature = "metrics")]
            start: enabled().then(|| (std::time::Instant::now(), db, stage)),
        }
    }

    /// A completed query can legitimately return no visible records. This
    /// measures execution errors, not the caller's authorization verdict.
    #[inline]
    pub fn finish<T, E>(self, result: Result<T, E>) -> Result<T, E> {
        #[cfg(feature = "metrics")]
        if let Some((start, db, stage)) = self.start {
            let elapsed = start.elapsed().as_secs_f64();
            let outcome = if result.is_ok() { "ok" } else { "error" };
            metrics::histogram!(APP_STAGE_DURATION, "backend" => db.as_str(),
                "stage" => stage, "result" => outcome)
            .record(elapsed);
        }
        result
    }
}

/// Histogram (seconds) of the app's decision latency, labelled by `result`.
pub const DECISION_DURATION: &str = "atom_authz_decision_duration_seconds";
/// Counter of calls to deprecated API fields, labelled by `api`
/// (`Query.resources`): what still uses them before they are removed.
pub const DEPRECATED_API_CALLS: &str = "atom_deprecated_api_calls_total";
/// Counter of audit-log writes that failed and were dropped.
pub const AUDIT_WRITE_FAILURES: &str = "atom_audit_write_failures_total";
/// Counter of hot-path audit events intentionally kept out of `audit_logs`.
pub const AUDIT_DB_SUPPRESSED: &str = "atom_audit_db_suppressed_total";
/// Counter of rate-limiter rejections, labelled by `category`.
pub const RATE_LIMIT_REJECTIONS: &str = "atom_rate_limit_rejections_total";
/// Counter of event-outbox rows whose delivery attempt failed (incremented
/// once per affected row, not once per batch).
pub const EVENT_OUTBOX_PUBLISH_FAILURES: &str = "atom_event_outbox_publish_failures_total";
/// Counter of event-outbox rows with a structurally-unparseable payload that
/// hit `outbox_max_attempts` and stopped being retried. Never incremented
/// for a publish failure (broker outage, etc.) — those stay retryable
/// forever regardless of `outbox_max_attempts`.
pub const EVENT_OUTBOX_EXHAUSTED: &str = "atom_event_outbox_exhausted_total";
/// Counter of the app's jobs that were run, labelled by `job`, as the app
/// declares it, and `outcome` (done|again|failed|gone).
pub const JOBS: &str = "atom_jobs_total";
/// Counter of the app's functions and hooks that were run, labelled by
/// `function`, as the app declares it, and `outcome` (done|refused|failed).
pub const FUNCTIONS: &str = "atom_functions_total";
/// Gauge of DB pool connections, labelled by `state` (total|idle).
pub const DB_POOL_CONNECTIONS: &str = "atom_db_pool_connections";
/// Counter of callout attempts, labelled by `operation`, `endpoint`,
/// `transport`, and `result` (allow|deny|transport_error|timeout).
pub const CALLOUT_CALLS: &str = "atom_callout_calls_total";
/// Histogram (seconds) of end-to-end callout latency per endpoint.
pub const CALLOUT_DURATION: &str = "atom_callout_call_duration_seconds";
/// Counter of CA key-provider operations. Labels are bounded to provider,
/// operation, and outcome; authority and tenant identifiers are never labels.
pub const PKI_KEY_PROVIDER_OPERATIONS: &str = "atom_pki_key_provider_operations_total";
/// Counter of subject enrollment operations. Labels are the bounded native
/// modes (`first`/`reenroll`) and outcomes; identities are never labels.
pub const PKI_ENROLLMENT_OPERATIONS: &str = "atom_pki_enrollment_operations_total";
/// Counter of rejected enrollment TCP connections, labelled by bounded limit
/// scope (`global` or `source`).
pub const PKI_ENROLLMENT_CONNECTION_REJECTIONS: &str =
    "atom_pki_enrollment_connection_rejections_total";
/// Counter of re-enrollment requests rejected before a client certificate was
/// authenticated, labelled only by the bounded transport (`native` or `est`).
pub const PKI_ENROLLMENT_PEER_REJECTIONS: &str = "atom_pki_enrollment_peer_rejections_total";
/// Counter for issuance, renewal, revocation, and enrollment outcomes. Rates
/// are derived by the metrics backend; labels are a fixed operation vocabulary.
pub const PKI_LIFECYCLE_OPERATIONS: &str = "atom_pki_lifecycle_operations_total";
/// Gauge of certificate inventory by bounded lifecycle state and expiry bucket.
pub const PKI_CERTIFICATE_EXPIRY_COUNT: &str = "atom_pki_certificate_expiry_count";
/// Current CRL artifact size for the managed publication path, labelled by
/// bounded authority kind rather than issuer UUID.
pub const PKI_CRL_SIZE_BYTES: &str = "atom_pki_crl_size_bytes";
/// Histogram of actual CRL regeneration time by bounded authority kind (cache
/// hits are not observations).
pub const PKI_CRL_GENERATION_DURATION: &str = "atom_pki_crl_generation_duration_seconds";
/// Minimum active/retiring authority time-to-expiry by bounded authority kind.
pub const PKI_AUTHORITY_TIME_TO_EXPIRY: &str = "atom_pki_authority_time_to_expiry_seconds";
/// Counter of cache reads, labelled by `category` (session|entity_status|
/// tenant_status|credential|credential_ceiling|grants) and `outcome`
/// (hit|miss|error).
pub const CACHE_LOOKUP: &str = "atom_cache_lookup_total";
/// Counter of cache invalidation/barrier operations, labelled by `category`
/// and `outcome` (ok|error).
pub const CACHE_INVALIDATION: &str = "atom_cache_invalidation_total";
/// Counter of post-miss cache writes, labelled by `category` and `outcome`
/// (applied|stale|error). A hit rate stuck at zero is ambiguous without this:
/// `stale` distinguishes "every write is being rejected because a barrier is
/// stuck dirty or the version keeps moving" from a merely cold cache.
pub const CACHE_POPULATE: &str = "atom_cache_populate_total";

#[cfg(feature = "metrics")]
mod backend {
    use super::*;
    use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
    use std::sync::OnceLock;

    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

    /// Install the Prometheus recorder when enabled. Idempotent; safe to call
    /// once at startup. A failed install is logged and leaves metrics disabled
    /// rather than aborting boot.
    pub fn init(enabled: bool) {
        if !enabled {
            tracing::info!("metrics disabled (ATOM_METRICS_ENABLED=false)");
            return;
        }
        match PrometheusBuilder::new().install_recorder() {
            Ok(handle) => {
                let _ = HANDLE.set(handle);
                tracing::info!("metrics enabled; Prometheus recorder installed");
            }
            Err(e) => tracing::error!("failed to install metrics recorder: {e}"),
        }
    }

    /// True when the recorder is installed (drives the `/metrics` route mount).
    pub fn enabled() -> bool {
        HANDLE.get().is_some()
    }

    /// Render the Prometheus exposition text. Samples DB-pool gauges first so a
    /// scrape always reflects the current pool, without a background sampler.
    pub fn render(pool: &Database) -> String {
        let Some(handle) = HANDLE.get() else {
            return String::new();
        };
        metrics::gauge!(DB_POOL_CONNECTIONS, "state" => "total").set(pool.size() as f64);
        metrics::gauge!(DB_POOL_CONNECTIONS, "state" => "idle").set(pool.num_idle() as f64);
        handle.render()
    }

    pub fn record_decision(elapsed: Duration, allowed: bool) {
        let result = if allowed { "allow" } else { "deny" };
        metrics::histogram!(DECISION_DURATION, "result" => result).record(elapsed.as_secs_f64());
    }

    pub fn record_deprecated_call(api: String) {
        metrics::counter!(DEPRECATED_API_CALLS, "api" => api).increment(1);
    }

    pub fn record_audit_failure() {
        metrics::counter!(AUDIT_WRITE_FAILURES).increment(1);
    }

    pub fn record_audit_db_suppressed(category: &'static str) {
        metrics::counter!(AUDIT_DB_SUPPRESSED, "category" => category).increment(1);
    }

    pub fn record_rate_limit_rejection(category: &'static str) {
        metrics::counter!(RATE_LIMIT_REJECTIONS, "category" => category).increment(1);
    }

    pub fn record_outbox_publish_failure(rows: u64) {
        metrics::counter!(EVENT_OUTBOX_PUBLISH_FAILURES).increment(rows);
    }

    pub fn record_outbox_exhausted() {
        metrics::counter!(EVENT_OUTBOX_EXHAUSTED).increment(1);
    }

    pub fn record_job(job: &str, outcome: &'static str) {
        metrics::counter!(JOBS, "job" => job.to_string(), "outcome" => outcome).increment(1);
    }

    pub fn record_function(function: &str, outcome: &'static str) {
        let function = function.to_string();
        metrics::counter!(FUNCTIONS, "function" => function, "outcome" => outcome).increment(1);
    }

    pub fn record_callout(
        operation: &str,
        endpoint: &str,
        transport: &'static str,
        result: &'static str,
        elapsed: Duration,
    ) {
        // Operation and endpoint labels are bounded by the callout config
        // (finite, operator-controlled) — safe as high-cardinality labels.
        metrics::counter!(
            CALLOUT_CALLS,
            "operation" => operation.to_string(),
            "endpoint" => endpoint.to_string(),
            "transport" => transport,
            "result" => result,
        )
        .increment(1);
        metrics::histogram!(
            CALLOUT_DURATION,
            "operation" => operation.to_string(),
            "endpoint" => endpoint.to_string(),
            "transport" => transport,
        )
        .record(elapsed.as_secs_f64());
    }

    pub fn record_pki_key_provider_operation(
        provider: &'static str,
        operation: &'static str,
        outcome: &'static str,
    ) {
        metrics::counter!(
            PKI_KEY_PROVIDER_OPERATIONS,
            "provider" => provider,
            "operation" => operation,
            "outcome" => outcome
        )
        .increment(1);
    }

    pub fn record_pki_enrollment(mode: &'static str, outcome: &'static str) {
        metrics::counter!(
            PKI_ENROLLMENT_OPERATIONS,
            "mode" => mode,
            "outcome" => outcome
        )
        .increment(1);
    }

    pub fn record_pki_enrollment_connection_rejection(scope: &'static str) {
        metrics::counter!(PKI_ENROLLMENT_CONNECTION_REJECTIONS, "scope" => scope).increment(1);
    }

    pub fn record_pki_enrollment_peer_rejection(transport: &'static str) {
        metrics::counter!(PKI_ENROLLMENT_PEER_REJECTIONS, "transport" => transport).increment(1);
    }

    pub fn record_pki_lifecycle_operation(operation: &'static str, outcome: &'static str) {
        metrics::counter!(
            PKI_LIFECYCLE_OPERATIONS,
            "operation" => operation,
            "outcome" => outcome
        )
        .increment(1);
    }

    pub fn record_pki_fleet_snapshot(
        expiry_rows: &[super::ExpiryMetricRow],
        authority_rows: &[super::AuthorityMetricRow],
    ) {
        const STATUSES: [&str; 3] = ["active", "revoked", "revocation_pending"];
        const BUCKETS: [&str; 5] = ["expired", "lt_1h", "lt_24h", "lt_7d", "gte_7d"];
        for status in STATUSES {
            for bucket in BUCKETS {
                metrics::gauge!(
                    PKI_CERTIFICATE_EXPIRY_COUNT,
                    "status" => status,
                    "bucket" => bucket
                )
                .set(0.0);
            }
        }
        for row in expiry_rows {
            let Some(status) = STATUSES
                .iter()
                .copied()
                .find(|value| *value == row.status.as_str())
            else {
                continue;
            };
            let Some(bucket) = BUCKETS
                .iter()
                .copied()
                .find(|value| *value == row.bucket.as_str())
            else {
                continue;
            };
            metrics::gauge!(
                PKI_CERTIFICATE_EXPIRY_COUNT,
                "status" => status,
                "bucket" => bucket
            )
            .set(row.count.max(0) as f64);
        }

        const AUTHORITY_KINDS: [&str; 4] = [
            "root",
            "platform_intermediate",
            "platform_leaf_issuer",
            "tenant_intermediate",
        ];
        // Prometheus recorders cannot unregister one labeled gauge through
        // the facade. NaN explicitly represents an absent authority kind and
        // prevents a missing fleet from looking like a real zero-second CA,
        // which would otherwise trigger false expiry alerts.
        for kind in AUTHORITY_KINDS {
            metrics::gauge!(PKI_AUTHORITY_TIME_TO_EXPIRY, "kind" => kind).set(f64::NAN);
        }
        for row in authority_rows {
            let Some(kind) = AUTHORITY_KINDS
                .iter()
                .copied()
                .find(|value| *value == row.kind.as_str())
            else {
                continue;
            };
            metrics::gauge!(PKI_AUTHORITY_TIME_TO_EXPIRY, "kind" => kind).set(row.seconds.max(0.0));
        }
    }

    pub fn record_pki_crl(
        issuer_kind: &'static str,
        size_bytes: usize,
        generation_elapsed: Option<Duration>,
    ) {
        metrics::gauge!(PKI_CRL_SIZE_BYTES, "issuer_kind" => issuer_kind).set(size_bytes as f64);
        if let Some(elapsed) = generation_elapsed {
            metrics::histogram!(PKI_CRL_GENERATION_DURATION, "issuer_kind" => issuer_kind)
                .record(elapsed.as_secs_f64());
        }
    }

    pub fn record_cache_lookup(category: &'static str, outcome: &'static str) {
        metrics::counter!(CACHE_LOOKUP, "category" => category, "outcome" => outcome).increment(1);
    }

    pub fn record_cache_invalidation(category: &'static str, outcome: &'static str) {
        metrics::counter!(CACHE_INVALIDATION, "category" => category, "outcome" => outcome)
            .increment(1);
    }

    pub fn record_cache_populate(category: &'static str, outcome: &'static str) {
        metrics::counter!(CACHE_POPULATE, "category" => category, "outcome" => outcome)
            .increment(1);
    }
}

#[cfg(not(feature = "metrics"))]
mod backend {
    use super::*;

    #[inline]
    pub fn init(_enabled: bool) {}
    #[inline]
    pub fn enabled() -> bool {
        false
    }
    #[inline]
    pub fn render(_pool: &Database) -> String {
        String::new()
    }
    #[inline]
    pub fn record_decision(_elapsed: Duration, _allowed: bool) {}
    #[inline]
    pub fn record_deprecated_call(_api: String) {}
    #[inline]
    pub fn record_audit_failure() {}
    #[inline]
    pub fn record_audit_db_suppressed(_category: &'static str) {}
    #[inline]
    pub fn record_rate_limit_rejection(_category: &'static str) {}
    #[inline]
    pub fn record_outbox_publish_failure(_rows: u64) {}
    #[inline]
    pub fn record_outbox_exhausted() {}
    #[inline]
    pub fn record_job(_job: &str, _outcome: &'static str) {}
    #[inline]
    pub fn record_function(_function: &str, _outcome: &'static str) {}
    #[inline]
    pub fn record_callout(
        _operation: &str,
        _endpoint: &str,
        _transport: &'static str,
        _result: &'static str,
        _elapsed: Duration,
    ) {
    }
    #[inline]
    pub fn record_pki_key_provider_operation(
        _provider: &'static str,
        _operation: &'static str,
        _outcome: &'static str,
    ) {
    }
    #[inline]
    pub fn record_pki_enrollment(_mode: &'static str, _outcome: &'static str) {}
    #[inline]
    pub fn record_pki_enrollment_connection_rejection(_scope: &'static str) {}
    #[inline]
    pub fn record_pki_enrollment_peer_rejection(_transport: &'static str) {}
    #[inline]
    pub fn record_pki_lifecycle_operation(_operation: &'static str, _outcome: &'static str) {}
    #[inline]
    pub fn record_pki_fleet_snapshot(
        _expiry_rows: &[super::ExpiryMetricRow],
        _authority_rows: &[super::AuthorityMetricRow],
    ) {
    }
    #[inline]
    pub fn record_pki_crl(
        _issuer_kind: &'static str,
        _size_bytes: usize,
        _generation_elapsed: Option<Duration>,
    ) {
    }
    #[inline]
    pub fn record_cache_lookup(_category: &'static str, _outcome: &'static str) {}
    #[inline]
    pub fn record_cache_invalidation(_category: &'static str, _outcome: &'static str) {}
    #[inline]
    pub fn record_cache_populate(_category: &'static str, _outcome: &'static str) {}
}

pub use backend::{
    enabled, init, record_audit_db_suppressed, record_audit_failure, record_cache_invalidation,
    record_cache_lookup, record_cache_populate, record_callout, record_decision,
    record_deprecated_call, record_function, record_job, record_outbox_exhausted,
    record_outbox_publish_failure, record_pki_crl, record_pki_enrollment,
    record_pki_enrollment_connection_rejection, record_pki_enrollment_peer_rejection,
    record_pki_fleet_snapshot, record_pki_key_provider_operation, record_pki_lifecycle_operation,
    record_rate_limit_rejection, render,
};

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Error)]
#[allow(dead_code)]
pub enum AppError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unauthorized(String),
    #[error("forbidden")]
    Forbidden,
    /// Forbidden, with a reason meant for the caller.
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Conflict(String),
    /// A conflict with another's write of the same record, which is at this
    /// revision now, when the caller may know.
    #[error("{message}")]
    Moved {
        message: String,
        revision: Option<i64>,
    },
    #[error("{0}")]
    PayloadTooLarge(String),
    #[error("{message}")]
    RateLimited {
        message: String,
        retry_after_secs: u64,
    },
    #[error("{0}")]
    ServiceUnavailable(String),
    #[error("database error")]
    Database(#[from] sqlx::Error),
    #[error("internal error")]
    Internal(#[from] anyhow::Error),
}

#[allow(dead_code)]
impl AppError {
    /// Audit outcome for a failed operation. Authorization failures are `Deny`;
    /// everything else (validation, conflict, DB, internal) is a system `Error`.
    pub fn audit_outcome(&self) -> crate::models::enums::AuditOutcome {
        use crate::models::enums::AuditOutcome;
        match self {
            AppError::Unauthorized(_) | AppError::Forbidden | AppError::Denied(_) => {
                AuditOutcome::Deny
            }
            _ => AuditOutcome::Error,
        }
    }

    pub fn not_found(what: impl Into<String>) -> Self {
        AppError::NotFound(what.into())
    }
    pub fn bad_request(msg: impl Into<String>) -> Self {
        AppError::BadRequest(msg.into())
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        AppError::Unauthorized(msg.into())
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        AppError::Conflict(msg.into())
    }
    pub fn payload_too_large(msg: impl Into<String>) -> Self {
        AppError::PayloadTooLarge(msg.into())
    }
    pub fn rate_limited(msg: impl Into<String>, retry_after_secs: u64) -> Self {
        AppError::RateLimited {
            message: msg.into(),
            retry_after_secs,
        }
    }
    pub fn service_unavailable(msg: impl Into<String>) -> Self {
        AppError::ServiceUnavailable(msg.into())
    }
}

/// Stable, public GraphQL/API error code (issue #101). Frozen set for v1 —
/// see `api/v1/graphql-error-contract.md`. Adding a tenth variant is a
/// breaking change to that contract, not a routine addition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicErrorCode {
    BadRequest,
    Unauthenticated,
    Forbidden,
    NotFound,
    Conflict,
    PayloadTooLarge,
    RateLimited,
    ServiceUnavailable,
    Internal,
}

impl PublicErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "BAD_REQUEST",
            Self::Unauthenticated => "UNAUTHENTICATED",
            Self::Forbidden => "FORBIDDEN",
            Self::NotFound => "NOT_FOUND",
            Self::Conflict => "CONFLICT",
            Self::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            Self::RateLimited => "RATE_LIMITED",
            Self::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            Self::Internal => "INTERNAL",
        }
    }
}

/// The public shape of an `AppError`: a stable code, a message already
/// screened for safety, whether a client may retry, and — only for
/// `RateLimited` when the caller supplied a window — how long to wait.
/// Never carries SQL text, stack traces, or policy internals; see
/// [`AppError::public_contract`].
#[derive(Debug, Clone)]
pub struct PublicError {
    pub code: PublicErrorCode,
    pub message: String,
    pub retryable: bool,
    pub retry_after_secs: Option<u64>,
    /// For a conflict with another's write: the record's revision now.
    pub revision: Option<i64>,
}

impl AppError {
    fn not_retryable(code: PublicErrorCode, message: impl Into<String>) -> PublicError {
        PublicError {
            code,
            message: message.into(),
            retryable: false,
            retry_after_secs: None,
            revision: None,
        }
    }

    /// The one exhaustive mapping from `AppError` to public contract data —
    /// code, safe message, retryability, and retry-after. GraphQL
    /// (`graphql::auth::gql_error`) and REST (`IntoResponse`) both derive
    /// their error shape from this. gRPC has its own `tonic::Status` mapping.
    pub fn public_contract(&self) -> PublicError {
        match self {
            AppError::NotFound(m) => Self::not_retryable(PublicErrorCode::NotFound, m.clone()),
            AppError::BadRequest(m) => Self::not_retryable(PublicErrorCode::BadRequest, m.clone()),
            AppError::Unauthorized(m) => {
                Self::not_retryable(PublicErrorCode::Unauthenticated, m.clone())
            }
            AppError::Forbidden => Self::not_retryable(PublicErrorCode::Forbidden, "forbidden"),
            AppError::Denied(m) => Self::not_retryable(PublicErrorCode::Forbidden, m.clone()),
            AppError::Conflict(m) => Self::not_retryable(PublicErrorCode::Conflict, m.clone()),
            AppError::Moved { message, revision } => PublicError {
                revision: *revision,
                ..Self::not_retryable(PublicErrorCode::Conflict, message.clone())
            },
            AppError::PayloadTooLarge(m) => {
                Self::not_retryable(PublicErrorCode::PayloadTooLarge, m.clone())
            }
            AppError::RateLimited {
                message,
                retry_after_secs,
            } => PublicError {
                code: PublicErrorCode::RateLimited,
                message: message.clone(),
                retryable: true,
                retry_after_secs: Some(*retry_after_secs),
                revision: None,
            },
            AppError::ServiceUnavailable(m) => PublicError {
                code: PublicErrorCode::ServiceUnavailable,
                message: m.clone(),
                retryable: true,
                retry_after_secs: None,
                revision: None,
            },
            // The app's caller tables refuse a write in words meant for the
            // caller (a kind the app has no table for).
            AppError::Database(sqlx::Error::Database(db))
                if db.code().as_deref() == Some(APP_CALLER_REFUSED) =>
            {
                Self::not_retryable(PublicErrorCode::BadRequest, db.message())
            }
            AppError::Database(e) => match database_constraint_violation(e) {
                Some(DatabaseConstraintViolation::Unique) => {
                    Self::not_retryable(PublicErrorCode::Conflict, "already exists")
                }
                Some(DatabaseConstraintViolation::ForeignKey) => {
                    tracing::warn!("foreign-key violation: {e}");
                    Self::not_retryable(PublicErrorCode::BadRequest, "invalid reference")
                }
                Some(DatabaseConstraintViolation::Check) => {
                    tracing::warn!("check violation: {e}");
                    Self::not_retryable(PublicErrorCode::BadRequest, "invalid value")
                }
                None if is_busy(e) => {
                    tracing::warn!("database busy: {e}");
                    PublicError {
                        code: PublicErrorCode::ServiceUnavailable,
                        message: BUSY.into(),
                        retryable: true,
                        retry_after_secs: None,
                        revision: None,
                    }
                }
                None => {
                    tracing::error!("db error: {e}");
                    Self::not_retryable(PublicErrorCode::Internal, "database error")
                }
            },
            AppError::Internal(e) => {
                tracing::error!("internal error: {e}");
                Self::not_retryable(PublicErrorCode::Internal, "internal error")
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        self.public_contract().into_response()
    }
}

/// How REST reports an error: `{"error": <message>, "code": <code>}`.
impl IntoResponse for PublicError {
    fn into_response(self) -> Response {
        let status = match self.code {
            PublicErrorCode::BadRequest => StatusCode::BAD_REQUEST,
            PublicErrorCode::Unauthenticated => StatusCode::UNAUTHORIZED,
            PublicErrorCode::Forbidden => StatusCode::FORBIDDEN,
            PublicErrorCode::NotFound => StatusCode::NOT_FOUND,
            PublicErrorCode::Conflict => StatusCode::CONFLICT,
            PublicErrorCode::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            PublicErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            PublicErrorCode::ServiceUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            PublicErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let mut body = json!({ "error": self.message, "code": self.code.as_str() });
        if let Some(revision) = self.revision {
            body["revision"] = revision.into();
        }
        let mut response = (status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after_secs {
            let headers = response.headers_mut();
            headers.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

impl From<AppError> for tonic::Status {
    fn from(err: AppError) -> Self {
        match err {
            AppError::NotFound(msg) => tonic::Status::not_found(msg),
            AppError::BadRequest(msg) => tonic::Status::invalid_argument(msg),
            AppError::Unauthorized(msg) => tonic::Status::unauthenticated(msg),
            AppError::Forbidden => tonic::Status::permission_denied("forbidden"),
            AppError::Denied(m) => tonic::Status::permission_denied(m),
            AppError::Conflict(msg) => tonic::Status::already_exists(msg),
            AppError::Moved { message, .. } => tonic::Status::aborted(message),
            AppError::PayloadTooLarge(msg) => tonic::Status::invalid_argument(msg),
            AppError::RateLimited { message, .. } => tonic::Status::resource_exhausted(message),
            AppError::ServiceUnavailable(msg) => tonic::Status::unavailable(msg),
            AppError::Database(e) => {
                match classify_database_error(&e) {
                    DatabaseErrorKind::Unique => {
                        return tonic::Status::already_exists("already exists");
                    }
                    DatabaseErrorKind::ForeignKey => {
                        tracing::warn!("foreign-key violation: {e}");
                        return tonic::Status::invalid_argument("invalid reference");
                    }
                    DatabaseErrorKind::Check => {
                        tracing::warn!("check violation: {e}");
                        return tonic::Status::invalid_argument("invalid value");
                    }
                    DatabaseErrorKind::Busy => {
                        tracing::warn!("database busy: {e}");
                        return tonic::Status::unavailable(BUSY);
                    }
                    DatabaseErrorKind::NotFound | DatabaseErrorKind::Internal => {}
                }
                tracing::error!("db error: {e}");
                tonic::Status::internal("database error")
            }
            AppError::Internal(e) => {
                tracing::error!("internal error: {e}");
                tonic::Status::internal("internal error")
            }
        }
    }
}

const BUSY: &str = "database is busy; retry shortly";

pub fn db_err(e: sqlx::Error) -> AppError {
    match classify_database_error(&e) {
        DatabaseErrorKind::NotFound => AppError::NotFound("not found".to_string()),
        DatabaseErrorKind::Busy => {
            tracing::warn!("database busy: {e}");
            AppError::ServiceUnavailable(BUSY.to_string())
        }
        DatabaseErrorKind::Unique
        | DatabaseErrorKind::ForeignKey
        | DatabaseErrorKind::Check
        | DatabaseErrorKind::Internal => AppError::Database(e),
    }
}

/// Backend-neutral classification of a database failure, computed once ahead
/// of transport mapping. Only the kinds Postgres actually produces today are
/// represented — a busy/unavailable kind belongs to whichever backend phase
/// first needs it (see `product-docs/development/database-backends/`), not
/// here as a currently-unreachable placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseErrorKind {
    NotFound,
    Unique,
    ForeignKey,
    Check,
    /// SQLite could not take its write lock within the busy timeout, or
    /// PostgreSQL undid the transaction for another's ([`is_write_conflict`])
    /// or stopped a statement that took too long.
    /// Nothing was written: the caller may ask again.
    Busy,
    Internal,
}

pub fn classify_database_error(e: &sqlx::Error) -> DatabaseErrorKind {
    match e {
        sqlx::Error::RowNotFound => DatabaseErrorKind::NotFound,
        _ => match database_constraint_violation(e) {
            Some(DatabaseConstraintViolation::Unique) => DatabaseErrorKind::Unique,
            Some(DatabaseConstraintViolation::ForeignKey) => DatabaseErrorKind::ForeignKey,
            Some(DatabaseConstraintViolation::Check) => DatabaseErrorKind::Check,
            None if is_busy(e) => DatabaseErrorKind::Busy,
            None => DatabaseErrorKind::Internal,
        },
    }
}

/// The partial unique index backing entity `external_id` uniqueness
/// (`migrations/001_initial.sql`). Postgres reports the index name as
/// the violated constraint, which is what lets a 23505 be attributed to
/// `external_id` rather than to `name` or `alias`.
/// Each caller kind's table has its own index (`device_external_id_live`).
const EXTERNAL_ID_INDEX_SUFFIX: &str = "_external_id_live";
const ENTITY_EMAIL_INDEX: &str = "idx_entity_emails_email";

fn is_external_id_index(name: &str) -> bool {
    name.ends_with(EXTERNAL_ID_INDEX_SUFFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DatabaseConstraintViolation {
    Unique,
    ForeignKey,
    Check,
}

/// The SQLSTATE with which the writes through `entities` refuse what the app's
/// caller tables cannot hold.
pub const APP_CALLER_REFUSED: &str = "AT001";

fn database_constraint_violation(e: &sqlx::Error) -> Option<DatabaseConstraintViolation> {
    let sqlx::Error::Database(db) = e else {
        return None;
    };
    // SQLite reports an `ON DELETE RESTRICT` foreign-key failure with the
    // trigger code (1811) rather than 787; the message tells them apart.
    if db.code().as_deref() == Some("1811") && db.message().starts_with("FOREIGN KEY constraint") {
        return Some(DatabaseConstraintViolation::ForeignKey);
    }
    database_constraint_violation_code(db.code().as_deref())
}

fn database_constraint_violation_code(code: Option<&str>) -> Option<DatabaseConstraintViolation> {
    match code {
        // PostgreSQL SQLSTATEs.
        Some("23505") => Some(DatabaseConstraintViolation::Unique),
        Some("23503") => Some(DatabaseConstraintViolation::ForeignKey),
        Some("23514") => Some(DatabaseConstraintViolation::Check),
        // SQLite extended result codes: UNIQUE (2067) and PRIMARY KEY (1555),
        // FOREIGN KEY (787), CHECK (275) and trigger `RAISE(ABORT)` (1811), which
        // is how the schema's invariant triggers report a violation.
        Some("2067") | Some("1555") => Some(DatabaseConstraintViolation::Unique),
        Some("787") => Some(DatabaseConstraintViolation::ForeignKey),
        Some("275") | Some("1811") => Some(DatabaseConstraintViolation::Check),
        _ => None,
    }
}

fn database_code(e: &sqlx::Error) -> Option<std::borrow::Cow<'_, str>> {
    match e {
        sqlx::Error::Database(db) => db.code(),
        _ => None,
    }
}

/// With no connection free, or no turn to write, nothing was asked of it yet.
fn is_busy(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::PoolTimedOut)
        || database_code(e).is_some_and(|code| {
            is_write_conflict_code(&code) || is_sqlite_busy_code(&code) || code == TOOK_TOO_LONG
        })
}

/// PostgreSQL's `query_canceled`, as after its `statement_timeout`.
const TOOK_TOO_LONG: &str = "57014";

/// SQLite `SQLITE_BUSY` / `SQLITE_LOCKED` (primary codes 5 and 6, and their
/// extended variants). A SQLSTATE has five characters, SQLite's codes fewer.
fn is_sqlite_busy_code(code: &str) -> bool {
    code.len() < 5
        && code
            .parse::<i32>()
            .is_ok_and(|code| matches!(code & 0xff, 5 | 6))
}

/// PostgreSQL's serialization failure and deadlock.
fn is_write_conflict_code(code: &str) -> bool {
    matches!(code, "40001" | "40P01")
}

/// True when PostgreSQL undid a transaction because another one changed the
/// same rows first. Run again from its start, it sees what the other left.
pub fn is_write_conflict(e: &sqlx::Error) -> bool {
    database_code(e).is_some_and(|code| is_write_conflict_code(&code))
}

/// True for a uniqueness (or primary-key) violation on either backend.
pub fn is_unique_violation(e: &sqlx::Error) -> bool {
    database_constraint_violation(e) == Some(DatabaseConstraintViolation::Unique)
}

/// True for a foreign-key violation on either backend.
pub fn is_foreign_key_violation(e: &sqlx::Error) -> bool {
    database_constraint_violation(e) == Some(DatabaseConstraintViolation::ForeignKey)
}

/// True for a `CHECK` violation on either backend, including the schema's
/// invariant triggers (PostgreSQL raises them as `check_violation`, SQLite as a
/// trigger abort).
pub fn is_check_violation(e: &sqlx::Error) -> bool {
    database_constraint_violation(e) == Some(DatabaseConstraintViolation::Check)
}

/// The constraint a unique violation names, if this error is one. PostgreSQL
/// reports the constraint or index; SQLite reports `index '<name>'` in the
/// message for expression indexes, which is what the entity identifiers use.
pub fn unique_violation_constraint(e: &sqlx::Error) -> Option<&str> {
    let sqlx::Error::Database(db) = e else {
        return None;
    };
    match db.code().as_deref() {
        Some("23505") => db.constraint(),
        Some("2067") | Some("1555") => {
            let message = db.message();
            message
                .split("index '")
                .nth(1)
                .and_then(|rest| rest.split('\'').next())
        }
        _ => None,
    }
}

/// Maps a unique-violation (23505) raised while clearing a tombstone back into a
/// caller-facing conflict: a soft-deleted name/alias/email/external_id was
/// re-taken by a live row while the record sat in the retention window, so it can
/// no longer be restored under its old identifier. Other errors pass through
/// `db_err`.
pub fn restore_conflict(e: sqlx::Error) -> AppError {
    // The `external_id` index deliberately excludes soft-deleted rows, so
    // deleting an entity frees its identifier for a replacement device. That is
    // the wanted behaviour, but it means a restore can lose the race — name the
    // field so the operator knows which one to free.
    if unique_violation_constraint(&e).is_some_and(is_external_id_index) {
        return AppError::conflict(
            "another live entity in this tenant took this entity's externalId while it was \
             deleted; clear or change that entity's externalId before restoring",
        );
    }
    if unique_violation_constraint(&e) == Some(ENTITY_EMAIL_INDEX) {
        return AppError::conflict(
            "another live entity took this entity's email while it was deleted; clear or change \
             that entity's email before restoring",
        );
    }
    if is_unique_violation(&e) {
        return AppError::conflict(
            "a live record already uses this name; rename the conflicting record before restoring",
        );
    }
    db_err(e)
}

/// Maps the entity `external_id` unique-violation (23505 on
/// a kind table's `…_external_id_live`) into an actionable conflict naming the field.
/// Without this the generic 23505 handling reports a bare "already exists",
/// which a caller writing several unique fields at once cannot act on. Every
/// other error — including a 23505 on `name` or `alias` — passes through
/// `db_err` unchanged.
pub fn entity_write_conflict(e: sqlx::Error) -> AppError {
    if unique_violation_constraint(&e).is_some_and(is_external_id_index) {
        return AppError::conflict("externalId is already used by another entity in this tenant");
    }
    if unique_violation_constraint(&e) == Some(ENTITY_EMAIL_INDEX) {
        return AppError::conflict("Email address already taken");
    }
    db_err(e)
}

#[cfg(test)]
mod tests {
    use super::{
        classify_database_error, database_constraint_violation_code, db_err, is_sqlite_busy_code,
        is_write_conflict_code, DatabaseConstraintViolation, DatabaseErrorKind,
    };
    use crate::error::AppError;
    use axum::response::IntoResponse;

    #[tokio::test]
    async fn rest_errors_carry_the_public_message_and_code() {
        for (error, status, message, code) in [
            (
                AppError::not_found("no tenant"),
                404,
                "no tenant",
                "NOT_FOUND",
            ),
            (
                AppError::Denied("not now".into()),
                403,
                "not now",
                "FORBIDDEN",
            ),
            (
                AppError::Database(sqlx::Error::WorkerCrashed),
                500,
                "database error",
                "INTERNAL",
            ),
            (
                AppError::Database(sqlx::Error::PoolTimedOut),
                503,
                super::BUSY,
                "SERVICE_UNAVAILABLE",
            ),
        ] {
            let response = error.into_response();
            assert_eq!(response.status(), status);
            let body = axum::body::to_bytes(response.into_body(), 1024).await;
            let body: serde_json::Value = serde_json::from_slice(&body.unwrap()).unwrap();
            assert_eq!(body, serde_json::json!({ "error": message, "code": code }));
        }
        let limited = AppError::rate_limited("slow down", 7).into_response();
        assert_eq!(limited.status(), 429);
        assert_eq!(limited.headers()["retry-after"], "7");
    }

    #[test]
    fn frozen_database_constraint_codes_are_classified_once_for_http_and_grpc() {
        assert_eq!(
            database_constraint_violation_code(Some("23505")),
            Some(DatabaseConstraintViolation::Unique)
        );
        assert_eq!(
            database_constraint_violation_code(Some("23503")),
            Some(DatabaseConstraintViolation::ForeignKey)
        );
        assert_eq!(
            database_constraint_violation_code(Some("23514")),
            Some(DatabaseConstraintViolation::Check)
        );
        assert_eq!(database_constraint_violation_code(Some("40001")), None);
        assert_eq!(database_constraint_violation_code(None), None);
    }

    #[test]
    fn only_locks_and_write_conflicts_are_busy() {
        for code in ["5", "6", "261", "517"] {
            assert!(is_sqlite_busy_code(code), "{code}");
        }
        for code in ["40001", "40P01"] {
            assert!(is_write_conflict_code(code) && !is_sqlite_busy_code(code));
        }
        // PostgreSQL's "permission denied" ends in the bits of SQLITE_BUSY.
        for code in ["42501", "23505", "1"] {
            assert!(
                !is_sqlite_busy_code(code) && !is_write_conflict_code(code),
                "{code}"
            );
        }
    }

    // Issue #101: `public_contract()` is the one exhaustive AppError -> public
    // contract mapping every transport (today: the GraphQL error adapter)
    // must reuse rather than re-deriving message/code/retry rules. Every
    // non-Database, non-Internal variant is covered directly here; the
    // Database-constraint-violation arm reuses `database_constraint_violation`
    // (tested above) and is additionally proven end-to-end against a real
    // unique-violation in `tests/it/m55_graphql_error_contract.rs`.
    #[test]
    fn public_contract_maps_every_variant_to_its_frozen_code_and_retry_behavior() {
        use super::{AppError, PublicErrorCode};

        let cases: Vec<(AppError, PublicErrorCode, bool, Option<u64>)> = vec![
            (
                AppError::not_found("x not found"),
                PublicErrorCode::NotFound,
                false,
                None,
            ),
            (
                AppError::bad_request("bad input"),
                PublicErrorCode::BadRequest,
                false,
                None,
            ),
            (
                AppError::unauthorized("no session"),
                PublicErrorCode::Unauthenticated,
                false,
                None,
            ),
            (AppError::Forbidden, PublicErrorCode::Forbidden, false, None),
            (
                AppError::conflict("already exists"),
                PublicErrorCode::Conflict,
                false,
                None,
            ),
            (
                AppError::payload_too_large("too big"),
                PublicErrorCode::PayloadTooLarge,
                false,
                None,
            ),
            (
                AppError::rate_limited("slow down", 30),
                PublicErrorCode::RateLimited,
                true,
                Some(30),
            ),
            (
                AppError::service_unavailable("try later"),
                PublicErrorCode::ServiceUnavailable,
                true,
                None,
            ),
            (
                AppError::Internal(anyhow::anyhow!("boom")),
                PublicErrorCode::Internal,
                false,
                None,
            ),
        ];

        for (err, expected_code, expected_retryable, expected_retry_after) in cases {
            let contract = err.public_contract();
            assert_eq!(
                contract.code, expected_code,
                "{expected_code:?}: {}",
                contract.message
            );
            assert_eq!(contract.retryable, expected_retryable, "{expected_code:?}");
            assert_eq!(
                contract.retry_after_secs, expected_retry_after,
                "{expected_code:?}"
            );
            assert_eq!(contract.code.as_str(), expected_code.as_str());
        }
    }

    #[test]
    fn public_error_codes_are_frozen_strings() {
        use super::PublicErrorCode::*;
        assert_eq!(
            [
                BadRequest,
                Unauthenticated,
                Forbidden,
                NotFound,
                Conflict,
                PayloadTooLarge,
                RateLimited,
                ServiceUnavailable,
                Internal,
            ]
            .map(|code| code.as_str()),
            [
                "BAD_REQUEST",
                "UNAUTHENTICATED",
                "FORBIDDEN",
                "NOT_FOUND",
                "CONFLICT",
                "PAYLOAD_TOO_LARGE",
                "RATE_LIMITED",
                "SERVICE_UNAVAILABLE",
                "INTERNAL",
            ]
        );
    }

    #[test]
    fn row_not_found_classifies_as_not_found_and_db_err_converts_it() {
        assert_eq!(
            classify_database_error(&sqlx::Error::RowNotFound),
            DatabaseErrorKind::NotFound
        );
        assert!(matches!(
            db_err(sqlx::Error::RowNotFound),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn an_unclassified_error_stays_internal_and_db_err_preserves_it_as_database() {
        let e = sqlx::Error::PoolClosed;
        assert_eq!(classify_database_error(&e), DatabaseErrorKind::Internal);
        assert!(matches!(
            db_err(sqlx::Error::PoolClosed),
            AppError::Database(sqlx::Error::PoolClosed)
        ));
    }
}

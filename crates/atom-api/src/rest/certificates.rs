//! Certificates and the authorities that issue them.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    certs::{
        authorities::{self, Authority, Provisioned},
        certificates::{
            self, BulkRevocation, CertificatePage, CertificateQuery, EntityRevocation,
            IssueFromCsr, IssueGenerated, Renewal, Revocation, Revoked,
        },
        lifecycle::BulkRevocationBatch,
        service::{CertificateRecord, CertificateRevocationResult, IssuedCertificate},
    },
    error::AppError,
    state::AppState,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// A certificate, with when it is due for renewal.
#[derive(Serialize)]
pub struct Certificate {
    #[serde(flatten)]
    record: CertificateRecord,
    renewal_due_at: chrono::DateTime<chrono::Utc>,
}

async fn shown(state: &AppState, mut record: CertificateRecord) -> Result<Certificate, AppError> {
    let renewal_due_at = certificates::renewal_due_at(state, &record).await?;
    record.renewal_due_at = None;
    Ok(Certificate {
        record,
        renewal_due_at,
    })
}

#[derive(Serialize)]
pub struct Certificates {
    items: Vec<Certificate>,
    total: i64,
}

/// `GET /certificates`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<CertificateQuery>,
) -> Answer<Certificates> {
    let CertificatePage { items, total } = certificates::list(&state, &auth, query).await?;
    let mut shown_items = Vec::with_capacity(items.len());
    for record in items {
        shown_items.push(shown(&state, record).await?);
    }
    Ok(axum::Json(Certificates {
        items: shown_items,
        total,
    }))
}

/// `GET /certificates/:id`
pub async fn get(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Certificate> {
    let record = certificates::get(&state, &auth, id).await?;
    Ok(axum::Json(shown(&state, record).await?))
}

type Issued = Result<(StatusCode, axum::Json<IssuedCertificate>), AppError>;

/// `POST /entities/:id/certificates`: from the subject's CSR.
pub async fn issue_from_csr(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(input): Json<IssueFromCsr>,
) -> Issued {
    let issued = certificates::issue_from_csr(&state, &auth, entity_id, input).await?;
    let status = if issued.idempotent_replay {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, axum::Json(issued)))
}

/// `POST /entities/:id/certificates/generated`: with a one-time key.
pub async fn issue_generated(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(input): Json<IssueGenerated>,
) -> Issued {
    let issued = certificates::issue_generated(&state, &auth, entity_id, input).await?;
    Ok((StatusCode::CREATED, axum::Json(issued)))
}

/// `POST /entities/:id/certificates/revoke`
pub async fn revoke_entity(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(input): Json<EntityRevocation>,
) -> Answer<Revoked> {
    certificates::revoke_entity(&state, &auth, entity_id, input)
        .await
        .map(axum::Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewFromCsr {
    ttl_secs: Option<u64>,
    csr_pem: String,
    #[serde(default)]
    revoke_old: bool,
    idempotency_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewGenerated {
    ttl_secs: Option<u64>,
    #[serde(default)]
    revoke_old: bool,
    idempotency_key: String,
}

/// `POST /certificates/:id/renew`: from the subject's CSR.
pub async fn renew_from_csr(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(input): Json<RenewFromCsr>,
) -> Issued {
    let renewal = Renewal {
        ttl_secs: input.ttl_secs,
        csr_pem: Some(input.csr_pem),
        revoke_old: input.revoke_old,
        idempotency_key: input.idempotency_key,
    };
    renewed(&state, &auth, id, renewal).await
}

/// `POST /certificates/:id/renew/generated`: with a new one-time key.
pub async fn renew_generated(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(input): Json<RenewGenerated>,
) -> Issued {
    let renewal = Renewal {
        ttl_secs: input.ttl_secs,
        csr_pem: None,
        revoke_old: input.revoke_old,
        idempotency_key: input.idempotency_key,
    };
    renewed(&state, &auth, id, renewal).await
}

async fn renewed(state: &AppState, auth: &AuthContext, id: Uuid, renewal: Renewal) -> Issued {
    let issued = certificates::renew(state, auth, id, renewal).await?;
    let status = if issued.idempotent_replay {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, axum::Json(issued)))
}

/// `POST /certificates/revoke`
pub async fn revoke(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<Revocation>,
) -> Answer<CertificateRevocationResult> {
    certificates::revoke(&state, &auth, input)
        .await
        .map(axum::Json)
}

/// `POST /certificates/bulk-revoke`
pub async fn bulk_revoke(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<BulkRevocation>,
) -> Answer<BulkRevocationBatch> {
    certificates::bulk_revoke(&state, &auth, input)
        .await
        .map(axum::Json)
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityQuery {
    tenant_id: Option<Uuid>,
}

/// `GET /authorities`
pub async fn authorities(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<AuthorityQuery>,
) -> Answer<Vec<Authority>> {
    let list = authorities::list(&state, &auth, query.tenant_id).await?;
    Ok(axum::Json(list.into_iter().map(Authority::from).collect()))
}

/// `GET /authorities/:id`
pub async fn authority(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Authority> {
    let authority = authorities::get(&state, &auth, id).await?;
    Ok(axum::Json(authority.into()))
}

/// `POST /tenants/:id/authority`
pub async fn begin_tenant_provisioning(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant_id): Path<Uuid>,
) -> Answer<Authority> {
    let authority = authorities::begin_tenant_provisioning(&state, &auth, tenant_id).await?;
    Ok(axum::Json(authority.into()))
}

/// `POST /tenants/:id/authority/automatic`
pub async fn provision_tenant_automatically(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant_id): Path<Uuid>,
) -> Answer<Provisioned> {
    let outcome = authorities::provision_tenant_automatically(&state, &auth, tenant_id).await?;
    Ok(axum::Json(outcome.into()))
}

/// `POST /authorities/:id/retire`
pub async fn begin_retirement(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Authority> {
    let authority = authorities::begin_retirement(&state, &auth, id).await?;
    Ok(axum::Json(authority.into()))
}

/// `POST /authorities/:id/retire/complete`
pub async fn complete_retirement(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Authority> {
    let authority = authorities::complete_retirement(&state, &auth, id).await?;
    Ok(axum::Json(authority.into()))
}

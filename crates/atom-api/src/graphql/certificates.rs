use async_graphql::{Context, InputObject, Object, Result, ID};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    certs::{certificates, lifecycle, service},
    error::AppError,
    state::AppState,
};

use crate::graphql::{
    auth::{gql_error, require_auth},
    types::parse_id,
};

#[derive(Default)]
pub struct CertificateQuery;

#[Object]
impl CertificateQuery {
    #[allow(clippy::too_many_arguments)]
    async fn certificates(
        &self,
        ctx: &Context<'_>,
        entity_id: Option<ID>,
        tenant_id: Option<ID>,
        issuer_id: Option<ID>,
        status: Option<String>,
        expires_from: Option<String>,
        expires_before: Option<String>,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<CertificateList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let query = certificates::CertificateQuery {
            entity_id: optional_id(entity_id, "entityId")?,
            tenant_id: optional_id(tenant_id, "tenantId")?,
            issuer_id: optional_id(issuer_id, "issuerId")?,
            status,
            expires_from: optional_timestamp(expires_from, "expiresFrom")?,
            expires_before: optional_timestamp(expires_before, "expiresBefore")?,
            limit,
            offset,
        };
        let page = certificates::list(state, &auth, query)
            .await
            .map_err(gql_error)?;
        Ok(CertificateList {
            items: page.items.into_iter().map(Certificate::from).collect(),
            total: page.total,
        })
    }

    async fn certificate(&self, ctx: &Context<'_>, credential_id: ID) -> Result<Certificate> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(credential_id, "credentialId")?;
        let cert = certificates::get(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(cert.into())
    }
}

fn optional_id(id: Option<ID>, field: &str) -> Result<Option<Uuid>> {
    id.map(|id| parse_id(id, field)).transpose()
}

fn optional_timestamp(value: Option<String>, field: &str) -> Result<Option<DateTime<Utc>>> {
    value
        .map(|value| {
            DateTime::parse_from_rfc3339(&value)
                .map(|value| value.with_timezone(&Utc))
                .map_err(|_| {
                    gql_error(AppError::bad_request(format!(
                        "{field} must be an RFC3339 timestamp"
                    )))
                })
        })
        .transpose()
}

#[derive(Default)]
pub struct CertificateMutation;

#[Object]
impl CertificateMutation {
    /// Managed one-time key bootstrap.
    async fn issue_generated_certificate_v2(
        &self,
        ctx: &Context<'_>,
        input: IssueGeneratedCertificateV2Input,
    ) -> Result<IssuedCertificate> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(input.entity_id, "entityId")?;
        let request = certificates::IssueGenerated {
            ttl_secs: input.ttl_secs,
        };
        let issued = certificates::issue_generated(state, &auth, entity_id, request)
            .await
            .map_err(gql_error)?;
        Ok(issued.into())
    }

    /// Managed-issuer CSR issuance.
    async fn issue_certificate_from_csr_v2(
        &self,
        ctx: &Context<'_>,
        input: IssueCertificateFromCsrV2Input,
    ) -> Result<IssuedCertificate> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(input.entity_id, "entityId")?;
        let request = certificates::IssueFromCsr {
            ttl_secs: input.ttl_secs,
            csr_pem: input.csr_pem,
            idempotency_key: input.idempotency_key,
        };
        let issued = certificates::issue_from_csr(state, &auth, entity_id, request)
            .await
            .map_err(gql_error)?;
        Ok(issued.into())
    }

    /// Exact-credential managed renewal using a subject-owned CSR.
    async fn renew_certificate_from_csr_v2(
        &self,
        ctx: &Context<'_>,
        input: RenewCertificateFromCsrV2Input,
    ) -> Result<IssuedCertificate> {
        let renewal = certificates::Renewal {
            ttl_secs: input.ttl_secs,
            csr_pem: Some(input.csr_pem),
            revoke_old: input.revoke_old.unwrap_or(false),
            idempotency_key: input.idempotency_key,
        };
        renew(ctx, input.credential_id, renewal).await
    }

    /// Exact-credential managed renewal with a new one-time private key.
    async fn renew_generated_certificate_v2(
        &self,
        ctx: &Context<'_>,
        input: RenewGeneratedCertificateV2Input,
    ) -> Result<IssuedCertificate> {
        let renewal = certificates::Renewal {
            ttl_secs: input.ttl_secs,
            csr_pem: None,
            revoke_old: input.revoke_old.unwrap_or(false),
            idempotency_key: input.idempotency_key,
        };
        renew(ctx, input.credential_id, renewal).await
    }

    /// Issuer-aware revocation by exact credential, fingerprint, or issuer and serial.
    async fn revoke_certificate_v2(
        &self,
        ctx: &Context<'_>,
        input: RevokeCertificateV2Input,
    ) -> Result<CertificateRevocation> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let request = certificates::Revocation {
            credential_id: optional_id(input.credential_id, "credentialId")?,
            fingerprint_sha256: input.fingerprint_sha256,
            issuer_id: optional_id(input.issuer_id, "issuerId")?,
            serial_number: input.serial_number,
            reason: input.reason,
        };
        let revoked = certificates::revoke(state, &auth, request)
            .await
            .map_err(gql_error)?;
        Ok(revoked.into())
    }

    async fn revoke_entity_certificates(
        &self,
        ctx: &Context<'_>,
        entity_id: ID,
        reason: Option<String>,
    ) -> Result<i64> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let request = certificates::EntityRevocation { reason };
        let revoked = certificates::revoke_entity(state, &auth, entity_id, request)
            .await
            .map_err(gql_error)?;
        Ok(revoked.count)
    }

    /// Bounded, UUID-cursor fleet revocation by exactly one generic selector.
    /// Per-item commits make repeating the previous cursor safe after a crash.
    async fn bulk_revoke_certificates(
        &self,
        ctx: &Context<'_>,
        input: BulkRevokeCertificatesInput,
    ) -> Result<BulkRevokeCertificatesPayload> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let request = certificates::BulkRevocation {
            tenant_id: optional_id(input.tenant_id, "tenantId")?,
            issuer_id: optional_id(input.issuer_id, "issuerId")?,
            principal_group_id: optional_id(input.principal_group_id, "principalGroupId")?,
            reason: input.reason,
            after_credential_id: optional_id(input.after_credential_id, "afterCredentialId")?,
            snapshot_at: optional_timestamp(input.snapshot_at, "snapshotAt")?,
            limit: input.limit,
        };
        let batch = certificates::bulk_revoke(state, &auth, request)
            .await
            .map_err(gql_error)?;
        Ok(batch.into())
    }
}

async fn renew(
    ctx: &Context<'_>,
    credential_id: ID,
    renewal: certificates::Renewal,
) -> Result<IssuedCertificate> {
    let auth = require_auth(ctx)?;
    let state = ctx.data::<AppState>()?;
    let credential_id = parse_id(credential_id, "credentialId")?;
    let issued = certificates::renew(state, &auth, credential_id, renewal)
        .await
        .map_err(gql_error)?;
    Ok(issued.into())
}

#[derive(InputObject)]
pub struct IssueCertificateInput {
    pub entity_id: ID,
    pub ttl_secs: Option<u64>,
    pub common_name: Option<String>,
    pub dns_names: Option<Vec<String>>,
    pub ip_addresses: Option<Vec<String>>,
}

#[derive(InputObject)]
pub struct IssueGeneratedCertificateV2Input {
    pub entity_id: ID,
    pub ttl_secs: Option<u64>,
}

#[derive(InputObject)]
pub struct IssueCertificateFromCsrInput {
    pub entity_id: ID,
    pub ttl_secs: Option<u64>,
    pub csr_pem: String,
}

#[derive(InputObject)]
pub struct IssueCertificateFromCsrV2Input {
    pub entity_id: ID,
    pub ttl_secs: Option<u64>,
    pub csr_pem: String,
    pub idempotency_key: String,
}

#[derive(InputObject)]
pub struct RenewCertificateInput {
    pub serial_number: String,
    pub ttl_secs: Option<u64>,
    pub revoke_old: Option<bool>,
}

#[derive(InputObject)]
pub struct RenewCertificateFromCsrV2Input {
    pub credential_id: ID,
    pub ttl_secs: Option<u64>,
    pub csr_pem: String,
    pub revoke_old: Option<bool>,
    pub idempotency_key: String,
}

#[derive(InputObject)]
pub struct RenewGeneratedCertificateV2Input {
    pub credential_id: ID,
    pub ttl_secs: Option<u64>,
    pub revoke_old: Option<bool>,
    pub idempotency_key: String,
}

#[derive(InputObject)]
pub struct RevokeCertificateInput {
    pub serial_number: String,
    pub reason: Option<String>,
}

#[derive(InputObject)]
pub struct RevokeCertificateV2Input {
    pub credential_id: Option<ID>,
    pub fingerprint_sha256: Option<String>,
    pub issuer_id: Option<ID>,
    pub serial_number: Option<String>,
    pub reason: Option<String>,
}

#[derive(InputObject)]
pub struct BulkRevokeCertificatesInput {
    pub tenant_id: Option<ID>,
    pub issuer_id: Option<ID>,
    pub principal_group_id: Option<ID>,
    pub reason: Option<String>,
    pub after_credential_id: Option<ID>,
    pub snapshot_at: Option<String>,
    pub limit: Option<i64>,
}

#[derive(async_graphql::SimpleObject)]
pub struct BulkRevokeCertificateItem {
    pub credential_id: ID,
    pub issuer_id: Option<ID>,
    pub entity_id: ID,
    pub tenant_id: Option<ID>,
    pub outcome: String,
    pub error_code: Option<String>,
}

#[derive(async_graphql::SimpleObject)]
pub struct BulkRevokeCertificatesPayload {
    pub items: Vec<BulkRevokeCertificateItem>,
    pub snapshot_at: String,
    pub next_cursor: Option<ID>,
    pub complete: bool,
}

impl From<lifecycle::BulkRevocationBatch> for BulkRevokeCertificatesPayload {
    fn from(value: lifecycle::BulkRevocationBatch) -> Self {
        Self {
            snapshot_at: value.snapshot_at.to_rfc3339(),
            items: value
                .items
                .into_iter()
                .map(|item| BulkRevokeCertificateItem {
                    credential_id: ID(item.credential_id.to_string()),
                    issuer_id: item.issuer_id.map(|id| ID(id.to_string())),
                    entity_id: ID(item.entity_id.to_string()),
                    tenant_id: item.tenant_id.map(|id| ID(id.to_string())),
                    outcome: item.outcome.to_string(),
                    error_code: item.error_code.map(str::to_string),
                })
                .collect(),
            next_cursor: value.next_cursor.map(|id| ID(id.to_string())),
            complete: value.complete,
        }
    }
}

pub struct CertificateList {
    pub items: Vec<Certificate>,
    pub total: i64,
}

pub struct CertificateRevocation {
    certificate: Certificate,
    reason: String,
    actor_entity_id: Option<Uuid>,
    revoked_at: chrono::DateTime<chrono::Utc>,
    idempotent_replay: bool,
}

impl From<service::CertificateRevocationResult> for CertificateRevocation {
    fn from(value: service::CertificateRevocationResult) -> Self {
        Self {
            certificate: value.certificate.into(),
            reason: value.reason,
            actor_entity_id: value.actor_entity_id,
            revoked_at: value.revoked_at,
            idempotent_replay: value.idempotent_replay,
        }
    }
}

#[Object]
impl CertificateRevocation {
    async fn certificate(&self) -> &Certificate {
        &self.certificate
    }

    async fn reason(&self) -> &str {
        &self.reason
    }

    async fn actor_entity_id(&self) -> Option<ID> {
        self.actor_entity_id.map(|id| ID(id.to_string()))
    }

    async fn revoked_at(&self) -> String {
        self.revoked_at.to_rfc3339()
    }

    async fn idempotent_replay(&self) -> bool {
        self.idempotent_replay
    }
}

#[Object]
impl CertificateList {
    async fn items(&self) -> &[Certificate] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

pub struct IssuedCertificate {
    pub certificate: Certificate,
    pub private_key_pem: Option<service::OneTimePrivateKey>,
    pub chain_pem: Option<String>,
    pub idempotent_replay: bool,
}

#[Object]
impl IssuedCertificate {
    async fn certificate(&self) -> &Certificate {
        &self.certificate
    }

    async fn private_key_pem(&self) -> Option<&str> {
        self.private_key_pem
            .as_ref()
            .map(service::OneTimePrivateKey::expose)
    }

    async fn chain_pem(&self) -> Option<&str> {
        self.chain_pem.as_deref()
    }

    async fn idempotent_replay(&self) -> bool {
        self.idempotent_replay
    }
}

pub struct Certificate(pub service::CertificateRecord);

#[Object]
impl Certificate {
    async fn credential_id(&self) -> ID {
        ID(self.0.credential_id.to_string())
    }

    async fn entity_id(&self) -> ID {
        ID(self.0.entity_id.to_string())
    }

    async fn issuer_id(&self) -> Option<ID> {
        self.0.issuer_id.map(|id| ID(id.to_string()))
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(|id| ID(id.to_string()))
    }

    async fn serial_number(&self) -> &str {
        &self.0.serial_number
    }

    async fn status(&self) -> &str {
        &self.0.status
    }

    async fn certificate_pem(&self) -> &str {
        &self.0.certificate_pem
    }

    async fn subject(&self) -> &serde_json::Value {
        &self.0.subject
    }

    async fn dns_names(&self) -> &[String] {
        &self.0.dns_names
    }

    async fn ip_addresses(&self) -> &[String] {
        &self.0.ip_addresses
    }

    async fn fingerprint_sha256(&self) -> &str {
        &self.0.fingerprint_sha256
    }

    async fn profile_id(&self) -> Option<ID> {
        self.0.profile_id.map(|id| ID(id.to_string()))
    }

    async fn profile_name(&self) -> Option<&str> {
        self.0.profile_name.as_deref()
    }

    async fn identity_uri(&self) -> Option<&str> {
        self.0.identity_uri.as_deref()
    }

    async fn renewed_from_credential_id(&self) -> Option<ID> {
        self.0
            .renewed_from_credential_id
            .map(|id| ID(id.to_string()))
    }

    async fn renewal_due_at(&self, ctx: &Context<'_>) -> Result<String> {
        let state = ctx.data::<AppState>()?;
        let due_at = certificates::renewal_due_at(state, &self.0)
            .await
            .map_err(gql_error)?;
        Ok(due_at.to_rfc3339())
    }

    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.map(|ts| ts.to_rfc3339())
    }

    async fn created_at(&self) -> String {
        self.0.created_at.to_rfc3339()
    }

    async fn revoked_at(&self) -> Option<String> {
        self.0.revoked_at.map(|ts| ts.to_rfc3339())
    }

    async fn revocation_reason(&self) -> Option<&str> {
        self.0.revocation_reason.as_deref()
    }
}

impl From<service::IssuedCertificate> for IssuedCertificate {
    fn from(value: service::IssuedCertificate) -> Self {
        IssuedCertificate {
            certificate: Certificate(value.certificate),
            private_key_pem: value.private_key_pem,
            chain_pem: value.chain_pem,
            idempotent_replay: value.idempotent_replay,
        }
    }
}

impl From<service::CertificateRecord> for Certificate {
    fn from(value: service::CertificateRecord) -> Self {
        Certificate(value)
    }
}

#[cfg(test)]
mod tests {
    use async_graphql::Request;

    use super::*;
    use crate::auth::AuthContext;

    #[tokio::test]
    async fn bulk_revocation_rejects_scoped_tokens_before_database_access() {
        let schema = crate::graphql::build_schema(test_state());
        let tenant_id = Uuid::new_v4();
        let response = schema
            .execute(
                Request::new(format!(
                    r#"mutation {{ bulkRevokeCertificates(input: {{ tenantId: "{tenant_id}" }}) {{ complete }} }}"#
                ))
                .data(AuthContext {
                    entity_id: Uuid::new_v4(),
                    scoped: true,
                    ..Default::default()
                }),
            )
            .await;

        assert_eq!(response.errors.len(), 1, "{:#?}", response.errors);
        assert_eq!(response.errors[0].message, "forbidden");
    }

    fn test_state() -> AppState {
        crate::state::AppState::for_tests_without_database()
    }
}

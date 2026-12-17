use async_graphql::{Context, Object, Result, ID};

use crate::{
    certs::authorities,
    graphql::{
        auth::{gql_error, require_auth},
        types::parse_id,
    },
    state::AppState,
};

use crate::certs::authority::{provisioning, AuthorityKind, AuthorityRecord};

#[derive(Default)]
pub struct AuthorityQuery;

#[Object]
impl AuthorityQuery {
    async fn pki_authority(&self, ctx: &Context<'_>, id: ID) -> Result<Authority> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let authority = authorities::get(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(authority.into())
    }

    async fn pki_authorities(
        &self,
        ctx: &Context<'_>,
        tenant_id: Option<ID>,
    ) -> Result<Vec<Authority>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = tenant_id.map(|id| parse_id(id, "tenantId")).transpose()?;
        let list = authorities::list(state, &auth, tenant_id)
            .await
            .map_err(gql_error)?;
        Ok(list.into_iter().map(Authority::from).collect())
    }
}

#[derive(Default)]
pub struct AuthorityMutation;

#[Object]
impl AuthorityMutation {
    async fn begin_tenant_authority_provisioning(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
    ) -> Result<Authority> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let authority = authorities::begin_tenant_provisioning(state, &auth, tenant_id)
            .await
            .map_err(gql_error)?;
        Ok(authority.into())
    }

    async fn provision_tenant_authority_automatically(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
    ) -> Result<AuthorityImportResult> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let outcome = authorities::provision_tenant_automatically(state, &auth, tenant_id)
            .await
            .map_err(gql_error)?;
        Ok(outcome.into())
    }

    async fn begin_authority_retirement(
        &self,
        ctx: &Context<'_>,
        authority_id: ID,
    ) -> Result<Authority> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(authority_id, "authorityId")?;
        let authority = authorities::begin_retirement(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(authority.into())
    }

    async fn complete_authority_retirement(
        &self,
        ctx: &Context<'_>,
        authority_id: ID,
    ) -> Result<Authority> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(authority_id, "authorityId")?;
        let authority = authorities::complete_retirement(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(authority.into())
    }
}

pub struct Authority(pub AuthorityRecord);

#[Object]
impl Authority {
    async fn id(&self) -> ID {
        ID(self.0.id.to_string())
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(|id| ID(id.to_string()))
    }

    async fn parent_id(&self) -> Option<ID> {
        self.0.parent_id.map(|id| ID(id.to_string()))
    }

    async fn kind(&self) -> &'static str {
        authority_kind(&self.0)
    }

    async fn version(&self) -> i32 {
        self.0.version
    }

    async fn status(&self) -> &'static str {
        authority_status(&self.0)
    }

    async fn issuance_enabled(&self) -> bool {
        self.0.issuance_enabled
    }

    async fn subject(&self) -> &str {
        &self.0.subject
    }

    async fn serial_number(&self) -> Option<&str> {
        self.0.serial_number.as_deref()
    }

    async fn fingerprint_sha256(&self) -> Option<&str> {
        self.0.fingerprint_sha256.as_deref()
    }

    async fn subject_key_id(&self) -> Option<&str> {
        self.0.subject_key_id.as_deref()
    }

    async fn authority_key_id(&self) -> Option<&str> {
        self.0.authority_key_id.as_deref()
    }

    async fn certificate_pem(&self) -> Option<&str> {
        self.0.certificate_pem.as_deref()
    }

    async fn chain_pem(&self) -> Option<&str> {
        self.0.chain_pem.as_deref()
    }

    async fn csr_pem(&self) -> Option<&str> {
        self.0.csr_pem.as_deref()
    }

    async fn key_backend(&self) -> &'static str {
        key_backend(&self.0)
    }

    async fn provisioning_mode(&self) -> &str {
        &self.0.provisioning_mode
    }

    async fn failure_reason(&self) -> Option<&str> {
        self.0.failure_reason.as_deref()
    }

    async fn not_before(&self) -> Option<String> {
        self.0.not_before.map(|value| value.to_rfc3339())
    }

    async fn not_after(&self) -> Option<String> {
        self.0.not_after.map(|value| value.to_rfc3339())
    }

    async fn created_at(&self) -> String {
        self.0.created_at.to_rfc3339()
    }

    async fn activated_at(&self) -> Option<String> {
        self.0.activated_at.map(|value| value.to_rfc3339())
    }

    async fn retiring_at(&self) -> Option<String> {
        self.0.retiring_at.map(|value| value.to_rfc3339())
    }

    async fn retired_at(&self) -> Option<String> {
        self.0.retired_at.map(|value| value.to_rfc3339())
    }

    async fn updated_at(&self) -> String {
        self.0.updated_at.to_rfc3339()
    }

    async fn ocsp_url(&self) -> Option<&str> {
        self.0.ocsp_url.as_deref()
    }

    async fn ca_issuers_url(&self) -> Option<&str> {
        self.0.ca_issuers_url.as_deref()
    }

    async fn crl_distribution_point_url(&self) -> Option<&str> {
        self.0.crl_distribution_point_url.as_deref()
    }
}

impl From<AuthorityRecord> for Authority {
    fn from(value: AuthorityRecord) -> Self {
        Self(value)
    }
}

pub struct AuthorityImportResult {
    authority: Authority,
    validation_error: Option<String>,
    replaced_authority_ids: Vec<ID>,
}

#[Object]
impl AuthorityImportResult {
    async fn authority(&self) -> &Authority {
        &self.authority
    }

    async fn succeeded(&self) -> bool {
        self.validation_error.is_none()
    }

    async fn validation_error(&self) -> Option<&str> {
        self.validation_error.as_deref()
    }

    async fn replaced_authority_ids(&self) -> &[ID] {
        &self.replaced_authority_ids
    }
}

impl From<provisioning::AuthorityImportOutcome> for AuthorityImportResult {
    fn from(value: provisioning::AuthorityImportOutcome) -> Self {
        Self {
            authority: value.authority.into(),
            validation_error: value.validation_error,
            replaced_authority_ids: value
                .replaced_authorities
                .into_iter()
                .map(|id| ID(id.to_string()))
                .collect(),
        }
    }
}

fn authority_kind(authority: &AuthorityRecord) -> &'static str {
    match authority.kind {
        AuthorityKind::Root => "root",
        AuthorityKind::PlatformIntermediate => "platform_intermediate",
        AuthorityKind::PlatformLeafIssuer => "platform_leaf_issuer",
        AuthorityKind::TenantIntermediate => "tenant_intermediate",
    }
}

fn authority_status(authority: &AuthorityRecord) -> &'static str {
    use crate::certs::authority::AuthorityStatus;
    match authority.status {
        AuthorityStatus::Provisioning => "provisioning",
        AuthorityStatus::PendingSignature => "pending_signature",
        AuthorityStatus::Active => "active",
        AuthorityStatus::Retiring => "retiring",
        AuthorityStatus::Retired => "retired",
        AuthorityStatus::Revoked => "revoked",
        AuthorityStatus::Expired => "expired",
        AuthorityStatus::Failed => "failed",
    }
}

fn key_backend(authority: &AuthorityRecord) -> &'static str {
    use crate::certs::authority::AuthorityKeyBackend;
    match authority.key_backend {
        AuthorityKeyBackend::PublicOnly => "public_only",
        AuthorityKeyBackend::EncryptedDatabase => "encrypted_database",
        AuthorityKeyBackend::Pkcs11 => "pkcs11",
        AuthorityKeyBackend::Kms => "kms",
    }
}

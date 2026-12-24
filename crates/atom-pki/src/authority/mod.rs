use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod http;
pub mod key_provider;
pub mod provisioning;
pub mod repo;

/// Position of a CA in Atom's managed trust hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AuthorityKind {
    /// Trust anchor. Production root private keys remain offline, so an Atom row
    /// normally uses [`AuthorityKeyBackend::PublicOnly`].
    Root,
    /// Optional online CA used to automate tenant-intermediate provisioning.
    PlatformIntermediate,
    /// Global CA that signs leaf credentials for entities without a tenant.
    PlatformLeafIssuer,
    /// Tenant-scoped CA that signs leaf credentials for one tenant only.
    TenantIntermediate,
}

impl AuthorityKind {
    pub fn can_issue_leaf_credentials(self) -> bool {
        matches!(self, Self::PlatformLeafIssuer | Self::TenantIntermediate)
    }
}

/// Lifecycle state of a CA version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AuthorityStatus {
    Provisioning,
    PendingSignature,
    Active,
    Retiring,
    Retired,
    Revoked,
    Expired,
    Failed,
}

/// Where the private signing key is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AuthorityKeyBackend {
    /// Certificate metadata only; no signing key is available to Atom.
    PublicOnly,
    /// Envelope-encrypted CA key material stored in Postgres.
    EncryptedDatabase,
    /// PKCS#11 object reference in an HSM or software token.
    Pkcs11,
    /// Cloud or remote KMS signing-key reference.
    Kms,
}

impl AuthorityKeyBackend {
    pub fn can_sign(self) -> bool {
        !matches!(self, Self::PublicOnly)
    }
}

/// Persisted CA metadata. Private-key columns are intentionally represented as
/// opaque encrypted bytes; plaintext key material must never enter this model.
#[derive(Clone, sqlx::FromRow)]
pub struct AuthorityRecord {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub parent_id: Option<Uuid>,
    pub kind: AuthorityKind,
    pub version: i32,
    pub status: AuthorityStatus,
    pub issuance_enabled: bool,
    pub subject: String,
    pub serial_number: Option<String>,
    pub fingerprint_sha256: Option<String>,
    pub subject_key_id: Option<String>,
    pub authority_key_id: Option<String>,
    pub certificate_pem: Option<String>,
    pub chain_pem: Option<String>,
    pub not_before: Option<DateTime<Utc>>,
    pub not_after: Option<DateTime<Utc>>,
    pub key_backend: AuthorityKeyBackend,
    pub key_reference: Option<String>,
    pub encrypted_private_key: Option<Vec<u8>>,
    pub private_key_nonce: Option<Vec<u8>>,
    pub wrapped_dek: Option<Vec<u8>>,
    pub wrapped_dek_nonce: Option<Vec<u8>>,
    pub key_encryption_key_id: Option<String>,
    pub encryption_algorithm: Option<String>,
    pub provisioning_mode: String,
    pub csr_pem: Option<String>,
    pub failure_reason: Option<String>,
    pub ocsp_url: Option<String>,
    pub ca_issuers_url: Option<String>,
    pub crl_distribution_point_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub activated_at: Option<DateTime<Utc>>,
    pub retiring_at: Option<DateTime<Utc>>,
    pub retired_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for AuthorityRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthorityRecord")
            .field("id", &self.id)
            .field("tenant_id", &self.tenant_id)
            .field("parent_id", &self.parent_id)
            .field("kind", &self.kind)
            .field("version", &self.version)
            .field("status", &self.status)
            .field("issuance_enabled", &self.issuance_enabled)
            .field("subject", &self.subject)
            .field("serial_number", &self.serial_number)
            .field("fingerprint_sha256", &self.fingerprint_sha256)
            .field("subject_key_id", &self.subject_key_id)
            .field("authority_key_id", &self.authority_key_id)
            .field("certificate_present", &self.certificate_pem.is_some())
            .field("chain_present", &self.chain_pem.is_some())
            .field("not_before", &self.not_before)
            .field("not_after", &self.not_after)
            .field("key_backend", &self.key_backend)
            .field("provisioning_mode", &self.provisioning_mode)
            .field("csr_present", &self.csr_pem.is_some())
            .field("failure_reason", &self.failure_reason)
            .field("ocsp_url", &self.ocsp_url)
            .field("ca_issuers_url", &self.ca_issuers_url)
            .field(
                "crl_distribution_point_url",
                &self.crl_distribution_point_url,
            )
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("activated_at", &self.activated_at)
            .field("retiring_at", &self.retiring_at)
            .field("retired_at", &self.retired_at)
            .field("key_material", &"[REDACTED]")
            .finish()
    }
}

impl AuthorityRecord {
    /// Whether this CA is currently eligible for new leaf issuance.
    pub fn can_issue_leaves_at(&self, now: DateTime<Utc>) -> bool {
        self.kind.can_issue_leaf_credentials()
            && self.status == AuthorityStatus::Active
            && self.issuance_enabled
            && self.key_backend.can_sign()
            && self.not_before.is_some_and(|not_before| not_before <= now)
            && self.not_after.is_some_and(|not_after| now < not_after)
    }
}

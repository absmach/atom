//! Certificate-authority operations, for every API: each asks its callout,
//! checks the caller, makes the change with its event, and records a failure.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::{require_capability, AuthContext, Scope},
    authority::{
        provisioning, repo, AuthorityKeyBackend, AuthorityKind, AuthorityRecord, AuthorityStatus,
    },
    db::DbTransaction,
    error::{db_err, AppError},
    models::enums::AuditOutcome,
    state::AppState,
};
use atom_domain::operation::{audited, callout};

/// What may be shown of an authority: never its key.
#[derive(Debug, Serialize)]
pub struct Authority {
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
    pub csr_pem: Option<String>,
    pub key_backend: AuthorityKeyBackend,
    pub provisioning_mode: String,
    pub failure_reason: Option<String>,
    pub not_before: Option<DateTime<Utc>>,
    pub not_after: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub activated_at: Option<DateTime<Utc>>,
    pub retiring_at: Option<DateTime<Utc>>,
    pub retired_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub ocsp_url: Option<String>,
    pub ca_issuers_url: Option<String>,
    pub crl_distribution_point_url: Option<String>,
}

impl From<AuthorityRecord> for Authority {
    fn from(a: AuthorityRecord) -> Self {
        Self {
            id: a.id,
            tenant_id: a.tenant_id,
            parent_id: a.parent_id,
            kind: a.kind,
            version: a.version,
            status: a.status,
            issuance_enabled: a.issuance_enabled,
            subject: a.subject,
            serial_number: a.serial_number,
            fingerprint_sha256: a.fingerprint_sha256,
            subject_key_id: a.subject_key_id,
            authority_key_id: a.authority_key_id,
            certificate_pem: a.certificate_pem,
            chain_pem: a.chain_pem,
            csr_pem: a.csr_pem,
            key_backend: a.key_backend,
            provisioning_mode: a.provisioning_mode,
            failure_reason: a.failure_reason,
            not_before: a.not_before,
            not_after: a.not_after,
            created_at: a.created_at,
            activated_at: a.activated_at,
            retiring_at: a.retiring_at,
            retired_at: a.retired_at,
            updated_at: a.updated_at,
            ocsp_url: a.ocsp_url,
            ca_issuers_url: a.ca_issuers_url,
            crl_distribution_point_url: a.crl_distribution_point_url,
        }
    }
}

/// A tenant authority provisioned by the platform's online CA.
#[derive(Debug, Serialize)]
pub struct Provisioned {
    pub authority: Authority,
    pub succeeded: bool,
    pub validation_error: Option<String>,
    pub replaced_authority_ids: Vec<Uuid>,
}

impl From<provisioning::AuthorityImportOutcome> for Provisioned {
    fn from(outcome: provisioning::AuthorityImportOutcome) -> Self {
        Self {
            succeeded: outcome.succeeded(),
            authority: outcome.authority.into(),
            validation_error: outcome.validation_error,
            replaced_authority_ids: outcome.replaced_authorities,
        }
    }
}

/// The platform's authorities, or one tenant's.
fn scope_of(tenant_id: Option<Uuid>) -> Scope {
    tenant_id.map_or(Scope::Platform, Scope::Tenant)
}

/// Fails unless the caller provisions authorities in `scope`. Changes take an
/// unscoped caller.
async fn require_provisioning(
    state: &AppState,
    auth: &AuthContext,
    scope: Scope,
    change: bool,
) -> Result<(), AppError> {
    if change {
        auth.reject_scoped_credential_management()?;
    }
    require_capability(state.pool(), auth, "pki.provision", scope).await
}

/// One authority.
pub async fn get(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    callout(state, auth, "pkiAuthority", || json!({ "id": id })).await?;
    let authority = repo::authority_by_id(state.pool(), id).await?;
    require_provisioning(state, auth, scope_of(authority.tenant_id), false).await?;
    Ok(authority)
}

/// The platform's authorities, or a tenant's.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<Vec<AuthorityRecord>, AppError> {
    let args = || match tenant_id {
        Some(tenant_id) => json!({ "tenantId": tenant_id }),
        None => json!({}),
    };
    callout(state, auth, "pkiAuthorities", args).await?;
    require_provisioning(state, auth, scope_of(tenant_id), false).await?;
    repo::list_authorities(state.pool(), tenant_id).await
}

/// Start a tenant's own authority: its key and CSR, for a parent CA to sign.
pub async fn begin_tenant_provisioning(
    state: &AppState,
    auth: &AuthContext,
    tenant_id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    let args = || json!({ "tenantId": tenant_id });
    callout(state, auth, "beginTenantAuthorityProvisioning", args).await?;
    let event = "pki.authority.provisioning_started";
    let result = async {
        require_provisioning(state, auth, Scope::Tenant(tenant_id), true).await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let keys = &state.config.pki_ca_keys;
        let mut outcome =
            provisioning::begin_tenant_authority_mutation_in_tx(&mut tx, keys, tenant_id).await?;
        let details = lifecycle_details(&outcome.value);
        let replay = "pki.authority.provisioning_replayed";
        let change = (event, replay, outcome.changed);
        commit(state, tx, auth, &outcome.value, change, details).await?;
        outcome.commit_generated_key();
        Ok(outcome.value)
    }
    .await;
    let details = json!({ "transport": "api", "kind": "tenant_intermediate" });
    audited(
        state,
        on_authority(auth, Some(tenant_id), None, event),
        details,
        result,
    )
    .await
}

/// Provision a tenant's authority with the platform's online CA, at once.
pub async fn provision_tenant_automatically(
    state: &AppState,
    auth: &AuthContext,
    tenant_id: Uuid,
) -> Result<provisioning::AuthorityImportOutcome, AppError> {
    let args = || json!({ "tenantId": tenant_id });
    callout(state, auth, "provisionTenantAuthorityAutomatically", args).await?;
    let event = "pki.authority.provisioned_automatically";
    let result = async {
        require_provisioning(state, auth, Scope::Tenant(tenant_id), true).await?;
        require_capability(
            state.pool(),
            auth,
            "pki.provision_automated",
            Scope::Platform,
        )
        .await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let keys = &state.config.pki_ca_keys;
        let mut mutation =
            provisioning::provision_tenant_automatically_mutation_in_tx(&mut tx, keys, tenant_id)
                .await?;
        let outcome = &mutation.value;
        let details = json!({
            "kind": kind_name(outcome.authority.kind),
            "version": outcome.authority.version,
            "replaced_authorities": outcome.replaced_authorities.clone(),
        });
        let replay = "pki.authority.automated_provisioning_replayed";
        let change = (event, replay, mutation.changed);
        commit(state, tx, auth, &outcome.authority, change, details).await?;
        mutation.commit_generated_key();
        Ok(mutation.value)
    }
    .await;
    let details = json!({ "transport": "api" });
    audited(
        state,
        on_authority(auth, Some(tenant_id), None, event),
        details,
        result,
    )
    .await
}

/// Start retiring an authority: it issues no more, and its certificates stay
/// valid until they expire.
pub async fn begin_retirement(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    let args = || json!({ "authorityId": id });
    callout(state, auth, "beginAuthorityRetirement", args).await?;
    retire(state, auth, id, false).await
}

/// Finish retiring an authority.
pub async fn complete_retirement(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<AuthorityRecord, AppError> {
    let args = || json!({ "authorityId": id });
    callout(state, auth, "completeAuthorityRetirement", args).await?;
    retire(state, auth, id, true).await
}

async fn retire(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    complete: bool,
) -> Result<AuthorityRecord, AppError> {
    let (event, replay) = if complete {
        (
            "pki.authority.retired",
            "pki.authority.retirement_completion_replayed",
        )
    } else {
        (
            "pki.authority.retiring",
            "pki.authority.retirement_start_replayed",
        )
    };
    let mut meta = on_authority(auth, auth.tenant_id, Some(id), event);
    let result = async {
        let existing = repo::authority_by_id(state.pool(), id).await?;
        meta.tenant_id = existing.tenant_id;
        require_provisioning(state, auth, scope_of(existing.tenant_id), true).await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let mut outcome = if complete {
            provisioning::complete_retirement_mutation_in_tx(&mut tx, id).await?
        } else {
            provisioning::begin_retirement_mutation_in_tx(&mut tx, id).await?
        };
        let details = lifecycle_details(&outcome.value);
        let change = (event, replay, outcome.changed);
        commit(state, tx, auth, &outcome.value, change, details).await?;
        outcome.commit_generated_key();
        Ok(outcome.value)
    }
    .await;
    audited(state, meta, json!({ "transport": "api" }), result).await
}

fn on_authority<'a>(
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
    id: Option<Uuid>,
    event: &'a str,
) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id,
        target_kind: "pki_authority",
        target_id: id,
        event,
    }
}

/// Commit the change with its event; a replay that changed nothing commits
/// without one, and is recorded after.
async fn commit(
    state: &AppState,
    tx: DbTransaction<'_>,
    auth: &AuthContext,
    authority: &AuthorityRecord,
    (event, replay_event, changed): (&'static str, &'static str, bool),
    mut details: Value,
) -> Result<(), AppError> {
    let record = |event, details| AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: authority.tenant_id,
        target_kind: Some("pki_authority"),
        target_id: Some(authority.id),
        event,
        outcome: AuditOutcome::Allow,
        details,
    };
    if changed {
        let events = state.config.events.enabled();
        return audit::commit_with_audit(state.pool(), tx, events, &record(event, details)).await;
    }
    tx.commit().await.map_err(db_err)?;
    if let Value::Object(object) = &mut details {
        object.insert("replay".to_string(), Value::Bool(true));
    }
    audit::write(state.pool(), false, record(replay_event, details)).await;
    Ok(())
}

fn lifecycle_details(authority: &AuthorityRecord) -> Value {
    json!({
        "kind": kind_name(authority.kind),
        "version": authority.version,
        "status": authority.status,
        "provisioning_mode": authority.provisioning_mode,
    })
}

fn kind_name(kind: AuthorityKind) -> &'static str {
    match kind {
        AuthorityKind::Root => "root",
        AuthorityKind::PlatformIntermediate => "platform_intermediate",
        AuthorityKind::PlatformLeafIssuer => "platform_leaf_issuer",
        AuthorityKind::TenantIntermediate => "tenant_intermediate",
    }
}

//! Certificate operations, for every API: each asks its callout, checks the
//! caller, makes the change with its event, and records a failure.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::{has_capability_in_scope, require_any_capability, scope_for_tenant, AuthContext, Scope},
    db::DbTransaction,
    error::{db_err, AppError},
    identity::credentials::require_management,
    lifecycle::{self, BulkRevocationBatch, BulkRevocationSelector},
    models::enums::AuditOutcome,
    service::{
        self, CertificateRecord, CertificateRevocationResult, CertificateRevocationSelector,
        IssuedCertificate, RenewalKeySource,
    },
    state::AppState,
};
use atom_domain::{
    authz::proton,
    operation::{audited, callout},
};

/// Which certificates to list.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertificateQuery {
    pub entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub issuer_id: Option<Uuid>,
    pub status: Option<String>,
    pub expires_from: Option<DateTime<Utc>>,
    pub expires_before: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// A page of certificates, and how many there are.
#[derive(Serialize)]
pub struct CertificatePage {
    pub items: Vec<CertificateRecord>,
    pub total: i64,
}

/// A certificate with a one-time private key the issuer generates.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueGenerated {
    pub ttl_secs: Option<u64>,
}

/// A certificate for the subject's own key, from its CSR. The same
/// `idempotency_key` answers the same certificate again.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueFromCsr {
    pub ttl_secs: Option<u64>,
    pub csr_pem: String,
    pub idempotency_key: String,
}

/// A renewal: from the subject's CSR, or with a new one-time key when there is
/// none.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renewal {
    pub ttl_secs: Option<u64>,
    pub csr_pem: Option<String>,
    #[serde(default)]
    pub revoke_old: bool,
    pub idempotency_key: String,
}

/// The certificate to revoke: by credential, by fingerprint, or by issuer and
/// serial number; exactly one.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revocation {
    pub credential_id: Option<Uuid>,
    pub fingerprint_sha256: Option<String>,
    pub issuer_id: Option<Uuid>,
    pub serial_number: Option<String>,
    pub reason: Option<String>,
}

/// Why an entity's certificates are revoked.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityRevocation {
    pub reason: Option<String>,
}

/// How many certificates were revoked.
#[derive(Serialize)]
pub struct Revoked {
    pub count: i64,
}

/// One batch of a fleet revocation, by exactly one of tenant, issuer and
/// principal group. Repeating the cursor after a crash is safe.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkRevocation {
    pub tenant_id: Option<Uuid>,
    pub issuer_id: Option<Uuid>,
    pub principal_group_id: Option<Uuid>,
    pub reason: Option<String>,
    pub after_credential_id: Option<Uuid>,
    pub snapshot_at: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
}

fn without_nulls(mut value: Value) -> Value {
    if let Some(map) = value.as_object_mut() {
        map.retain(|_, value| !value.is_null());
    }
    value
}

/// The certificates the caller may read: of one entity, of a tenant, or all
/// of them for who reads the platform.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    query: CertificateQuery,
) -> Result<CertificatePage, AppError> {
    callout(state, auth, "certificates", || {
        without_nulls(json!({
            "entityId": query.entity_id,
            "tenantId": query.tenant_id,
            "issuerId": query.issuer_id,
            "status": query.status,
            "expiresFrom": query.expires_from,
            "expiresBefore": query.expires_before,
            "limit": query.limit,
            "offset": query.offset,
        }))
    })
    .await?;
    let tenant_id = match query.entity_id {
        Some(entity_id) => {
            require_entity_read(state, auth, entity_id).await?;
            query.tenant_id
        }
        None => list_tenant(state, auth, query.tenant_id).await?,
    };
    let filter = service::CertificateListFilter {
        entity_id: query.entity_id,
        tenant_id,
        issuer_id: query.issuer_id,
        status: query.status,
        expires_from: query.expires_from,
        expires_before: query.expires_before,
        limit: query.limit.unwrap_or(20),
        offset: query.offset.unwrap_or(0),
    };
    let page = service::list_certificates_filtered(state.pool(), filter).await?;
    Ok(CertificatePage {
        items: page.items,
        total: page.total,
    })
}

/// One certificate, if the caller may read it.
pub async fn get(
    state: &AppState,
    auth: &AuthContext,
    credential_id: Uuid,
) -> Result<CertificateRecord, AppError> {
    let args = || json!({ "credentialId": credential_id });
    callout(state, auth, "certificate", args).await?;
    let cert = service::certificate_by_id(state.pool(), credential_id).await?;
    if !holds(state, auth, "read", credential_id).await? {
        require_entity_read(state, auth, cert.entity_id).await?;
    }
    Ok(cert)
}

/// When a certificate is due for renewal, worked out when it does not say.
pub async fn renewal_due_at(
    state: &AppState,
    cert: &CertificateRecord,
) -> Result<DateTime<Utc>, AppError> {
    match cert.renewal_due_at {
        Some(due) => Ok(due),
        None => service::certificate_renewal_due_at(state.pool(), cert.credential_id).await,
    }
}

/// Issue a certificate with a one-time private key, shown once.
pub async fn issue_generated(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    input: IssueGenerated,
) -> Result<IssuedCertificate, AppError> {
    callout(state, auth, "issueGeneratedCertificateV2", || {
        json!({ "input": without_nulls(json!({ "entityId": entity_id, "ttlSecs": input.ttl_secs })) })
    })
    .await?;
    let details =
        json!({ "csr": false, "generated_key": true, "managed": true, "transport": "api" });
    let mut meta = on_entity(auth, entity_id, "certificate.issue");
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        meta.tenant_id = tenant_id;
        let mut tx = state.begin().await.map_err(db_err)?;
        let request = service::IssueGeneratedCertificateV2 {
            entity_id,
            ttl_secs: input.ttl_secs,
        };
        let issued = service::issue_generated_certificate_v2_in_tx(
            &mut tx,
            &state.config,
            tenant_id,
            request,
        )
        .await;
        let (issued, tx) = rolled_back(tx, issued).await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "certificate.issue",
            outcome: AuditOutcome::Allow,
            details: json!({
                "credential_id": issued.certificate.credential_id,
                "serial_number": issued.certificate.serial_number,
                "issuer_id": issued.certificate.issuer_id,
                "profile_id": issued.certificate.profile_id,
                "csr": false,
                "generated_key": true,
                "managed": true,
            }),
        };
        commit_or_replay(state, tx, false, "issuance", record).await?;
        Ok(issued)
    }
    .await;
    audited(state, meta, details, result).await
}

/// Issue a certificate for the subject's own key, from its CSR.
pub async fn issue_from_csr(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    input: IssueFromCsr,
) -> Result<IssuedCertificate, AppError> {
    callout(state, auth, "issueCertificateFromCsrV2", || {
        json!({ "input": without_nulls(json!({
            "entityId": entity_id,
            "ttlSecs": input.ttl_secs,
            "csrPem": input.csr_pem,
            "idempotencyKey": input.idempotency_key,
        })) })
    })
    .await?;
    let details = json!({ "csr": true, "managed": true, "transport": "api" });
    let mut meta = on_entity(auth, entity_id, "certificate.issue");
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        meta.tenant_id = tenant_id;
        let mut tx = state.begin().await.map_err(db_err)?;
        let request = service::IssueCertificateFromCsrV2 {
            entity_id,
            ttl_secs: input.ttl_secs,
            csr_pem: input.csr_pem,
            idempotency_key: input.idempotency_key,
        };
        let issued = service::issue_certificate_from_csr_v2_in_tx(
            &mut tx,
            &state.config,
            tenant_id,
            request,
        )
        .await;
        let (issued, tx) = rolled_back(tx, issued).await?;
        let replay = issued.idempotent_replay;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: if replay {
                "certificate.issue_replayed"
            } else {
                "certificate.issue"
            },
            outcome: AuditOutcome::Allow,
            details: json!({
                "credential_id": issued.certificate.credential_id,
                "serial_number": issued.certificate.serial_number,
                "issuer_id": issued.certificate.issuer_id,
                "profile_id": issued.certificate.profile_id,
                "csr": true,
                "managed": true,
                "replay": replay,
            }),
        };
        commit_or_replay(state, tx, replay, "issuance", record).await?;
        Ok(issued)
    }
    .await;
    audited(state, meta, details, result).await
}

/// Renew a certificate: a new one for the same subject, from its CSR or with a
/// new one-time key; the old one is revoked when asked.
pub async fn renew(
    state: &AppState,
    auth: &AuthContext,
    credential_id: Uuid,
    input: Renewal,
) -> Result<IssuedCertificate, AppError> {
    let (name, key_source) = match input.csr_pem {
        Some(csr_pem) => ("renewCertificateFromCsrV2", RenewalKeySource::Csr(csr_pem)),
        None => ("renewGeneratedCertificateV2", RenewalKeySource::Generated),
    };
    callout(state, auth, name, || {
        let csr_pem = match &key_source {
            RenewalKeySource::Csr(csr_pem) => Some(csr_pem.clone()),
            RenewalKeySource::Generated => None,
        };
        json!({ "input": without_nulls(json!({
            "credentialId": credential_id,
            "ttlSecs": input.ttl_secs,
            "csrPem": csr_pem,
            "revokeOld": input.revoke_old,
            "idempotencyKey": input.idempotency_key,
        })) })
    })
    .await?;
    let key_mode = key_source.mode();
    let revoke_old = input.revoke_old;
    let details = json!({
        "key_mode": key_mode,
        "revoke_old": revoke_old,
        "managed": true,
        "transport": "api",
    });
    let mut meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "credential",
        target_id: Some(credential_id),
        event: "certificate.renew",
    };
    let result = async {
        let old = service::certificate_by_id(state.pool(), credential_id).await?;
        meta.tenant_id = old.tenant_id;
        require_certificate_action(state, auth, &old, "rotate").await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let authorization = service::CertificateRenewalAuthorization::Operator {
            actor_entity_id: Some(auth.entity_id),
            expected_entity_id: old.entity_id,
            expected_tenant_id: old.tenant_id,
        };
        let request = service::RenewCertificateV2 {
            credential_id,
            ttl_secs: input.ttl_secs,
            key_source,
            revoke_old,
            idempotency_key: input.idempotency_key,
        };
        let issued =
            service::renew_certificate_v2_in_tx(&mut tx, &state.config, authorization, request)
                .await;
        let (issued, tx) = rolled_back(tx, issued).await?;
        let replay = issued.idempotent_replay;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: old.tenant_id,
            target_kind: Some("credential"),
            target_id: Some(old.credential_id),
            event: if replay {
                "certificate.renew_replayed"
            } else {
                "certificate.renew"
            },
            outcome: AuditOutcome::Allow,
            details: json!({
                "old_credential_id": old.credential_id,
                "new_credential_id": issued.certificate.credential_id,
                "old_serial_number": old.serial_number,
                "new_serial_number": issued.certificate.serial_number,
                "old_issuer_id": old.issuer_id,
                "new_issuer_id": issued.certificate.issuer_id,
                "profile_id": issued.certificate.profile_id,
                "key_mode": key_mode,
                "revoke_old": revoke_old,
                "replay": replay,
                "managed": true,
            }),
        };
        commit_or_replay(state, tx, replay, "renewal", record).await?;
        Ok(issued)
    }
    .await;
    audited(state, meta, details, result).await
}

/// Revoke one certificate, chosen by exactly one selector.
pub async fn revoke(
    state: &AppState,
    auth: &AuthContext,
    input: Revocation,
) -> Result<CertificateRevocationResult, AppError> {
    callout(state, auth, "revokeCertificateV2", || {
        json!({ "input": without_nulls(json!({
            "credentialId": input.credential_id,
            "fingerprintSha256": input.fingerprint_sha256,
            "issuerId": input.issuer_id,
            "serialNumber": input.serial_number,
            "reason": input.reason,
        })) })
    })
    .await?;
    let selector = match (
        input.credential_id,
        input.fingerprint_sha256,
        input.issuer_id,
        input.serial_number,
    ) {
        (Some(id), None, None, None) => CertificateRevocationSelector::CredentialId(id),
        (None, Some(fingerprint), None, None) => {
            CertificateRevocationSelector::FingerprintSha256(fingerprint)
        }
        (None, None, Some(issuer_id), Some(serial_number)) => {
            CertificateRevocationSelector::IssuerSerial {
                issuer_id,
                serial_number,
            }
        }
        _ => {
            return Err(AppError::bad_request(
                "provide exactly one selector: credentialId, fingerprintSha256, or issuerId with serialNumber",
            ))
        }
    };
    let selector_kind = selector.kind();
    let mut meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "credential",
        target_id: None,
        event: "certificate.revoke",
    };
    let details = json!({ "selector": selector_kind, "transport": "api" });
    let result = async {
        let cert = service::certificate_by_revocation_selector(state.pool(), &selector).await?;
        (meta.tenant_id, meta.target_id) = (cert.tenant_id, Some(cert.credential_id));
        require_certificate_action(state, auth, &cert, "revoke").await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let request = service::RevokeCertificateV2 {
            selector,
            reason: input.reason,
            actor_entity_id: Some(auth.entity_id),
            expected_entity_id: cert.entity_id,
            expected_tenant_id: cert.tenant_id,
        };
        let revoked = service::revoke_certificate_v2_in_tx(&mut tx, request).await;
        let (revoked, tx) = rolled_back(tx, revoked).await?;
        let replay = revoked.idempotent_replay;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: revoked.certificate.tenant_id,
            target_kind: Some("credential"),
            target_id: Some(revoked.certificate.credential_id),
            event: if replay {
                "certificate.revoke_replayed"
            } else {
                "certificate.revoke"
            },
            outcome: AuditOutcome::Allow,
            details: json!({
                "credential_id": revoked.certificate.credential_id,
                "entity_id": revoked.certificate.entity_id,
                "issuer_id": revoked.certificate.issuer_id,
                "issuer_fingerprint_sha256": revoked.issuer_fingerprint_sha256,
                "serial_number": revoked.certificate.serial_number,
                "reason": revoked.reason,
                "revoked_at": revoked.revoked_at,
                "selector": selector_kind,
                "idempotent_replay": replay,
            }),
        };
        commit_or_replay(state, tx, replay, "revocation", record).await?;
        Ok(revoked)
    }
    .await;
    audited(state, meta, details, result).await
}

/// Revoke every active certificate of an entity; how many there were.
pub async fn revoke_entity(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    input: EntityRevocation,
) -> Result<Revoked, AppError> {
    callout(state, auth, "revokeEntityCertificates", || {
        without_nulls(json!({ "entityId": entity_id, "reason": input.reason }))
    })
    .await?;
    let details = json!({ "transport": "api" });
    let mut meta = on_entity(auth, entity_id, "certificate.revoke_entity");
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        meta.tenant_id = tenant_id;
        let mut tx = state.begin().await.map_err(db_err)?;
        let actor = Some(auth.entity_id);
        let revoked =
            service::revoke_entity_certificates_v2_in_tx(&mut tx, entity_id, input.reason, actor)
                .await;
        let (revoked, tx) = rolled_back(tx, revoked).await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "certificate.revoke_entity",
            outcome: AuditOutcome::Allow,
            details: json!({
                "count": revoked.count,
                "credential_ids": revoked.credential_ids,
                "issuer_ids": revoked.issuer_ids,
                "reason": revoked.reason,
            }),
        };
        commit_or_replay(state, tx, false, "revocation", record).await?;
        Ok(Revoked {
            count: revoked.count as i64,
        })
    }
    .await;
    audited(state, meta, details, result).await
}

/// Revoke one batch of a fleet's certificates. Each item is committed and
/// recorded on its own.
pub async fn bulk_revoke(
    state: &AppState,
    auth: &AuthContext,
    input: BulkRevocation,
) -> Result<BulkRevocationBatch, AppError> {
    callout(state, auth, "bulkRevokeCertificates", || {
        json!({ "input": without_nulls(json!({
            "tenantId": input.tenant_id,
            "issuerId": input.issuer_id,
            "principalGroupId": input.principal_group_id,
            "reason": input.reason,
            "afterCredentialId": input.after_credential_id,
            "snapshotAt": input.snapshot_at,
            "limit": input.limit,
        })) })
    })
    .await?;
    auth.reject_scoped_credential_management()?;
    let selector = match (input.tenant_id, input.issuer_id, input.principal_group_id) {
        (Some(id), None, None) => BulkRevocationSelector::Tenant(id),
        (None, Some(id), None) => BulkRevocationSelector::Issuer(id),
        (None, None, Some(id)) => BulkRevocationSelector::PrincipalGroup(id),
        _ => {
            return Err(AppError::bad_request(
                "provide exactly one selector: tenantId, issuerId, or principalGroupId",
            ))
        }
    };
    let tenant = lifecycle::selector_tenant_id(state.pool(), selector).await?;
    let scope = scope_for_tenant(tenant);
    require_any_capability(state.pool(), auth, &[("revoke", scope), ("manage", scope)]).await?;
    lifecycle::bulk_revoke(
        state,
        selector,
        auth.entity_id,
        input.reason,
        input.after_credential_id,
        input.snapshot_at,
        input.limit.unwrap_or(100),
    )
    .await
}

fn on_entity<'a>(auth: &AuthContext, entity_id: Uuid, event: &'a str) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "entity",
        target_id: Some(entity_id),
        event,
    }
}

/// Whether the caller holds `action`, or `manage`, on the certificate itself.
async fn holds(
    state: &AppState,
    auth: &AuthContext,
    action: &str,
    credential_id: Uuid,
) -> Result<bool, AppError> {
    let on = Scope::Object(credential_id);
    Ok(
        has_capability_in_scope(state.pool(), auth, action, on).await?
            || has_capability_in_scope(state.pool(), auth, "manage", on).await?,
    )
}

/// Fails unless the caller may `rotate` or `revoke` this certificate: by a
/// grant on it, or by managing its entity's credentials. Never a scoped token.
async fn require_certificate_action(
    state: &AppState,
    auth: &AuthContext,
    cert: &CertificateRecord,
    action: &str,
) -> Result<(), AppError> {
    auth.reject_scoped_credential_management()?;
    if holds(state, auth, action, cert.credential_id).await? {
        return Ok(());
    }
    require_management(state, auth, cert.entity_id).await?;
    Ok(())
}

/// Fails unless the caller may read the credentials of `entity_id`.
async fn require_entity_read(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
) -> Result<(), AppError> {
    let tenant_id = crate::repo::entity_tenant_id(state.pool(), entity_id).await?;
    require_any_capability(
        state.pool(),
        auth,
        &[
            ("read", Scope::Object(entity_id)),
            ("manage", Scope::Object(entity_id)),
            ("read", scope_for_tenant(tenant_id)),
            ("manage", scope_for_tenant(tenant_id)),
        ],
    )
    .await
}

/// The tenant a listing without an entity is limited to: the one asked for, if
/// the caller reads it; none for who reads the platform; else the caller's.
async fn list_tenant(
    state: &AppState,
    auth: &AuthContext,
    requested: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
    let reads = |tenant_id| {
        [
            ("read", Scope::Tenant(tenant_id)),
            ("manage", Scope::Tenant(tenant_id)),
        ]
    };
    if let Some(tenant_id) = requested {
        require_any_capability(state.pool(), auth, &reads(tenant_id)).await?;
        return Ok(Some(tenant_id));
    }
    for action in ["read_platform", "manage_platform"] {
        if proton::allowed(state.pool(), auth, proton::Check::platform(auth, action)).await? {
            return Ok(None);
        }
    }
    match auth.tenant_id {
        Some(tenant_id) => {
            require_any_capability(state.pool(), auth, &reads(tenant_id)).await?;
            Ok(Some(tenant_id))
        }
        None => Err(AppError::Forbidden),
    }
}

/// `result`, with the transaction rolled back when it failed.
async fn rolled_back<'a, T>(
    tx: DbTransaction<'a>,
    result: Result<T, AppError>,
) -> Result<(T, DbTransaction<'a>), AppError> {
    match result {
        Ok(value) => Ok((value, tx)),
        Err(error) => {
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!("certificate lifecycle rollback failed: {rollback}");
            }
            Err(error)
        }
    }
}

/// Commit a replay without an event, or the change with its event; the replay
/// is recorded after.
async fn commit_or_replay(
    state: &AppState,
    tx: DbTransaction<'_>,
    replay: bool,
    operation: &'static str,
    record: AuditEvent<'_>,
) -> Result<(), AppError> {
    if !replay {
        let result =
            audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &record)
                .await;
        service::record_lifecycle_commit(operation, &result);
        return result;
    }
    let committed = tx.commit().await.map_err(AppError::Database);
    service::record_lifecycle_commit(operation, &committed);
    committed?;
    audit::write(state.pool(), false, record).await;
    Ok(())
}

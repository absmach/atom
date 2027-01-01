//! Generic domain-event publishing.
//!
//! Every audit-worthy operation Atom already detects (via `src/audit.rs`) is
//! optionally mirrored to an external broker, so an external system (a
//! billing service, an analytics pipeline, anything) can react without
//! polling Atom. Atom's responsibility ends at a reliable, at-least-once
//! publish — it does not know or care what the consumer does with the event
//! (no quotas, no usage limits, no billing vocabulary anywhere in this
//! module).
//!
//! This module is additive and, when [`crate::config::EventsConfig::enabled`]
//! is `false` (the default — no AMQP URL configured), every entry point here
//! is a no-op: no `event_outbox` rows are written and no delivery task is
//! spawned, so existing deployments see zero behavior change.

pub mod publisher;
mod repository;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::{Database, DbTransaction};

use crate::{
    error::{db_err, AppError},
    state::AppState,
};
use publisher::EventPublisher;

pub const SCHEMA_VERSION: u32 = 1;
pub const EVENT_SOURCE: &str = "atom";

/// The wire contract delivered to the broker. Mirrors
/// [`crate::audit::AuditEvent`]'s shape almost exactly — this is
/// deliberately a generic domain-event envelope, not a usage/billing-specific
/// payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainEventPayload {
    pub schema_version: u32,
    pub event_id: Uuid,
    pub event: String,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub source: String,
    pub actor_entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub target_kind: Option<String>,
    pub target_id: Option<Uuid>,
    pub outcome: String,
    pub details: serde_json::Value,
    pub request_id: Option<String>,
}

/// Enqueues one event into the outbox, if and only if event publishing is
/// configured. A no-op (no query at all) when
/// [`crate::config::EventsConfig::enabled`] is `false`.
#[allow(clippy::too_many_arguments)]
pub async fn enqueue<'e, E>(
    executor: E,
    enabled: bool,
    actor_entity_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    target_kind: Option<&str>,
    target_id: Option<Uuid>,
    event: &str,
    outcome: &str,
    details: &serde_json::Value,
) -> Result<(), AppError>
where
    E: crate::db::IntoTarget<'e>,
{
    if !enabled {
        return Ok(());
    }

    let payload = DomainEventPayload {
        schema_version: SCHEMA_VERSION,
        event_id: Uuid::new_v4(),
        event: event.to_string(),
        occurred_at: chrono::Utc::now(),
        source: EVENT_SOURCE.to_string(),
        actor_entity_id,
        tenant_id,
        target_kind: target_kind.map(str::to_string),
        target_id,
        outcome: outcome.to_string(),
        details: details.clone(),
        request_id: None,
    };

    repository::append(executor, &payload).await?;

    Ok(())
}

/// The longest wait between passes while the broker fails, and before one
/// refused event is tried again.
const MAX_BACKOFF_SECS: u64 = 60;
/// How much longer than a publish may take a claim lasts: time to record the
/// result. After it, another publisher may take the events over.
const CLAIM_MARGIN_SECS: u64 = 30;
/// How long a publish under way may still take once Atom is stopping.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Starts a tracked worker. It goes from batch to batch without a pause while
/// events are delivered, polls when there are none, and waits longer after each
/// batch the broker did not take. Shutdown ends it after the active batch.
pub fn spawn_event_publisher_with_shutdown(
    state: AppState,
    shutdown: CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let cfg = state.config.events.clone();
    if !cfg.enabled() {
        tracing::info!("event publishing disabled (no broker configured)");
        return None;
    }
    let Some(publisher) = state.event_publisher.clone() else {
        tracing::warn!("events configured but no publisher installed; not starting poller");
        return None;
    };

    let tasks = state.background_tasks.clone();
    Some(tasks.spawn(async move {
        let mut failures = 0;
        while !shutdown.is_cancelled() {
            let pass = deliver_batch(state.pool(), publisher.as_ref(), &cfg, &shutdown).await;
            let wait = match pass {
                Ok(Pass { claimed: 0, .. }) => {
                    failures = 0;
                    Duration::from_secs(cfg.outbox_poll_interval_secs)
                }
                Ok(Pass { delivered, .. }) if delivered > 0 => {
                    failures = 0;
                    tracing::debug!(events.delivered = delivered, "event outbox batch delivered");
                    continue;
                }
                Ok(_) => {
                    failures += 1;
                    backoff(failures)
                }
                Err(err) => {
                    tracing::warn!("event outbox delivery failed: {err}");
                    failures += 1;
                    backoff(failures)
                }
            };
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }))
}

/// 1, 2, 4 seconds and so on, up to [`MAX_BACKOFF_SECS`].
fn backoff(failures: u32) -> Duration {
    let secs = 1_u64 << failures.saturating_sub(1).min(16);
    Duration::from_secs(secs.min(MAX_BACKOFF_SECS))
}

/// What became of one batch.
struct Pass {
    claimed: usize,
    delivered: usize,
}

/// Delivers (at most) one batch of undelivered `event_outbox` rows and
/// returns how many were marked delivered. Public so tests can drive
/// delivery deterministically instead of waiting on the poller's interval,
/// and so a future admin "flush now" operation can reuse it directly.
pub async fn deliver_outbox_batch(
    pool: &Database,
    publisher: &dyn EventPublisher,
    cfg: &crate::config::EventsConfig,
) -> Result<usize, AppError> {
    let pass = deliver_batch(pool, publisher, cfg, &CancellationToken::new()).await?;
    Ok(pass.delivered)
}

/// One batch: claim it for a limited time, publish it, record the results.
///
/// The broker is waited on between two short transactions, so a slow one holds
/// no connection and no lock. What keeps two publishers apart is the claim: a
/// result is recorded only by the claim that still holds the event. If a
/// publisher stops in between, its claim runs out and another publishes the
/// same events again under the same ids. Delivery is at least once, and in no
/// promised order: a second publisher, or an event that is tried again, can
/// overtake.
async fn deliver_batch(
    pool: &Database,
    publisher: &dyn EventPublisher,
    cfg: &crate::config::EventsConfig,
    stop: &CancellationToken,
) -> Result<Pass, AppError> {
    // `outbox_max_attempts` only ever excludes an `unparseable` row: whether
    // a row's payload deserializes into the current `DomainEventPayload` is
    // a fixed, structural fact about that row (the `payload` column is never
    // updated after insert), so if it fails once it will fail identically
    // forever, and it is safe to stop retrying once we've logged it enough
    // times. A publish failure is different: it may be a transient broker
    // outage, and capping it would drop otherwise-valid events the moment an
    // outage outlasts the limit.
    if !repository::due(pool, cfg.outbox_max_attempts).await? {
        return Ok(Pass {
            claimed: 0,
            delivered: 0,
        });
    }
    let claim = Uuid::new_v4();
    let lease = cfg.publish_timeout_secs.saturating_add(CLAIM_MARGIN_SECS);
    let rows = repository::claim(
        pool,
        claim,
        i64::try_from(lease).unwrap_or(i64::MAX),
        cfg.outbox_batch_size,
        cfg.outbox_max_attempts,
    )
    .await?;
    let claimed = rows.len();

    // A row whose payload fails to deserialize must never be marked delivered
    // or handed to `publisher.publish`, but it also must not silently vanish.
    // It's left undelivered with `attempts`/`last_error` recorded, so it stays
    // visible for operator follow-up.
    let mut events: Vec<DomainEventPayload> = Vec::with_capacity(rows.len());
    let mut ids: Vec<Uuid> = Vec::with_capacity(rows.len());
    let mut unparseable: Vec<Uuid> = Vec::new();
    for row in rows {
        match serde_json::from_value(row.payload) {
            Ok(event) => {
                ids.push(row.id);
                events.push(event);
            }
            Err(err) => {
                tracing::error!(
                    "event_outbox row {} has an unparseable payload, will not be published: {err}",
                    row.id
                );
                unparseable.push(row.id);
            }
        }
    }

    let results = if events.is_empty() {
        Ok(Vec::new())
    } else {
        // A broker that accepts the connection but then stalls would otherwise
        // keep the publisher waiting for ever, with nothing logged.
        let timeout = Duration::from_secs(cfg.publish_timeout_secs);
        let stopping = async {
            stop.cancelled().await;
            tokio::time::sleep(STOP_GRACE).await;
        };
        tokio::select! {
            biased;
            results = publisher.publish(&events) => results,
            _ = tokio::time::sleep(timeout) => Err(publisher::PublishError(format!(
                "publish timed out after {timeout:?} waiting on the broker"
            ))),
            _ = stopping => Err(publisher::PublishError(
                "Atom stopped while waiting on the broker".into(),
            )),
        }
    };

    let mut tx = pool.begin().await.map_err(db_err)?;
    if !unparseable.is_empty() {
        crate::metrics::record_outbox_publish_failure(unparseable.len() as u64);
        record_unparseable_failure(&mut tx, claim, &unparseable, cfg.outbox_max_attempts).await?;
    }
    let mut delivered = Vec::with_capacity(ids.len());
    let mut why = None;
    match results {
        Ok(results) => {
            for (id, result) in ids.iter().zip(results) {
                match result {
                    Ok(()) => delivered.push(*id),
                    // This event was refused, others may not be: it steps
                    // aside for a while.
                    Err(err) => {
                        repository::refused(&mut tx, claim, *id, &err.0, MAX_BACKOFF_SECS as i64)
                            .await?;
                        why.get_or_insert(err.0);
                    }
                }
            }
            repository::mark_delivered(&mut tx, claim, &delivered).await?;
        }
        // The broker is away: the batch keeps its place, and the worker waits.
        Err(err) => {
            repository::release(&mut tx, claim, &ids, &err.0).await?;
            why = Some(err.0);
        }
    }
    tx.commit().await.map_err(db_err)?;

    let failed = ids.len() - delivered.len();
    if failed > 0 {
        crate::metrics::record_outbox_publish_failure(failed as u64);
    }
    if let Some(why) = why {
        tracing::warn!(
            events.failed = failed,
            events.delivered = delivered.len(),
            "events were not delivered and are kept, to be sent again: {why}"
        );
    }
    Ok(Pass {
        claimed,
        delivered: delivered.len(),
    })
}

/// Deletes delivered and exhausted/unparseable outbox rows older than the
/// retention window (`retention_days`).
pub async fn cleanup_expired_outbox(
    pool: &Database,
    retention_days: i64,
    max_attempts: i32,
    batch_size: i64,
) -> Result<i64, AppError> {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(retention_days);
    let mut deleted_rows = 0_i64;

    loop {
        let removed = repository::purge_batch(pool, cutoff, max_attempts, batch_size).await?;
        let batch = i64::try_from(removed).unwrap_or(0);
        deleted_rows += batch;
        if batch < batch_size {
            break;
        }
    }

    Ok(deleted_rows)
}

/// Increments `attempts`, records `last_error`, and marks a set of rows
/// `unparseable` — the only rows `outbox_max_attempts` is ever allowed to
/// exclude (see [`deliver_batch`]). A row that
/// reaches the limit here stops being selected by every future poll, so
/// this is the only point where that transition — a row giving up for good
/// — is observable; it's logged and counted here rather than silently
/// happening.
async fn record_unparseable_failure(
    tx: &mut DbTransaction<'_>,
    claim: Uuid,
    ids: &[Uuid],
    max_attempts: i32,
) -> Result<(), AppError> {
    let error = "payload does not deserialize into the current DomainEventPayload schema";
    let updated = repository::quarantine(tx, claim, ids, error).await?;

    for (id, attempts) in updated {
        if attempts >= max_attempts {
            tracing::error!(
                "event_outbox row {id} has reached the {max_attempts}-attempt limit and will not be retried again: {error}"
            );
            crate::metrics::record_outbox_exhausted();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contract test: the wire payload must carry every documented field
    /// under its documented name, so a consumer-facing schema regression is
    /// caught in CI.
    #[test]
    fn domain_event_payload_serializes_documented_fields() {
        let payload = DomainEventPayload {
            schema_version: SCHEMA_VERSION,
            event_id: Uuid::new_v4(),
            event: "resource.create".to_string(),
            occurred_at: chrono::Utc::now(),
            source: EVENT_SOURCE.to_string(),
            actor_entity_id: Some(Uuid::new_v4()),
            tenant_id: Some(Uuid::new_v4()),
            target_kind: Some("resource".to_string()),
            target_id: Some(Uuid::new_v4()),
            outcome: "allow".to_string(),
            details: serde_json::json!({"kind": "channel"}),
            request_id: None,
        };
        let value = serde_json::to_value(&payload).expect("serialize");
        for field in [
            "schema_version",
            "event_id",
            "event",
            "occurred_at",
            "source",
            "actor_entity_id",
            "tenant_id",
            "target_kind",
            "target_id",
            "outcome",
            "details",
            "request_id",
        ] {
            assert!(
                value.get(field).is_some(),
                "payload is missing documented field {field}"
            );
        }
        assert_eq!(value["event"], "resource.create");
        assert_eq!(value["schema_version"], 1);

        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../../../../api/v1/domain-event.schema.json"))
                .expect("domain-event schema JSON");
        let compiled = jsonschema::JSONSchema::compile(&schema).expect("domain-event schema");
        assert!(
            compiled.is_valid(&value),
            "runtime payload must match v1 schema"
        );

        let mut invalid = value.clone();
        invalid["schema_version"] = serde_json::json!(2);
        assert!(!compiled.is_valid(&invalid));
        let mut invalid = value.clone();
        invalid["outcome"] = serde_json::json!("unknown");
        assert!(!compiled.is_valid(&invalid));
        let mut invalid = value;
        invalid["unexpected"] = serde_json::json!(true);
        assert!(!compiled.is_valid(&invalid));
    }

    #[test]
    fn emitted_event_names_match_the_v1_catalog() {
        use std::{
            collections::{BTreeMap, BTreeSet},
            fs,
            path::Path,
        };

        fn rust_files(path: &Path, files: &mut Vec<std::path::PathBuf>) {
            for entry in fs::read_dir(path).expect("read source directory") {
                let entry = entry.expect("source entry");
                let path = entry.path();
                if path.is_dir() {
                    rust_files(&path, files);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    files.push(path);
                }
            }
        }

        fn literal_event_names(source: &str) -> Vec<String> {
            source
                .split("#[cfg(test)]")
                .next()
                .unwrap_or(source)
                .lines()
                .filter_map(|line| {
                    let value = line.split_once("event: \"")?.1;
                    let end = value.find('"')?;
                    let value = &value[..end];
                    value.contains('.').then(|| value.to_string())
                })
                .collect()
        }

        fn quoted_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
            let value = line.split_once(marker)?.1;
            Some(&value[..value.find('"')?])
        }

        fn literal_event_targets(source: &str) -> BTreeMap<String, BTreeSet<Option<String>>> {
            let mut result = BTreeMap::<String, BTreeSet<Option<String>>>::new();
            let mut in_event = false;
            let mut targets = BTreeSet::new();

            for line in source
                .split("#[cfg(test)]")
                .next()
                .unwrap_or(source)
                .lines()
            {
                if line.contains("AuditEvent {") || line.contains("AuditMeta {") {
                    in_event = true;
                    targets.clear();
                }
                if !in_event {
                    continue;
                }
                if line.contains("target_kind:") {
                    if let Some(kind) = quoted_after(line, "Some(\"")
                        .or_else(|| quoted_after(line, "target_kind: \""))
                    {
                        targets.insert(Some(kind.to_string()));
                    } else if let Some(kind) = quoted_after(line, ".map(|_| \"") {
                        targets.insert(Some(kind.to_string()));
                        targets.insert(None);
                    } else if line.contains("target_kind: None") {
                        targets.insert(None);
                    } else if line.contains("Some(OBJECT_KIND)") {
                        targets.insert(Some("resource".to_string()));
                    }
                }
                if let Some(event) = quoted_after(line, "event: \"") {
                    result
                        .entry(event.to_string())
                        .or_default()
                        .extend(targets.iter().cloned());
                    in_event = false;
                }
            }
            result
        }

        let catalog: serde_json::Value =
            serde_json::from_str(include_str!("../../../../api/v1/domain-event-catalog.json"))
                .expect("domain-event catalog JSON");
        let events = catalog["events"].as_array().expect("event catalog array");
        let catalog_names = events
            .iter()
            .map(|event| {
                event["name"]
                    .as_str()
                    .expect("catalog event name")
                    .to_string()
            })
            .collect::<BTreeSet<_>>();
        let catalog_targets = events
            .iter()
            .map(|event| {
                let name = event["name"].as_str().expect("catalog event name");
                let targets = event["targetKinds"]
                    .as_array()
                    .expect("catalog target-kind array")
                    .iter()
                    .map(|target| target.as_str().map(str::to_string))
                    .collect::<BTreeSet<_>>();
                (name.to_string(), targets)
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            catalog_names.len(),
            events.len(),
            "event names must be unique"
        );
        assert_eq!(catalog_names.len(), 88, "review any v1 event-name change");

        let outcomes = catalog["outcomeProfiles"]
            .as_object()
            .expect("outcome profiles");
        let publications = catalog["publicationProfiles"]
            .as_object()
            .expect("publication profiles");
        for event in events {
            let target_kinds = event["targetKinds"].as_array().expect("target-kind array");
            assert!(!target_kinds.is_empty(), "event target-kind set is empty");
            assert!(target_kinds.iter().all(|kind| {
                kind.is_null() || kind.as_str().is_some_and(|kind| !kind.is_empty())
            }));
            let outcome = event["outcomeProfile"]
                .as_str()
                .expect("outcome profile name");
            assert!(outcomes.contains_key(outcome), "unknown outcome profile");
            let publication = event["publicationProfile"]
                .as_str()
                .expect("publication profile name");
            assert!(
                publications.contains_key(publication),
                "unknown publication profile"
            );
        }

        // Every crate's sources, since events are emitted from several.
        let crates_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = Vec::new();
        for entry in fs::read_dir(&crates_root).expect("read crates directory") {
            let source_root = entry.expect("crate directory").path().join("src");
            if source_root.is_dir() {
                rust_files(&source_root, &mut files);
            }
        }
        let sources = files
            .iter()
            .map(|path| fs::read_to_string(path).expect("read Rust source"))
            .collect::<Vec<_>>();
        let mut runtime_names = sources
            .iter()
            .flat_map(|source| literal_event_names(source))
            .collect::<BTreeSet<_>>();
        let mut runtime_targets = BTreeMap::<String, BTreeSet<Option<String>>>::new();
        for (event, targets) in sources
            .iter()
            .flat_map(|source| literal_event_targets(source))
        {
            runtime_targets.entry(event).or_default().extend(targets);
        }

        // These sites pass an event name through a helper or enqueue function
        // rather than spelling it directly in an `AuditEvent.event` field.
        let indirect = [
            "authz.explain",
            "certificate.authority_expiring",
            "certificate.enroll_replayed",
            "certificate.expiring",
            "certificate.issue_replayed",
            "certificate.reenroll_replayed",
            "certificate.renew_replayed",
            "certificate.revoke_replayed",
            "entity.disable",
            "entity.enable",
            "entity.suspend",
            "entity_ownership.add",
            "entity_ownership.remove",
            "oauth.exchange",
            "oauth.refresh",
            "oauth.reuse_detected",
            "oauth.revoke",
            "oauth_client.create",
            "oauth_client.delete",
            "oauth_client.rotate_secret",
            "oauth_client.update",
            "pki.authority.automated_provisioning_replayed",
            "pki.authority.provisioned_automatically",
            "pki.authority.provisioning_replayed",
            "pki.authority.provisioning_started",
            "pki.authority.retired",
            "pki.authority.retirement_completion_replayed",
            "pki.authority.retirement_start_replayed",
            "pki.authority.retiring",
            "platform_role.grant",
            "platform_role.revoke",
            "tenant.disable",
            "tenant.enable",
            "tenant.freeze",
            "tenant.status.update",
        ];
        let joined_sources = sources.join("\n");
        let indirect_targets = [
            ("authz.explain", "record"),
            ("certificate.authority_expiring", "pki_authority"),
            ("certificate.enroll_replayed", "credential"),
            ("certificate.expiring", "credential"),
            ("certificate.issue_replayed", "entity"),
            ("certificate.reenroll_replayed", "credential"),
            ("certificate.renew_replayed", "credential"),
            ("certificate.revoke_replayed", "credential"),
            ("entity.disable", "entity"),
            ("entity.enable", "entity"),
            ("entity.suspend", "entity"),
            ("entity_ownership.add", "entity"),
            ("entity_ownership.remove", "entity"),
            ("oauth.exchange", "credential"),
            ("oauth.refresh", "credential"),
            ("oauth.reuse_detected", "credential"),
            ("oauth.revoke", "credential"),
            ("oauth_client.create", "oauth_client"),
            ("oauth_client.delete", "oauth_client"),
            ("oauth_client.rotate_secret", "oauth_client"),
            ("oauth_client.update", "oauth_client"),
            (
                "pki.authority.automated_provisioning_replayed",
                "pki_authority",
            ),
            ("pki.authority.provisioned_automatically", "pki_authority"),
            ("pki.authority.provisioning_replayed", "pki_authority"),
            ("pki.authority.provisioning_started", "pki_authority"),
            ("pki.authority.retired", "pki_authority"),
            (
                "pki.authority.retirement_completion_replayed",
                "pki_authority",
            ),
            ("pki.authority.retirement_start_replayed", "pki_authority"),
            ("pki.authority.retiring", "pki_authority"),
            ("platform_role.grant", "entity"),
            ("platform_role.revoke", "entity"),
            ("tenant.disable", "tenant"),
            ("tenant.enable", "tenant"),
            ("tenant.freeze", "tenant"),
            ("tenant.status.update", "tenant"),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();
        assert_eq!(indirect_targets.len(), indirect.len());
        for name in indirect {
            assert!(
                joined_sources.contains(&format!("\"{name}\"")),
                "indirect event {name} disappeared from runtime source"
            );
            runtime_names.insert(name.to_string());
            runtime_targets
                .entry(name.to_string())
                .or_default()
                .insert(Some(indirect_targets[name].to_string()));
        }
        assert_eq!(runtime_names, catalog_names);

        assert_eq!(runtime_targets, catalog_targets);

        let required = catalog["requiredDetails"]
            .as_object()
            .expect("required-detail contracts");
        assert!(required.keys().all(|name| catalog_names.contains(name)));
        assert_eq!(
            required["entity.update"]["allow"],
            serde_json::json!(["external_id"])
        );
        assert_eq!(
            required["certificate.expiring"]["allow"],
            serde_json::json!([
                "issuer_id",
                "credential_id",
                "entity_id",
                "tenant_id",
                "window",
                "window_at",
                "expires_at"
            ])
        );
    }
}

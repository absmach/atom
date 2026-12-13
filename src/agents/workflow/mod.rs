//! Durable document digests. The runner can only return a draft for a live
//! lease. Consent and SMTP are handled in the origin.
mod delivery;
mod records;
mod repo;
mod schedule;

use super::contract::{Definition, Fail, Input, Run, Scope, Submit, Work};
use super::knowledge::{self, authorize_owner_on as require_owner};
use crate::{
    db::{DbConn, DbExecutor, DbTransaction},
    error::{db_err, AppError},
    metrics,
    state::AppState,
};
use chrono::Utc;
use records::*;
use std::collections::HashSet;
use uuid::Uuid;

const MAX_SOURCES: usize = 4;
const MAX_ANSWER_BYTES: usize = 2048;
const ABSTENTION: &str = "No relevant information found in the available sources.";

fn enabled(state: &AppState) -> Result<(), AppError> {
    if !state.config.agents.enabled {
        return Err(AppError::not_found("agents are disabled"));
    }
    Ok(())
}

fn runner(state: &AppState, credential_id: Uuid) -> Result<(), AppError> {
    enabled(state)?;
    if state.config.agents.credential_id != Some(credential_id) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

fn now() -> i64 {
    Utc::now().timestamp()
}

async fn connection(state: &AppState) -> Result<DbConn, AppError> {
    state.db.acquire().await.map_err(db_err)
}

async fn transaction(
    state: &AppState,
    tenant_id: Uuid,
) -> Result<DbTransaction<'static>, AppError> {
    let mut tx = state.begin().await.map_err(db_err)?;
    if !repo::lock_tenant(&mut tx, tenant_id).await? {
        return Err(AppError::Forbidden);
    }
    Ok(tx)
}

async fn owner_active(conn: &mut impl DbExecutor, scope: &Scope) -> Result<bool, AppError> {
    match require_owner(conn, scope).await {
        Ok(()) => Ok(true),
        Err(AppError::Forbidden) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn owned_definition(
    conn: &mut impl DbExecutor,
    scope: &Scope,
    id: Uuid,
) -> Result<DefinitionRow, AppError> {
    repo::definition(conn, id)
        .await?
        .filter(|row| row.tenant_id == scope.tenant_id && row.owner_id == scope.owner_id)
        .ok_or_else(|| AppError::not_found("agent definition not found"))
}

async fn owned_run(
    conn: &mut impl DbExecutor,
    scope: &Scope,
    id: Uuid,
) -> Result<RunRow, AppError> {
    repo::run(conn, id)
        .await?
        .filter(|row| row.tenant_id == scope.tenant_id && row.owner_id == scope.owner_id)
        .ok_or_else(|| AppError::not_found("agent run not found"))
}

fn delegation_changed() -> AppError {
    AppError::conflict("agent delegation is no longer current")
}

fn stale_lease() -> AppError {
    AppError::conflict("agent run lease is no longer current")
}

fn is_revocation(error: &AppError) -> bool {
    matches!(
        error,
        AppError::Forbidden
            | AppError::NotFound(_)
            | AppError::Conflict(_)
            | AppError::BadRequest(_)
            | AppError::PayloadTooLarge(_)
    )
}

pub async fn save(
    state: &AppState,
    scope: &Scope,
    id: Option<Uuid>,
    input: Input,
) -> Result<Definition, AppError> {
    enabled(state)?;
    if input.purpose.contains('\0') || input.preference.contains('\0') {
        return Err(AppError::bad_request("digest text must not contain NUL"));
    }
    if input.purpose.trim().is_empty()
        || input.purpose.len() > 512
        || input.preference.len() > 256
        || input.source_ids.is_empty()
        || input.source_ids.len() > MAX_SOURCES
        || input.source_ids.iter().collect::<HashSet<_>>().len() != input.source_ids.len()
    {
        return Err(AppError::bad_request("provide a purpose up to 512 bytes, up to four distinct files, and a preference up to 256 bytes"));
    }
    if id.is_none() && input.expected_version.is_some() {
        return Err(AppError::bad_request(
            "expected_version is for editing a saved definition",
        ));
    }
    let (zone, time) = schedule::parse(&input.timezone, input.daily_at.as_deref())?;
    let current = if let Some(id) = id {
        let mut conn = connection(state).await?;
        require_owner(&mut conn, scope).await?;
        Some(owned_definition(&mut conn, scope, id).await?)
    } else {
        None
    };
    // A user can pause an already-delegated source after losing access. A
    // changed selection still has to pass authorization before it is saved.
    let pausing_same_sources = input.paused
        && current.as_ref().is_some_and(|row| {
            decode::<Settings>(&row.data)
                .is_ok_and(|settings| settings.source_ids == input.source_ids)
        });
    if !pausing_same_sources {
        knowledge::validate(state, scope, &input.source_ids).await?;
    }

    let settings = Settings {
        purpose: input.purpose,
        source_ids: input.source_ids,
        preference: input.preference,
        timezone: input.timezone,
        daily_at: input.daily_at,
        model: state.config.agents.model.clone(),
    };
    let mut tx = transaction(state, scope.tenant_id).await?;
    require_owner(&mut tx, scope).await?;
    let now = now();
    let next_due = if input.paused {
        None
    } else {
        time.map(|time| schedule::next_due(zone, time, now))
            .transpose()?
    };
    let mut row = DefinitionRow {
        id: id.unwrap_or_else(Uuid::new_v4),
        tenant_id: scope.tenant_id,
        owner_id: scope.owner_id,
        version: 1,
        paused: i32::from(input.paused),
        next_due,
        data: encode(&settings)?,
    };
    if let Some(id) = id {
        let existing = owned_definition(&mut tx, scope, id).await?;
        if Some(existing.version) != input.expected_version {
            return Err(AppError::conflict("agent definition version changed"));
        }
        row.version = existing
            .version
            .checked_add(1)
            .ok_or_else(delegation_changed)?;
        repo::update_definition(&mut tx, &row).await?;
        repo::revoke_version(&mut tx, row.id, existing.version, now).await?;
    } else {
        repo::insert_definition(&mut tx, &row).await?;
    }
    let definition = row.view()?;
    tx.commit().await.map_err(db_err)?;
    Ok(definition)
}

pub async fn list(state: &AppState, scope: &Scope) -> Result<Vec<Definition>, AppError> {
    enabled(state)?;
    let mut conn = connection(state).await?;
    require_owner(&mut conn, scope).await?;
    repo::definitions(&mut conn, scope)
        .await?
        .into_iter()
        .map(DefinitionRow::view)
        .collect()
}

pub async fn start(
    state: &AppState,
    scope: &Scope,
    id: Uuid,
    request_id: &str,
) -> Result<Run, AppError> {
    enabled(state)?;
    let definition = {
        let mut conn = connection(state).await?;
        require_owner(&mut conn, scope).await?;
        owned_definition(&mut conn, scope, id).await?
    };
    let settings: Settings = decode(&definition.data)?;
    if definition.paused != 0 || settings.model != state.config.agents.model {
        return Err(delegation_changed());
    }
    knowledge::validate(state, scope, &settings.source_ids).await?;
    let mut tx = transaction(state, scope.tenant_id).await?;
    require_owner(&mut tx, scope).await?;
    let current = owned_definition(&mut tx, scope, id).await?;
    if current.version != definition.version || current.paused != 0 {
        return Err(delegation_changed());
    }
    let now = now();
    let request_id = if request_id.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        request_id.chars().take(128).collect()
    };
    let row = RunRow::new(&current, now, now, request_id)?;
    repo::insert_run(&mut tx, &row, None).await?;
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event("queued", 0, 0, 0);
    Ok(row.view(RunData::default(), None))
}

pub async fn history(state: &AppState, scope: &Scope, id: Uuid) -> Result<Vec<Run>, AppError> {
    enabled(state)?;
    // Collect a private batch first. No policy decision survives the waits
    // for the report rows, previews or potentially slow invalidations.
    let (definition, mut batch) = {
        let mut conn = connection(state).await?;
        require_owner(&mut conn, scope).await?;
        let definition = owned_definition(&mut conn, scope, id).await?;
        let rows = repo::runs(&mut conn, &definition).await?;
        let mut batch = Vec::with_capacity(rows.len());
        for row in rows {
            let data: RunData = decode(&row.data)?;
            let preview = if data.answer.is_some() && definition.permits(&row) {
                repo::action(&mut conn, row.id)
                    .await?
                    .map(|action| decode::<ActionData>(&action.data))
                    .transpose()?
                    .and_then(|action| action.preview)
            } else {
                None
            };
            batch.push((row, data, preview));
        }
        (definition, batch)
    };
    let settings: Settings = decode(&definition.data)?;
    // Every version has one immutable selection. Exact ranges were checked
    // at submission. Validate the complete selection, including uncited
    // files, against its live revisions and hashes once for the whole batch.
    if batch.iter().any(|(_, data, _)| data.answer.is_some()) {
        let stamps = match knowledge::source_stamps(state, scope, &settings.source_ids).await {
            Ok(current) => current,
            Err(error) if is_revocation(&error) => Vec::new(),
            Err(error) => return Err(error),
        };
        let mut changed = false;
        for (row, data, preview) in &mut batch {
            if data.answer.is_some()
                && (!definition.permits(row)
                    || stamps.is_empty()
                    || data.source_ids != settings.source_ids
                    || data.source_stamps != stamps)
            {
                if let Some((updated, redacted)) = invalidate(state, row).await? {
                    // Return the cancellation in this same poll, using the
                    // authoritative values already written by the transaction.
                    *row = updated;
                    *data = redacted;
                } else {
                    data.redact();
                }
                *preview = None;
                changed = true;
            }
        }
        // Invalidation may wait on a tenant lock while a different source
        // changes. Never return an earlier authorization after that wait.
        if changed && batch.iter().any(|(_, data, _)| data.answer.is_some()) {
            let current = knowledge::source_stamps(state, scope, &settings.source_ids).await?;
            if current != stamps {
                return Err(delegation_changed());
            }
        }
    }
    let mut conn = connection(state).await?;
    require_owner(&mut conn, scope).await?;
    let live = owned_definition(&mut conn, scope, id).await?;
    Ok(batch
        .into_iter()
        .map(|(row, mut data, mut preview)| {
            if !live.permits(&row) {
                data.redact();
                preview = None;
            }
            row.view(data, preview)
        })
        .collect())
}

async fn live_definition(
    conn: &mut impl DbExecutor,
    row: &RunRow,
) -> Result<Option<DefinitionRow>, AppError> {
    Ok(repo::definition(conn, row.agent_id)
        .await?
        .filter(|definition| definition.permits(row)))
}

async fn recheck(state: &AppState, row: &RunRow, data: &RunData) -> Result<(), AppError> {
    let definition = {
        let mut conn = connection(state).await?;
        live_definition(&mut conn, row)
            .await?
            .ok_or_else(delegation_changed)?
    };
    let settings: Settings = decode(&definition.data)?;
    if data.source_ids != settings.source_ids {
        return Err(delegation_changed());
    }
    let scope = row.scope();
    let current = knowledge::source_stamps(state, &scope, &settings.source_ids).await?;
    if current != data.source_stamps {
        return Err(delegation_changed());
    }
    knowledge::recheck(state, &scope, &data.chunks).await
}

async fn invalidate(
    state: &AppState,
    snapshot: &RunRow,
) -> Result<Option<(RunRow, RunData)>, AppError> {
    let mut tx = transaction(state, snapshot.tenant_id).await?;
    let Some(mut row) = repo::run(&mut tx, snapshot.id).await? else {
        return Ok(None);
    };
    if row.version != snapshot.version || row.fence != snapshot.fence {
        return Ok(None);
    }
    let mut data: RunData = decode(&row.data)?;
    data.redact();
    if matches!(
        row.status.as_str(),
        "queued" | "running" | "approved" | "awaiting_approval"
    ) {
        row.stop("cancelled");
        data.error = Some("delegation_revoked".into());
        repo::finish_attempt(&mut tx, &row, "cancelled").await?;
    }
    row.data = encode(&data)?;
    row.due_at = i64::MAX;
    repo::update_run(&mut tx, &row).await?;
    if let Some(mut action) = repo::action(&mut tx, row.id).await? {
        let mut data: ActionData = decode(&action.data)?;
        data.preview = None;
        action.data = encode(&data)?;
        if matches!(action.status.as_str(), "approved" | "awaiting_approval") {
            action.status = "cancelled".into();
            action.updated_at = now();
        }
        repo::update_action(&mut tx, &action).await?;
    }
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event("delegation_revoked", 0, 0, 0);
    Ok(Some((row, data)))
}

async fn reserve(
    state: &AppState,
    candidate: &RunRow,
    credential_id: Uuid,
    first_only: bool,
) -> Result<Option<(RunRow, Settings)>, AppError> {
    let mut tx = transaction(state, candidate.tenant_id).await?;
    let Some(mut row) = repo::run(&mut tx, candidate.id).await? else {
        return Ok(None);
    };
    let now = now();
    if row.status != "queued"
        || (first_only && (row.fence != 0 || row.attempts != 0))
        || row.due_at > now
        || repo::tenant_running(&mut tx, row.tenant_id).await?
    {
        return Ok(None);
    }
    let settings = live_definition(&mut tx, &row)
        .await?
        .map(|definition| decode::<Settings>(&definition.data))
        .transpose()?;
    if let Some(settings) = settings.filter(|settings| settings.model == state.config.agents.model)
    {
        if owner_active(&mut tx, &row.scope()).await? && row.attempts < MAX_ATTEMPTS {
            row.attempts += 1;
            row.fence += 1;
            row.status = "running".into();
            row.lease_until = Some(now + LEASE_SECONDS);
            row.credential_id = Some(credential_id);
            let mut data: RunData = decode(&row.data)?;
            data.redact();
            data.error = None;
            row.data = encode(&data)?;
            repo::update_run(&mut tx, &row).await?;
            repo::add_attempt(&mut tx, &row, now).await?;
            tx.commit().await.map_err(db_err)?;
            return Ok(Some((row, settings)));
        }
    }
    drop(tx);
    invalidate(state, &row).await?;
    Ok(None)
}

pub async fn claim(state: &AppState, credential_id: Uuid) -> Result<Option<Work>, AppError> {
    claim_inner(state, credential_id, None).await
}

/// Verification can reserve only this run's first lease. Never fall through
/// to a different run, including when the selected run is no longer queued.
pub async fn claim_first(
    state: &AppState,
    credential_id: Uuid,
    run_id: Uuid,
) -> Result<Option<Work>, AppError> {
    claim_inner(state, credential_id, Some(run_id)).await
}

async fn claim_inner(
    state: &AppState,
    credential_id: Uuid,
    first_run: Option<Uuid>,
) -> Result<Option<Work>, AppError> {
    runner(state, credential_id)?;
    let candidates = match first_run {
        Some(id) => repo::run(&mut connection(state).await?, id)
            .await?
            .into_iter()
            .collect(),
        None => repo::claim_candidates(&mut connection(state).await?, now()).await?,
    };
    for candidate in candidates {
        let Some((row, settings)) =
            reserve(state, &candidate, credential_id, first_run.is_some()).await?
        else {
            continue;
        };
        match context_for_claim(state, &row, &settings, credential_id).await {
            Ok(chunks) => {
                let data: RunData = decode(&row.data)?;
                tracing::info!(run_id=%row.id, fence=row.fence, request_id=%data.request_id, "digest attempt claimed");
                metrics::agent_event("claimed", 0, 0, 0);
                return Ok(Some(Work {
                    run_id: row.id,
                    fence: row.fence,
                    request_id: data.request_id,
                    purpose: settings.purpose,
                    preference: settings.preference,
                    chunks,
                    model: settings.model,
                    max_input_tokens: MAX_INPUT_TOKENS,
                    max_output_tokens: MAX_OUTPUT_TOKENS,
                }));
            }
            Err(error) => {
                match load_lease(state, credential_id, row.id, row.fence).await {
                    Ok(_) => {}
                    Err(AppError::Conflict(_)) => continue,
                    Err(error) => return Err(error),
                }
                if is_revocation(&error) {
                    invalidate(state, &row).await?;
                } else {
                    apply_failure(state, &row, credential_id, "context_unavailable", true).await?;
                    return Err(error);
                }
            }
        }
    }
    Ok(None)
}

async fn context_for_claim(
    state: &AppState,
    row: &RunRow,
    settings: &Settings,
    credential_id: Uuid,
) -> Result<Vec<super::contract::Chunk>, AppError> {
    let scope = row.scope();
    let source_stamps = knowledge::source_stamps(state, &scope, &settings.source_ids).await?;
    let chunks = knowledge::context(state, &scope, &settings.source_ids, &settings.purpose).await?;
    if chunks.len() > MAX_PASSAGES
        || chunks.iter().any(|chunk| {
            chunk.text.len() > MAX_PASSAGE_BYTES
                || !settings.source_ids.contains(&chunk.source_id)
                || chunk.start < 0
                || chunk.end.checked_sub(chunk.start) != Some(chunk.text.len() as i64)
        })
    {
        return Err(AppError::conflict(
            "retrieved context exceeds the document digest limits",
        ));
    }
    let mut data: RunData = decode(&row.data)?;
    data.source_ids.clone_from(&settings.source_ids);
    data.source_stamps = source_stamps;
    data.chunks = chunks
        .iter()
        .cloned()
        .map(|mut chunk| {
            chunk.text.clear();
            chunk
        })
        .collect();
    recheck(state, row, &data).await?;
    let mut tx = transaction(state, row.tenant_id).await?;
    let mut current = repo::run(&mut tx, row.id).await?.ok_or_else(stale_lease)?;
    if !current.lease_matches(credential_id, row.fence, now()) {
        return Err(stale_lease());
    }
    require_owner(&mut tx, &scope).await?;
    if live_definition(&mut tx, &current).await?.is_none() {
        return Err(delegation_changed());
    }
    current.data = encode(&data)?;
    repo::update_run(&mut tx, &current).await?;
    tx.commit().await.map_err(db_err)?;

    // Waiting for the tenant lock can outlive a grant or source revision.
    // Revalidate after releasing it, then fence cancellation and lease expiry
    // again immediately before disclosing any text.
    recheck(state, &current, &data).await?;
    load_lease(state, credential_id, row.id, row.fence).await?;
    Ok(chunks)
}

pub async fn submit(state: &AppState, credential_id: Uuid, draft: Submit) -> Result<(), AppError> {
    runner(state, credential_id)?;
    let snapshot = load_lease(state, credential_id, draft.run_id, draft.fence).await?;
    let mut data: RunData = decode(&snapshot.data)?;
    if data.source_ids.is_empty() {
        return Err(stale_lease());
    }
    if draft.input_tokens > MAX_INPUT_TOKENS
        || draft.output_tokens > MAX_OUTPUT_TOKENS
        || draft.answer.trim().is_empty()
        || draft.answer.len() > MAX_ANSWER_BYTES
        || draft.answer.contains('\0')
        || draft.citations.len() > MAX_PASSAGES
    {
        return Err(AppError::bad_request(
            "draft exceeds the document digest limits",
        ));
    }
    knowledge::validate_citations(&data.chunks, &draft.citations)?;
    if let Err(error) = recheck(state, &snapshot, &data).await {
        if is_revocation(&error) {
            invalidate(state, &snapshot).await?;
        }
        return Err(error);
    }
    let scope = snapshot.scope();
    let mut tx = transaction(state, scope.tenant_id).await?;
    let mut row = repo::run(&mut tx, snapshot.id)
        .await?
        .ok_or_else(stale_lease)?;
    let now = now();
    if !row.lease_matches(credential_id, draft.fence, now) {
        return Err(stale_lease());
    }
    require_owner(&mut tx, &scope).await?;
    let definition = live_definition(&mut tx, &row)
        .await?
        .ok_or_else(delegation_changed)?;
    let settings: Settings = decode(&definition.data)?;
    if settings.model != state.config.agents.model {
        return Err(delegation_changed());
    }

    data.answer = Some(if draft.citations.is_empty() {
        ABSTENTION.into()
    } else {
        draft.answer
    });
    data.citations = draft.citations;
    data.input_tokens = draft.input_tokens;
    data.output_tokens = draft.output_tokens;
    data.cost_micros = cost(state, &data);
    let mailbox = repo::mailbox(&mut tx, &scope).await?;
    let status = if let Some(mailbox) = mailbox {
        let action = delivery::make_action(&row, &data, mailbox, now)?;
        repo::insert_action(&mut tx, &action).await?;
        "awaiting_approval"
    } else {
        "completed"
    };
    row.stop(status);
    row.due_at = now + PRIVACY_SECONDS;
    row.data = encode(&data)?;
    repo::finish_attempt(&mut tx, &row, "completed").await?;
    repo::update_run(&mut tx, &row).await?;
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event(
        status,
        data.input_tokens,
        data.output_tokens,
        data.cost_micros,
    );
    Ok(())
}

fn cost(state: &AppState, data: &RunData) -> i64 {
    let config = &state.config.agents;
    let micros_per_million = i128::from(config.input_micros_per_million)
        * i128::from(data.input_tokens)
        + i128::from(config.output_micros_per_million) * i128::from(data.output_tokens);
    i64::try_from((micros_per_million + 999_999) / 1_000_000).unwrap_or(i64::MAX)
}

async fn load_lease(
    state: &AppState,
    credential_id: Uuid,
    run_id: Uuid,
    fence: i64,
) -> Result<RunRow, AppError> {
    let row = repo::run(&mut connection(state).await?, run_id)
        .await?
        .ok_or_else(stale_lease)?;
    if !row.lease_matches(credential_id, fence, now()) {
        return Err(stale_lease());
    }
    Ok(row)
}

pub async fn fail(state: &AppState, credential_id: Uuid, failure: Fail) -> Result<(), AppError> {
    runner(state, credential_id)?;
    let retry = match failure.reason.as_str() {
        "rate_limited" | "timeout" | "provider" => true,
        "invalid_output" | "budget" => false,
        _ => return Err(AppError::bad_request("unknown digest failure reason")),
    };
    let row = load_lease(state, credential_id, failure.run_id, failure.fence).await?;
    apply_failure(state, &row, credential_id, &failure.reason, retry).await
}

async fn apply_failure(
    state: &AppState,
    snapshot: &RunRow,
    credential_id: Uuid,
    reason: &str,
    retry: bool,
) -> Result<(), AppError> {
    let mut tx = transaction(state, snapshot.tenant_id).await?;
    let mut row = repo::run(&mut tx, snapshot.id)
        .await?
        .ok_or_else(stale_lease)?;
    let now = now();
    if !row.lease_matches(credential_id, snapshot.fence, now) {
        return Err(stale_lease());
    }
    let status = finish_failure(&mut tx, &mut row, now, reason, retry).await?;
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event(status, 0, 0, 0);
    Ok(())
}

async fn finish_failure(
    tx: &mut DbTransaction<'_>,
    row: &mut RunRow,
    now: i64,
    reason: &str,
    retry: bool,
) -> Result<&'static str, AppError> {
    let mut data: RunData = decode(&row.data)?;
    data.redact();
    data.error = Some(reason.into());
    let status = if retry && row.attempts < MAX_ATTEMPTS {
        row.stop("queued");
        row.due_at = now + 5 * row.attempts;
        "retry"
    } else {
        row.stop("failed");
        row.due_at = i64::MAX;
        "failed"
    };
    row.data = encode(&data)?;
    repo::finish_attempt(tx, row, reason).await?;
    repo::update_run(tx, row).await?;
    Ok(status)
}

pub async fn decide(
    state: &AppState,
    scope: &Scope,
    run_id: Uuid,
    decision: &str,
    digest: &str,
) -> Result<(), AppError> {
    enabled(state)?;
    delivery::decide(state, scope, run_id, decision, digest).await
}

pub async fn sweep(state: &AppState) -> Result<(), AppError> {
    if !state.config.agents.enabled {
        return Ok(());
    }
    schedule_due(state).await?;
    recover_leases(state).await?;
    delivery::recover(state).await?;
    privacy_sweep(state).await?;
    let now = now();
    let (depth, oldest) = repo::queue(&mut connection(state).await?, now).await?;
    metrics::agent_queue(depth, oldest.map_or(0, |due| now.saturating_sub(due)));
    if state.config.agents.dispatch {
        delivery::dispatch(state).await?;
    }
    Ok(())
}

async fn schedule_due(state: &AppState) -> Result<(), AppError> {
    let candidates = repo::due_definitions(&mut connection(state).await?, now()).await?;
    for candidate in candidates {
        let mut tx = transaction(state, candidate.tenant_id).await?;
        let Some(mut current) = repo::definition(&mut tx, candidate.id).await? else {
            continue;
        };
        let now = now();
        let Some(due) = current
            .next_due
            .filter(|due| *due <= now && current.paused == 0)
        else {
            continue;
        };
        let settings: Settings = decode(&current.data)?;
        let (zone, time) = schedule::parse(&settings.timezone, settings.daily_at.as_deref())?;
        current.next_due = time
            .map(|time| schedule::next_due(zone, time, now))
            .transpose()?;
        repo::update_definition(&mut tx, &current).await?;
        let mut queued = false;
        if owner_active(&mut tx, &current.scope()).await? {
            let occurrence = schedule::occurrence(zone, due)?;
            let row = RunRow::new(&current, now, due, Uuid::new_v4().to_string())?;
            queued = repo::insert_run(&mut tx, &row, Some(&occurrence)).await?;
        }
        tx.commit().await.map_err(db_err)?;
        if queued {
            metrics::agent_event("scheduled", 0, 0, 0);
        }
    }
    Ok(())
}

async fn recover_leases(state: &AppState) -> Result<(), AppError> {
    let candidates = repo::recoverable(&mut connection(state).await?, now()).await?;
    for candidate in candidates {
        let mut tx = transaction(state, candidate.tenant_id).await?;
        let Some(mut row) = repo::run(&mut tx, candidate.id).await? else {
            continue;
        };
        let now = now();
        if row.status != "running" || row.lease_until.is_none_or(|end| end > now) {
            continue;
        }
        let event = finish_failure(&mut tx, &mut row, now, "lease_expired", true).await?;
        tx.commit().await.map_err(db_err)?;
        metrics::agent_event(event, 0, 0, 0);
    }
    Ok(())
}

async fn privacy_sweep(state: &AppState) -> Result<(), AppError> {
    let candidates = repo::privacy_due(&mut connection(state).await?, now()).await?;
    for candidate in candidates {
        let data: RunData = decode(&candidate.data)?;
        let next = if data.answer.is_some() {
            match recheck(state, &candidate, &data).await {
                Ok(()) => now() + PRIVACY_SECONDS,
                Err(error) if is_revocation(&error) => {
                    invalidate(state, &candidate).await?;
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else {
            i64::MAX
        };
        let mut tx = transaction(state, candidate.tenant_id).await?;
        let Some(mut row) = repo::run(&mut tx, candidate.id).await? else {
            continue;
        };
        if row.due_at == candidate.due_at && row.status == candidate.status {
            row.due_at = next;
            repo::update_run(&mut tx, &row).await?;
        }
        tx.commit().await.map_err(db_err)?;
    }
    Ok(())
}

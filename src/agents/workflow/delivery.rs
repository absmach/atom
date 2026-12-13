use super::*;
use crate::agents::contract::Preview;
use lettre::{
    message::{header::ContentType, Mailbox},
    AsyncTransport, Message,
};
use std::time::Duration;

const SUBJECT: &str = "Your document digest";
const SMTP_TIMEOUT: Duration = Duration::from_secs(20);
const UNCERTAIN_AFTER: i64 = 60;

pub(super) fn make_action(
    row: &RunRow,
    data: &RunData,
    recipient: String,
    now: i64,
) -> Result<ActionRow, AppError> {
    let id = Uuid::new_v4();
    let mut preview = Preview {
        recipient,
        subject: SUBJECT.into(),
        body: data.answer.clone().ok_or_else(delegation_changed)?,
        digest: String::new(),
        expires_at: now + APPROVAL_SECONDS,
        action_id: id,
    };
    preview.digest = digest(row, data, &preview)?;
    Ok(ActionRow {
        id,
        run_id: row.id,
        status: "awaiting_approval".into(),
        expires_at: preview.expires_at,
        updated_at: now,
        data: encode(&ActionData {
            tenant_id: row.tenant_id,
            owner_id: row.owner_id,
            agent_id: row.agent_id,
            version: row.version,
            digest: preview.digest.clone(),
            preview: Some(preview),
            ..Default::default()
        })?,
    })
}

fn digest(row: &RunRow, data: &RunData, preview: &Preview) -> Result<String, AppError> {
    let payload = encode(&(
        "atom.agents.document_digest.smtp.v1",
        row.tenant_id,
        row.owner_id,
        row.agent_id,
        row.version,
        row.id,
        preview.action_id,
        preview.expires_at,
        &preview.recipient,
        &preview.subject,
        &preview.body,
        &data.source_ids,
        &data.source_stamps,
        &data.chunks,
        &data.citations,
    ))?;
    Ok(hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        payload.as_bytes(),
    )))
}

fn exact_preview(row: &RunRow, data: &RunData, action: &ActionRow) -> Result<Preview, AppError> {
    let record: ActionData = decode(&action.data)?;
    let preview = record.preview.ok_or_else(consent_changed)?;
    if record.tenant_id != row.tenant_id
        || record.owner_id != row.owner_id
        || record.agent_id != row.agent_id
        || record.version != row.version
        || preview.action_id != action.id
        || preview.expires_at != action.expires_at
        || data.answer.as_deref() != Some(preview.body.as_str())
        || preview.digest != record.digest
        || preview.digest != digest(row, data, &preview)?
    {
        return Err(consent_changed());
    }
    Ok(preview)
}

fn consent_changed() -> AppError {
    AppError::conflict("email approval is no longer current")
}

pub(super) async fn decide(
    state: &AppState,
    scope: &Scope,
    id: Uuid,
    decision: &str,
    digest: &str,
) -> Result<(), AppError> {
    if !matches!(decision, "approve" | "reject" | "cancel") {
        return Err(AppError::bad_request("unknown digest decision"));
    }
    if decision != "cancel"
        && (digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(AppError::bad_request("an email preview digest is required"));
    }
    if decision == "approve" {
        let snapshot = {
            let mut conn = connection(state).await?;
            require_owner(&mut conn, scope).await?;
            owned_run(&mut conn, scope, id).await?
        };
        if snapshot.status != "awaiting_approval" {
            return Err(consent_changed());
        }
        let data: RunData = decode(&snapshot.data)?;
        if let Err(error) = recheck(state, &snapshot, &data).await {
            if is_revocation(&error) {
                invalidate(state, &snapshot).await?;
            }
            return Err(error);
        }
    }
    let mut tx = transaction(state, scope.tenant_id).await?;
    require_owner(&mut tx, scope).await?;
    let mut row = owned_run(&mut tx, scope, id).await?;
    let action = repo::action(&mut tx, row.id).await?;
    let now = now();
    if decision == "cancel" {
        if !matches!(
            row.status.as_str(),
            "queued" | "running" | "awaiting_approval" | "approved"
        ) {
            return Err(AppError::conflict(
                "this digest run can no longer be cancelled",
            ));
        }
        row.stop("cancelled");
        let mut data: RunData = decode(&row.data)?;
        data.redact();
        row.data = encode(&data)?;
        row.due_at = i64::MAX;
        repo::finish_attempt(&mut tx, &row, "cancelled").await?;
        repo::update_run(&mut tx, &row).await?;
        if let Some(mut action) = action {
            let mut action_data: ActionData = decode(&action.data)?;
            action_data.preview = None;
            action.data = encode(&action_data)?;
            transition_action(&mut tx, &mut action, "cancelled", now).await?;
        }
        tx.commit().await.map_err(db_err)?;
        metrics::agent_event("cancelled", 0, 0, 0);
        return Ok(());
    }
    let mut action = action.ok_or_else(consent_changed)?;
    if row.status != "awaiting_approval" || action.status != "awaiting_approval" {
        return Err(consent_changed());
    }
    let data: RunData = decode(&row.data)?;
    let preview = exact_preview(&row, &data, &action)?;
    if preview.digest != digest {
        return Err(consent_changed());
    }
    if action.expires_at <= now {
        finish_action(&mut tx, &mut row, &mut action, "expired", now, None).await?;
        tx.commit().await.map_err(db_err)?;
        metrics::agent_event("expired", 0, 0, 0);
        return Err(consent_changed());
    }

    let status = if decision == "approve" {
        if live_definition(&mut tx, &row).await?.is_none()
            || repo::mailbox(&mut tx, scope).await?.as_deref() != Some(preview.recipient.as_str())
        {
            return Err(consent_changed());
        }
        let mut consent: ActionData = decode(&action.data)?;
        consent.approved_by = Some(scope.owner_id);
        consent.approved_at = Some(now);
        action.data = encode(&consent)?;
        "approved"
    } else {
        "rejected"
    };
    finish_action(&mut tx, &mut row, &mut action, status, now, None).await?;
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event(status, 0, 0, 0);
    Ok(())
}

async fn transition_action(
    tx: &mut DbTransaction<'_>,
    action: &mut ActionRow,
    status: &str,
    now: i64,
) -> Result<(), AppError> {
    action.status = status.into();
    action.updated_at = now;
    repo::update_action(tx, action).await
}

async fn finish_action(
    tx: &mut DbTransaction<'_>,
    row: &mut RunRow,
    action: &mut ActionRow,
    status: &str,
    now: i64,
    error: Option<&str>,
) -> Result<(), AppError> {
    if let Some(error) = error {
        let mut data: RunData = decode(&row.data)?;
        data.error = Some(error.into());
        row.data = encode(&data)?;
    }
    row.stop(status);
    transition_action(tx, action, status, now).await?;
    repo::update_run(tx, row).await
}

pub(super) async fn recover(state: &AppState) -> Result<(), AppError> {
    let now = now();
    for (selection, cutoff) in [
        (repo::ActionSelection::Expired, now),
        (repo::ActionSelection::Uncertain, now - UNCERTAIN_AFTER),
    ] {
        let candidates =
            repo::action_candidates(&mut connection(state).await?, selection, cutoff).await?;
        for candidate in candidates {
            recover_one(state, candidate, cutoff).await?;
        }
    }
    Ok(())
}

async fn recover_one(state: &AppState, candidate: ActionRow, cutoff: i64) -> Result<(), AppError> {
    let Some(row) = repo::run(&mut connection(state).await?, candidate.run_id).await? else {
        return Ok(());
    };
    let mut tx = transaction(state, row.tenant_id).await?;
    let Some(mut row) = repo::run(&mut tx, row.id).await? else {
        return Ok(());
    };
    let Some(mut action) = repo::action(&mut tx, row.id).await? else {
        return Ok(());
    };
    if action.id != candidate.id || action.status != candidate.status || row.status != action.status
    {
        return Ok(());
    }
    let (status, error) = match action.status.as_str() {
        "approved" | "awaiting_approval" if action.expires_at <= cutoff => ("expired", None),
        "dispatching" if action.updated_at <= cutoff => {
            ("outcome_unknown", Some("smtp_outcome_unknown"))
        }
        _ => return Ok(()),
    };
    finish_action(&mut tx, &mut row, &mut action, status, now(), error).await?;
    tx.commit().await.map_err(db_err)?;
    metrics::agent_event(status, 0, 0, 0);
    Ok(())
}

struct Dispatch {
    row: RunRow,
    action_id: Uuid,
    claimed_at: i64,
    preview: Preview,
}

impl Dispatch {
    fn matches(&self, action: &ActionRow) -> bool {
        action.id == self.action_id
            && action.status == "dispatching"
            && action.updated_at == self.claimed_at
    }
}

async fn claim_dispatch(
    state: &AppState,
    candidate: &ActionRow,
) -> Result<Option<Dispatch>, AppError> {
    if !state.config.agents.dispatch {
        return Ok(None);
    }
    let Some(snapshot) = repo::run(&mut connection(state).await?, candidate.run_id).await? else {
        return Ok(None);
    };
    if snapshot.status != "approved" {
        return Ok(None);
    }
    let data: RunData = decode(&snapshot.data)?;
    if let Err(error) = recheck(state, &snapshot, &data).await {
        if is_revocation(&error) {
            invalidate(state, &snapshot).await?;
            return Ok(None);
        }
        return Err(error);
    }

    let mut tx = transaction(state, snapshot.tenant_id).await?;
    let Some(mut row) = repo::run(&mut tx, snapshot.id).await? else {
        return Ok(None);
    };
    let Some(mut action) = repo::action(&mut tx, row.id).await? else {
        return Ok(None);
    };
    let now = now();
    if row.status != "approved"
        || action.status != "approved"
        || action.id != candidate.id
        || action.expires_at <= now
        || live_definition(&mut tx, &row).await?.is_none()
    {
        return Ok(None);
    }
    let data: RunData = decode(&row.data)?;
    let preview = exact_preview(&row, &data, &action)?;
    let consent: ActionData = decode(&action.data)?;
    if consent.approved_by != Some(row.owner_id)
        || consent
            .approved_at
            .is_none_or(|approved_at| approved_at > now || approved_at >= action.expires_at)
    {
        return Err(consent_changed());
    }
    if repo::mailbox(&mut tx, &row.scope()).await?.as_deref() != Some(preview.recipient.as_str()) {
        finish_action(
            &mut tx,
            &mut row,
            &mut action,
            "failed",
            now,
            Some("recipient_changed"),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        metrics::agent_event("dispatch_blocked", 0, 0, 0);
        return Ok(None);
    }

    // The one-way transition consumes approval before any external I/O.
    // Recovery classifies an abandoned dispatch as unknown and never requeues it.
    finish_action(&mut tx, &mut row, &mut action, "dispatching", now, None).await?;
    tx.commit().await.map_err(db_err)?;
    tracing::info!(run_id=%row.id, action_id=%action.id, request_id=%data.request_id, "digest email dispatch claimed");
    metrics::agent_event("dispatching", 0, 0, 0);
    Ok(Some(Dispatch {
        row,
        action_id: action.id,
        claimed_at: now,
        preview,
    }))
}

async fn check_dispatch(state: &AppState, dispatch: &Dispatch) -> Result<(), AppError> {
    if !state.config.agents.dispatch {
        return Err(consent_changed());
    }
    let data: RunData = decode(&dispatch.row.data)?;
    recheck(state, &dispatch.row, &data).await?;
    let mut conn = connection(state).await?;
    let action = repo::action(&mut conn, dispatch.row.id)
        .await?
        .ok_or_else(consent_changed)?;
    let now = now();
    if !dispatch.matches(&action)
        || action.expires_at <= now
        || dispatch.claimed_at.saturating_add(UNCERTAIN_AFTER) <= now
        || exact_preview(&dispatch.row, &data, &action)?.digest != dispatch.preview.digest
        || live_definition(&mut conn, &dispatch.row).await?.is_none()
        || repo::mailbox(&mut conn, &dispatch.row.scope())
            .await?
            .as_deref()
            != Some(dispatch.preview.recipient.as_str())
    {
        return Err(consent_changed());
    }
    Ok(())
}

async fn persist_outcome(
    state: &AppState,
    dispatch: &Dispatch,
    status: &'static str,
    error: Option<&'static str>,
) -> Result<(), AppError> {
    let mut tx = transaction(state, dispatch.row.tenant_id).await?;
    let Some(mut row) = repo::run(&mut tx, dispatch.row.id).await? else {
        return Ok(());
    };
    let Some(mut action) = repo::action(&mut tx, row.id).await? else {
        return Ok(());
    };
    if row.status != "dispatching" || !dispatch.matches(&action) {
        return Ok(());
    }
    finish_action(&mut tx, &mut row, &mut action, status, now(), error).await?;
    tx.commit().await.map_err(db_err)?;
    tracing::info!(run_id=%row.id, action_id=%action.id, outcome=status, "digest email dispatch finished");
    metrics::agent_event(status, 0, 0, 0);
    Ok(())
}

pub(super) async fn dispatch(state: &AppState) -> Result<(), AppError> {
    let candidates = repo::action_candidates(
        &mut connection(state).await?,
        repo::ActionSelection::Approved,
        now(),
    )
    .await?;
    for candidate in candidates {
        let Some(dispatch) = claim_dispatch(state, &candidate).await? else {
            continue;
        };
        let (status, error) = send(state, &dispatch).await;
        persist_outcome(state, &dispatch, status, error).await?;
        // A sweep makes at most one SMTP call, including slow endpoints.
        break;
    }
    Ok(())
}

async fn send(state: &AppState, dispatch: &Dispatch) -> (&'static str, Option<&'static str>) {
    let Some(smtp) = &state.config.smtp else {
        return ("failed", Some("smtp_unavailable"));
    };
    let Ok(from) = smtp.from.parse::<Mailbox>() else {
        return ("failed", Some("smtp_unavailable"));
    };
    let Ok(recipient) = dispatch.preview.recipient.parse::<lettre::Address>() else {
        return ("failed", Some("recipient_invalid"));
    };
    let Ok(message) = Message::builder()
        .from(from)
        .to(Mailbox::new(None, recipient))
        .message_id(Some(format!("<{}@atom.invalid>", dispatch.action_id)))
        .subject(&dispatch.preview.subject)
        .header(ContentType::TEXT_PLAIN)
        .body(dispatch.preview.body.clone())
    else {
        return ("failed", Some("smtp_unavailable"));
    };
    let Ok(transport) = crate::mail::build_transport(smtp) else {
        return ("failed", Some("smtp_unavailable"));
    };
    if check_dispatch(state, dispatch).await.is_err() {
        return ("failed", Some("dispatch_blocked"));
    }
    match tokio::time::timeout(SMTP_TIMEOUT, transport.send(message)).await {
        Ok(Ok(_)) => ("accepted", None),
        Ok(Err(error)) if error.is_transient() || error.is_permanent() => {
            ("failed", Some("smtp_rejected"))
        }
        // Network and protocol failures may arrive after DATA reached the
        // server. The absence of an acknowledgment cannot authorize a retry.
        Ok(Err(_)) | Err(_) => ("outcome_unknown", Some("smtp_outcome_unknown")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_digest_binds_recipient_body_owner_version_and_expiry() {
        let owner_id = Uuid::new_v4();
        let definition = DefinitionRow {
            id: Uuid::new_v4(),
            tenant_id: Uuid::new_v4(),
            owner_id,
            version: 1,
            paused: 0,
            next_due: None,
            data: String::new(),
        };
        let mut run = RunRow::new(&definition, 1, 1, "test".into()).unwrap();
        let data = RunData {
            answer: Some("Submit by 15 January".into()),
            ..Default::default()
        };
        let action = make_action(&run, &data, "owner@example.test".into(), 1).unwrap();
        let preview = exact_preview(&run, &data, &action).unwrap();
        let mut modified = preview.clone();
        modified.body.push('.');
        assert_ne!(digest(&run, &data, &modified).unwrap(), preview.digest);
        modified = preview.clone();
        modified.recipient = "other@example.test".into();
        assert_ne!(digest(&run, &data, &modified).unwrap(), preview.digest);
        modified = preview.clone();
        modified.expires_at += 1;
        assert_ne!(digest(&run, &data, &modified).unwrap(), preview.digest);
        run.version += 1;
        assert!(exact_preview(&run, &data, &action).is_err());
        run.version -= 1;
        run.owner_id = Uuid::new_v4();
        assert!(exact_preview(&run, &data, &action).is_err());
    }
}

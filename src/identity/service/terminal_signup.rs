use super::*;
use rand::Rng;
use serde::Serialize;

use crate::models::session::{CompleteTerminalSignupRequest, VerifyTerminalSignupRequest};

const CODE_TTL_SECS: i64 = 600;
const RESEND_DELAY_SECS: i64 = 60;
const MAX_ATTEMPTS: i32 = 5;

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Verification {
    New { proof: String },
    TerminalAccount,
    PlatformAccount,
}

pub(crate) async fn issue_terminal_signup_code(
    pool: &Database,
    cfg: &Config,
    email: &str,
) -> Result<Uuid, AppError> {
    let email = normalize_email(email)?;
    let id = Uuid::new_v4();
    let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
    let hash = hash_secret(code.as_bytes())?;
    let now = Utc::now().timestamp();
    let mut tx = pool.begin().await.map_err(db_err)?;
    if !storage::issue_terminal_signup(
        &mut tx,
        &email,
        id,
        &hash,
        now,
        now + CODE_TTL_SECS,
        now - RESEND_DELAY_SECS,
    )
    .await?
    {
        return Err(AppError::rate_limited(
            "request another code in a minute",
            RESEND_DELAY_SECS as u64,
        ));
    }
    tx.commit().await.map_err(db_err)?;

    if let Err(err) = mail::send_templated_email(
        cfg,
        mail::EmailTemplate::TerminalSignupCode,
        &email,
        "",
        &[("code", &code)],
    )
    .await
    {
        tracing::warn!(challenge_id = %id, error = ?err, "terminal signup SMTP request failed");
        let mut tx = pool.begin().await.map_err(db_err)?;
        storage::delete_terminal_signup(&mut tx, id, false, 0).await?;
        tx.commit().await.map_err(db_err)?;
        return Err(AppError::service_unavailable(
            "verification email could not be sent",
        ));
    }
    Ok(id)
}

pub(crate) async fn verify_terminal_signup_code(
    pool: &Database,
    req: VerifyTerminalSignupRequest,
) -> Result<Verification, AppError> {
    if req.code.len() != 6 || !req.code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_code());
    }
    let now = Utc::now().timestamp();
    let mut tx = pool.begin().await.map_err(db_err)?;
    let attempt = storage::charge_terminal_signup(&mut tx, req.challenge_id, now, MAX_ATTEMPTS)
        .await?
        .ok_or_else(invalid_code)?;
    tx.commit().await.map_err(db_err)?;
    if !verify_secret(req.code.as_bytes(), &attempt.secret_hash) {
        return Err(invalid_code());
    }

    let (_, _, proof) = new_secret_token("atomt");
    let proof_hash = hash_secret(proof.as_bytes())?;
    let now = Utc::now().timestamp();
    let mut tx = pool.begin().await.map_err(db_err)?;
    if !storage::accept_terminal_signup(
        &mut tx,
        req.challenge_id,
        &proof_hash,
        now,
        now + CODE_TTL_SECS,
    )
    .await?
    {
        return Err(invalid_code());
    }
    let owner = storage::owner_terminal_signup(&mut tx, &attempt.email).await?;
    if attempt.original_owner.is_some()
        && attempt.original_owner != owner.as_ref().map(|owner| owner.entity_id)
    {
        return Err(invalid_code());
    }
    let Some(owner) = owner else {
        tx.commit().await.map_err(db_err)?;
        return Ok(Verification::New { proof });
    };
    let status = if storage::is_terminal_member(&mut tx, owner.entity_id).await? {
        storage::verify_canonical_email(&mut tx, owner.email_id)
            .await
            .map_err(db_err)?;
        Verification::TerminalAccount
    } else {
        Verification::PlatformAccount
    };
    storage::delete_terminal_signup(&mut tx, req.challenge_id, true, now).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(status)
}

pub(crate) async fn complete_terminal_signup(
    pool: &Database,
    cfg: &Config,
    req: CompleteTerminalSignupRequest,
) -> Result<(), AppError> {
    let attempt = storage::proof_terminal_signup(pool, req.challenge_id, Utc::now().timestamp())
        .await?
        .ok_or_else(invalid_code)?;
    if !verify_secret(req.proof.as_bytes(), &attempt.secret_hash) {
        return Err(invalid_code());
    }
    let prepared = prepare_signup_human(SignupRequest {
        name: req.name,
        email: attempt.email,
        password: req.password,
        attributes: Value::Null,
    })?;
    let mut tx = pool.begin().await.map_err(db_err)?;
    if !storage::delete_terminal_signup(&mut tx, req.challenge_id, true, Utc::now().timestamp())
        .await?
    {
        return Err(invalid_code());
    }
    write_signup_human(&mut tx, &prepared, true).await?;
    storage::verify_canonical_email(&mut tx, prepared.email_id)
        .await
        .map_err(db_err)?;
    commit_signup(pool, cfg, tx, &prepared).await
}

fn invalid_code() -> AppError {
    AppError::bad_request("invalid or expired signup code")
}

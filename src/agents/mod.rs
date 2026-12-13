//! Opt-in Document digest. Only the native runtime writes job and action state.
pub mod contract;
mod handlers;
pub mod knowledge;
pub mod workflow;

pub(crate) use handlers::router;

use crate::{
    config::{env_bool_default, SmtpConfig, SmtpTls, StorageConfig},
    state::AppState,
};
use anyhow::{ensure, Context};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct AgentConfig {
    pub enabled: bool,
    pub dispatch: bool,
    pub pgvector: bool,
    pub credential_id: Option<Uuid>,
    pub model: String,
    pub input_micros_per_million: i64,
    pub output_micros_per_million: i64,
}

fn positive(name: &str, default: Option<i64>) -> anyhow::Result<i64> {
    let value = match std::env::var(name) {
        Ok(raw) => raw.parse().with_context(|| format!("invalid {name}"))?,
        Err(std::env::VarError::NotPresent) => {
            default.with_context(|| format!("missing {name}"))?
        }
        Err(err) => return Err(err.into()),
    };
    ensure!((1..=1_000_000_000).contains(&value), "{name} out of range");
    Ok(value)
}

impl AgentConfig {
    pub(crate) fn from_env(
        storage: &StorageConfig,
        smtp: Option<&SmtpConfig>,
    ) -> anyhow::Result<Self> {
        if !env_bool_default("ATOM_AGENTS_ENABLED", false)? {
            // Keep the dedicated key out of general-purpose APIs during rollback.
            return Ok(Self {
                credential_id: std::env::var("ATOM_AGENT_CREDENTIAL_ID")
                    .ok()
                    .and_then(|id| id.parse().ok()),
                ..Self::default()
            });
        }
        ensure!(
            storage.enabled()
                && storage
                    .allowed_types
                    .iter()
                    .any(|t| matches!(t.as_str(), "text/plain" | "text/markdown")),
            "agents require storage and text/plain or text/markdown in ATOM_FILE_ALLOWED_TYPES"
        );
        let credential_id: Uuid = std::env::var("ATOM_AGENT_CREDENTIAL_ID")
            .context("missing ATOM_AGENT_CREDENTIAL_ID")?
            .parse()
            .context("invalid ATOM_AGENT_CREDENTIAL_ID")?;
        ensure!(!credential_id.is_nil(), "invalid agent credential ID");
        let dispatch = env_bool_default("ATOM_AGENT_DISPATCH_ENABLED", false)?;
        if dispatch {
            let s = smtp.context("agent dispatch requires SMTP")?;
            ensure!(
                s.tls != SmtpTls::None
                    || matches!(s.host.as_str(), "127.0.0.1" | "localhost" | "::1"),
                "agent dispatch requires TLS outside loopback"
            );
        }
        let model = match std::env::var("ATOM_AGENT_MODEL") {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => "deterministic".into(),
            Err(err) => return Err(err.into()),
        };
        let (input, output) = match model.as_str() {
            "deterministic" => (0, 0),
            "gpt-4o-mini" => {
                let input = positive("ATOM_AGENT_INPUT_MICROS_PER_MILLION", None)?;
                let output = positive("ATOM_AGENT_OUTPUT_MICROS_PER_MILLION", None)?;
                let limit = positive("ATOM_AGENT_MAX_COST_MICROS", Some(1536))?;
                ensure!(
                    8192 * input + 512 * output <= limit * 1_000_000,
                    "agent model token limit exceeds per-attempt budget"
                );
                (input, output)
            }
            _ => anyhow::bail!("unsupported ATOM_AGENT_MODEL"),
        };
        Ok(Self {
            enabled: true,
            dispatch,
            pgvector: env_bool_default("ATOM_AGENT_PGVECTOR", false)?,
            credential_id: Some(credential_id),
            model,
            input_micros_per_million: input,
            output_micros_per_million: output,
        })
    }
}

/// Cancel between sweeps. Let the runtime drain an in-flight send, leaving a
/// durable dispatching record for recovery if the process dies during SMTP.
pub(crate) fn spawn(
    state: AppState,
    stop: CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    if !state.config.agents.enabled {
        return None;
    }
    Some(tokio::spawn(async move {
        let mut wake = tokio::time::interval(Duration::from_secs(2));
        wake.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut clean = tokio::time::interval(Duration::from_secs(60));
        clean.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Fair polling prevents a slow SMTP or maintenance operation from
        // continuously winning the next tick. Check shutdown between sweeps.
        while !stop.is_cancelled() {
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = clean.tick() => {
                    if knowledge::cleanup(&state).await.is_err() {
                        tracing::warn!("agent chunk cleanup failed");
                    }
                }
                _ = wake.tick() => {
                    if workflow::sweep(&state).await.is_err() {
                        tracing::warn!("agent recovery sweep failed");
                    }
                }
            }
        }
    }))
}

use super::super::contract::{Chunk, Citation, Definition, Preview, Run, Scope};
use crate::{agents::knowledge::SourceStamp, error::AppError};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use uuid::Uuid;

pub(super) const MAX_ATTEMPTS: i64 = 3;
pub(super) const LEASE_SECONDS: i64 = 90;
pub(super) const APPROVAL_SECONDS: i64 = 3600;
pub(super) const PRIVACY_SECONDS: i64 = 300;
pub(super) const BATCH: i64 = 16;
pub(super) const HISTORY_LIMIT: i64 = 100;
pub(super) const MAX_INPUT_TOKENS: u32 = 8192;
pub(super) const MAX_OUTPUT_TOKENS: u32 = 512;
pub(super) const MAX_PASSAGES: usize = 6;
pub(super) const MAX_PASSAGE_BYTES: usize = 800;

#[derive(sqlx::FromRow)]
pub(super) struct DefinitionRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub owner_id: Uuid,
    pub version: i64,
    pub paused: i32,
    pub next_due: Option<i64>,
    pub data: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Settings {
    pub purpose: String,
    pub source_ids: Vec<Uuid>,
    pub preference: String,
    pub timezone: String,
    pub daily_at: Option<String>,
    pub model: String,
}

impl DefinitionRow {
    pub fn scope(&self) -> Scope {
        Scope {
            tenant_id: self.tenant_id,
            owner_id: self.owner_id,
        }
    }

    pub fn view(self) -> Result<Definition, AppError> {
        let settings: Settings = decode(&self.data)?;
        Ok(Definition {
            id: self.id,
            version: self.version,
            paused: self.paused != 0,
            next_due: self.next_due,
            purpose: settings.purpose,
            source_ids: settings.source_ids,
            preference: settings.preference,
            timezone: settings.timezone,
            daily_at: settings.daily_at,
            model: settings.model,
        })
    }

    pub fn permits(&self, run: &RunRow) -> bool {
        self.paused == 0
            && self.id == run.agent_id
            && self.version == run.version
            && self.tenant_id == run.tenant_id
            && self.owner_id == run.owner_id
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct RunRow {
    pub id: Uuid,
    pub agent_id: Uuid,
    pub tenant_id: Uuid,
    pub owner_id: Uuid,
    pub version: i64,
    pub status: String,
    pub created_at: i64,
    pub due_at: i64,
    pub attempts: i64,
    pub fence: i64,
    pub lease_until: Option<i64>,
    pub credential_id: Option<Uuid>,
    pub data: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct RunData {
    pub request_id: String,
    pub source_ids: Vec<Uuid>,
    pub source_stamps: Vec<SourceStamp>,
    pub chunks: Vec<Chunk>,
    pub answer: Option<String>,
    pub citations: Vec<Citation>,
    pub error: Option<String>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cost_micros: i64,
}

impl RunData {
    pub fn redact(&mut self) {
        self.source_ids.clear();
        self.source_stamps.clear();
        self.chunks.clear();
        self.answer = None;
        self.citations.clear();
    }
}

impl RunRow {
    pub fn new(
        definition: &DefinitionRow,
        now: i64,
        due_at: i64,
        request_id: String,
    ) -> Result<Self, AppError> {
        Ok(Self {
            id: Uuid::new_v4(),
            agent_id: definition.id,
            tenant_id: definition.tenant_id,
            owner_id: definition.owner_id,
            version: definition.version,
            status: "queued".into(),
            created_at: now,
            due_at,
            attempts: 0,
            fence: 0,
            lease_until: None,
            credential_id: None,
            data: encode(&RunData {
                request_id,
                ..Default::default()
            })?,
        })
    }

    pub fn scope(&self) -> Scope {
        Scope {
            tenant_id: self.tenant_id,
            owner_id: self.owner_id,
        }
    }

    pub fn view(&self, data: RunData, preview: Option<Preview>) -> Run {
        Run {
            id: self.id,
            agent_id: self.agent_id,
            version: self.version,
            status: self.status.clone(),
            created_at: self.created_at,
            attempts: self.attempts,
            answer: data.answer,
            citations: data.citations,
            preview,
            error: data.error,
            input_tokens: data.input_tokens,
            output_tokens: data.output_tokens,
            cost_micros: data.cost_micros,
        }
    }

    pub fn stop(&mut self, status: &str) {
        self.status = status.into();
        self.lease_until = None;
        self.credential_id = None;
    }

    pub fn lease_matches(&self, credential_id: Uuid, fence: i64, now: i64) -> bool {
        self.status == "running"
            && self.fence == fence
            && self.credential_id == Some(credential_id)
            && self.lease_until.is_some_and(|until| until > now)
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct ActionRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub status: String,
    pub expires_at: i64,
    pub updated_at: i64,
    pub data: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ActionData {
    pub tenant_id: Uuid,
    pub owner_id: Uuid,
    pub agent_id: Uuid,
    pub version: i64,
    pub preview: Option<Preview>,
    pub digest: String,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<i64>,
}

pub(super) fn encode<T: Serialize>(value: &T) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|error| AppError::Internal(error.into()))
}

pub(super) fn decode<T: DeserializeOwned>(value: &str) -> Result<T, AppError> {
    serde_json::from_str(value).map_err(|error| AppError::Internal(error.into()))
}

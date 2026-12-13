//! Shared v1 wire types. Identity and delivery fields never come from model output.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub tenant_id: Uuid,
    pub owner_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub purpose: String,
    pub source_ids: Vec<Uuid>,
    #[serde(default)]
    pub preference: String,
    pub timezone: String,
    pub daily_at: Option<String>,
    pub expected_version: Option<i64>,
    #[serde(default)]
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub id: Uuid,
    pub version: i64,
    pub paused: bool,
    pub purpose: String,
    pub source_ids: Vec<Uuid>,
    pub preference: String,
    pub timezone: String,
    pub daily_at: Option<String>,
    pub next_due: Option<i64>,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub source_id: Uuid,
    pub revision: i64,
    pub sha256: String,
    pub start: i64,
    pub end: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub source_id: Uuid,
    pub revision: i64,
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub run_id: Uuid,
    pub fence: i64,
    pub request_id: String,
    pub purpose: String,
    pub preference: String,
    pub chunks: Vec<Chunk>,
    pub model: String,
    pub max_input_tokens: u32,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub run_id: Uuid,
    pub fence: i64,
    pub answer: String,
    pub citations: Vec<Citation>,
    pub input_tokens: u32,
    pub output_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fail {
    pub run_id: Uuid,
    pub fence: i64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub recipient: String,
    pub subject: String,
    pub body: String,
    pub digest: String,
    pub expires_at: i64,
    pub action_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub id: Uuid,
    pub agent_id: Uuid,
    pub version: i64,
    pub status: String,
    pub created_at: i64,
    pub attempts: i64,
    pub answer: Option<String>,
    pub citations: Vec<Citation>,
    pub preview: Option<Preview>,
    pub error: Option<String>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cost_micros: i64,
}

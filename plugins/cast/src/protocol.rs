//! DTOs and actions for the `cast` (CI builds, builders, logs & secrets) app.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSummary {
    pub id: String,
    #[serde(default)]
    pub forge: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub name: String,
    pub full_name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub poll_interval: u64,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTrigger {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub manual: bool,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunSummary {
    pub id: String,
    #[serde(default)]
    pub number: Option<i64>,
    #[serde(default)]
    pub repo_id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub pr_number: Option<i64>,
    pub status: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub eval_log_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub trigger: Option<RunTrigger>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPublication {
    pub id: String,
    #[serde(default)]
    pub target_cache: String,
    #[serde(default)]
    pub pin_name: Option<String>,
    pub status: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub next_attempt_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalWarning {
    #[serde(default)]
    pub level: String,
    pub message: String,
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactItem {
    pub name: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub download_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDetail {
    pub id: String,
    pub run_id: String,
    pub attr: String,
    #[serde(default)]
    pub source_attr: Option<String>,
    #[serde(default)]
    pub recipe: Option<String>,
    #[serde(default)]
    pub system: String,
    pub status: String,
    #[serde(default)]
    pub cached: bool,
    #[serde(default)]
    pub builder: Option<String>,
    #[serde(default)]
    pub drv_path: Option<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
    #[serde(default)]
    pub publications: Vec<JobPublication>,
    #[serde(default)]
    pub artifacts: Vec<ArtifactItem>,
    #[serde(default)]
    pub pin: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub log_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub warnings: Vec<EvalWarning>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunDetail {
    pub run: RunSummary,
    #[serde(default)]
    pub jobs: Vec<JobDetail>,
    #[serde(default)]
    pub eval_warnings: Vec<EvalWarning>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderSummary {
    pub id: String,
    pub name: String,
    pub address: String,
    pub user: String,
    pub jobs: u32,
    pub speed: u32,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub systems: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub host_key: String,
    #[serde(default)]
    pub last_check: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemAssignment {
    #[serde(default)]
    pub id: String,
    pub system: String,
    pub builder_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRecord {
    pub system: String,
    pub status: String,
    pub ready: bool,
    pub current: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildersState {
    pub builders: Vec<BuilderSummary>,
    pub systems: Vec<SystemAssignment>,
    #[serde(default)]
    pub capabilities: BTreeMap<String, BTreeMap<String, CapabilityRecord>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStatus {
    pub name: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default = "default_true")]
    pub saved: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CastOverview {
    pub repos: Vec<RepoSummary>,
    pub runs: Vec<RunSummary>,
    pub readyz: ReadyzInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderInput {
    pub name: String,
    pub address: String,
    pub user: String,
    pub jobs: u32,
    pub speed: u32,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub systems: Vec<String>,
    #[serde(default)]
    pub host_key: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerRunReq {
    pub repo: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSecretReq {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub repo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSystemReq {
    pub builder_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum LogStreamEvent {
    Reset { offset: usize, truncated: bool },
    Data { chunk: String },
    Done,
    Error { error: String },
}

//! DTOs, status normalization, and input validators for the `cast` plugin.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_SYSTEMS: &[&str] = &["x86_64-linux", "aarch64-linux", "riscv64-linux"];

pub const DAEMON_SECRET_FIELDS: &[(&str, &str)] = &[
    ("bank-token", "bank token that may push to every cache"),
    ("pin-token", "pin token of bank.bresilla.com"),
];

pub fn normalize_status(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "queued" | "pending" => "queued",
        "evaluating" => "evaluating",
        "building" => "building",
        "running" => "running",
        "publishing" | "uploading" => "publishing",
        "succeeded" => "succeeded",
        "cached" => "cached",
        "failed" => "failed",
        "cancelled" | "canceled" => "cancelled",
        _ => "skipped",
    }
    .to_owned()
}

pub fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "queued" | "evaluating" | "building" | "running" | "publishing"
    )
}

pub fn is_valid_identifier(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

pub fn is_valid_builder_name(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn is_valid_system(raw: &str) -> bool {
    let Some((arch, os)) = raw.split_once('-') else {
        return false;
    };
    !arch.is_empty()
        && !os.is_empty()
        && arch
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && os.bytes().all(|c| c.is_ascii_lowercase())
}

pub fn is_valid_address(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 253
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b':' | b'-'))
}

pub fn is_valid_branch(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-'))
}

pub fn is_valid_features(raw: &str) -> bool {
    raw.len() <= 200
        && raw
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b',' | b'-'))
}

pub fn is_valid_host_key(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 2 {
        return false;
    }
    matches!(parts[0], "ssh-ed25519" | "ssh-rsa")
        && (20..=800).contains(&parts[1].len())
        && parts[1]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
}

pub fn is_valid_git_url(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 320 || raw.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .or_else(|| raw.strip_prefix("ssh://"))
    {
        return (3..=300).contains(&rest.len())
            && rest.bytes().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        b'.' | b'_' | b'~' | b':' | b'@' | b'%' | b'/' | b'+' | b'-'
                    )
            });
    }
    if let Some((left, path)) = raw.split_once(':')
        && let Some((user, host)) = left.split_once('@')
    {
        return !user.is_empty()
            && !host.is_empty()
            && (1..=300).contains(&path.len())
            && user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            && path.bytes().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'~' | b'/' | b'+' | b'-')
            });
    }
    false
}

pub fn parse_repo_owner_name_from_url(url: &str) -> Option<(String, String)> {
    let cleaned = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let after = if let Some((_, rest)) = cleaned.split_once("://") {
        rest.split_once('/').map(|(_, p)| p)?
    } else if let Some((_, path)) = cleaned.split_once(':') {
        path
    } else {
        return None;
    };
    let parts: Vec<&str> = after.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        Some((
            parts[parts.len() - 2].to_owned(),
            parts[parts.len() - 1].to_owned(),
        ))
    } else {
        None
    }
}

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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueRunEntry {
    pub repo: RepoSummary,
    pub detail: RunDetail,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueuesState {
    #[serde(default)]
    pub active_runs: Vec<QueueRunEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResultEntry {
    pub text: String,
    pub at: String,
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
    #[serde(default)]
    pub default_systems: Vec<String>,
    #[serde(default)]
    pub check_results: BTreeMap<String, CheckResultEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderInspectResult {
    #[serde(default)]
    pub package_system: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonSecretStatus {
    pub name: String,
    pub label: String,
    pub saved: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutDaemonSecretsReq {
    pub values: BTreeMap<String, String>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRulesTrigger {
    #[serde(default)]
    pub mode: String,
    #[serde(default = "default_true")]
    pub manual: bool,
    #[serde(default)]
    pub branches: Vec<String>,
    #[serde(default)]
    pub branches_ignore: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub tags_ignore: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub paths_ignore: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRulesCache {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub pin: bool,
    #[serde(default)]
    pub pin_name: String,
    #[serde(default)]
    pub no_pin: Vec<String>,
    #[serde(default)]
    pub rules: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRulesConfig {
    #[serde(default)]
    pub trigger: RepoRulesTrigger,
    #[serde(default)]
    pub flake_dir: String,
    #[serde(default)]
    pub attribute: String,
    #[serde(default)]
    pub lock_file: String,
    #[serde(default)]
    pub cache: RepoRulesCache,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RepoSettingsPayload {
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub config: RepoRulesConfig,
    #[serde(default)]
    pub effective: Option<serde_json::Value>,
    #[serde(default)]
    pub allowed_caches: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CastOverview {
    pub repos: Vec<RepoSummary>,
    pub runs: Vec<RunSummary>,
    pub readyz: ReadyzInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddRepoReq {
    pub url: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub poll_interval: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleRepoReq {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetRepoCachesReq {
    pub caches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetRunPriorityReq {
    pub priority: i32,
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
pub struct ProbeBuilderReq {
    pub system: String,
    #[serde(default)]
    pub emulated_on: Option<String>,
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

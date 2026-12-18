//! DTOs, status normalization, and input validators for the `cast` plugin.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_SYSTEMS: &[&str] = &["x86_64-linux", "aarch64-linux", "riscv64-linux"];

pub const DISCOVERY_ROOTS: &[&str] = &[
    "packages",
    "checks",
    "hydraJobs",
    "nixosConfigurations",
    "darwinConfigurations",
    "formatter",
    "devShells",
];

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
        "reused" => "reused",
        "failed" => "failed",
        "cancelled" | "canceled" => "cancelled",
        "interrupted" => "interrupted",
        "unneeded" => "unneeded",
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

pub fn is_valid_secret_name(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_uppercase()
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

pub fn parse_secret_refs(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| c == ',' || c == '\n' || c.is_whitespace()) {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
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
    split_repo(after).map(|(owner, name)| (owner.to_owned(), name.to_owned()))
}

pub fn split_repo(full: &str) -> Option<(&str, &str)> {
    let (owner, name) = full.rsplit_once('/')?;
    (owner.len() <= 200 && full.split('/').all(halo_core::format::validate_segment))
        .then_some((owner, name))
}

pub fn repo_path(full: &str) -> Option<String> {
    use halo_protocol::routes::encode_segment;
    let _ = split_repo(full)?;
    Some(
        full.split('/')
            .map(encode_segment)
            .collect::<Vec<_>>()
            .join("/"),
    )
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
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default_priority: Option<i32>,
    #[serde(default)]
    pub build_timeout_secs: Option<i64>,
    #[serde(default)]
    pub eval_timeout_secs: Option<i64>,
    #[serde(default)]
    pub max_concurrent_jobs: Option<i32>,
    #[serde(default)]
    pub retention_run_age_secs: Option<i64>,
    #[serde(default)]
    pub retention_runs_per_repo: Option<i32>,
    #[serde(default)]
    pub credentials_ref: Option<String>,
    #[serde(default)]
    pub latest_tag: Option<String>,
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
    pub parent_run_id: Option<String>,
    #[serde(default)]
    pub attempt: i32,
    #[serde(default)]
    pub repo_id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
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
    pub files: u64,
    #[serde(default)]
    pub nix_linked: bool,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub download_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReusedFrom {
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub log_id: Option<String>,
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
    pub reused_from: Option<ReusedFrom>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueBuilderStatus {
    pub name: String,
    #[serde(default)]
    pub systems: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub draining: bool,
    #[serde(default)]
    pub max_jobs: usize,
    #[serde(default)]
    pub active_jobs: usize,
    #[serde(default)]
    pub free_slots: usize,
    #[serde(default)]
    pub last_check: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub reachable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueuesState {
    #[serde(default)]
    pub active_runs: Vec<QueueRunEntry>,
    #[serde(default)]
    pub builders: Vec<QueueBuilderStatus>,
    #[serde(default)]
    pub publications: Vec<PublicationEntry>,
    #[serde(default)]
    pub eval_count: usize,
    #[serde(default)]
    pub build_queued: usize,
    #[serde(default)]
    pub build_running: usize,
    #[serde(default)]
    pub publish_pending: usize,
    #[serde(default)]
    pub publish_failed: usize,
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
    pub draining: bool,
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
    pub policies: BTreeMap<String, BuilderPolicy>,
    #[serde(default)]
    pub default_systems: Vec<String>,
    #[serde(default)]
    pub check_results: BTreeMap<String, CheckResultEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostkeyCandidateResult {
    #[serde(default)]
    pub builder: String,
    #[serde(default)]
    pub candidate: String,
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderProfile {
    #[serde(default)]
    pub package_system: Option<String>,
    #[serde(default)]
    pub nix_version: Option<String>,
    #[serde(default)]
    pub cores: Option<u32>,
    #[serde(default)]
    pub max_jobs: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderInventory {
    #[serde(default)]
    pub processors_total: Option<u32>,
    #[serde(default)]
    pub processors_online: Option<u32>,
    #[serde(default)]
    pub memory_total_bytes: Option<u64>,
    #[serde(default)]
    pub memory_available_bytes: Option<u64>,
    #[serde(default)]
    pub store_total_bytes: Option<u64>,
    #[serde(default)]
    pub store_free_bytes: Option<u64>,
    #[serde(default)]
    pub store_used_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderCacheStats {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub limit_bytes: u64,
    #[serde(default)]
    pub entries: u64,
    #[serde(default)]
    pub evicted_entries: u64,
    #[serde(default)]
    pub evicted_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderInspectResult {
    #[serde(default)]
    pub package_system: Option<String>,
    #[serde(default)]
    pub profile: BuilderProfile,
    #[serde(default)]
    pub inventory: BuilderInventory,
    #[serde(default)]
    pub caches: Vec<BuilderCacheStats>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderPolicy {
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub slots: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonSecretStatus {
    pub name: String,
    pub label: String,
    pub saved: bool,
    #[serde(default)]
    pub updated_at: Option<String>,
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
    pub refs: Vec<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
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
    pub discovery: Vec<String>,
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
    pub lua_override: bool,
    #[serde(default)]
    pub effective_source: String,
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
    pub refs: Vec<String>,
    #[serde(default)]
    pub repo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSystemReq {
    pub builder_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchRunReq {
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub attributes: Vec<String>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub force_rebuild: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerRepoReq {
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub attributes: Vec<String>,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub force_rebuild: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRepoReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(
        default,
        alias = "poll_interval",
        skip_serializing_if = "Option::is_none"
    )]
    pub poll_interval_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials_ref: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forge: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_priority: Option<Option<i32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_timeout_secs: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_timeout_secs: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_jobs: Option<Option<i32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_run_age_secs: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_runs_per_repo: Option<Option<i32>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartRunReq {
    #[serde(default)]
    pub failed_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchSecretReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerRefReq {
    pub kind: String,
    pub r#ref: String,
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManifestJobEntry {
    #[serde(default)]
    pub attr: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub candidates: Vec<String>,
    #[serde(default)]
    pub alias_of: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeInputNode {
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub rev: Option<String>,
    #[serde(default)]
    pub nar_hash: Option<String>,
    #[serde(default)]
    pub last_modified: Option<i64>,
    #[serde(default)]
    pub direct: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManifestInputLock {
    #[serde(default)]
    pub recipe: Option<String>,
    #[serde(default)]
    pub flake_dir: String,
    #[serde(default)]
    pub lock_file: String,
    #[serde(default)]
    pub lock_sha256: Option<String>,
    #[serde(default)]
    pub nodes: BTreeMap<String, FlakeInputNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunManifest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub lock_sha256: Option<String>,
    #[serde(default)]
    pub disallowed_caches: Vec<String>,
    #[serde(default)]
    pub empty_reason: Option<String>,
    #[serde(default)]
    pub jobs: Vec<ManifestJobEntry>,
    #[serde(default)]
    pub inputs: Vec<ManifestInputLock>,
    #[serde(default)]
    pub raw: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobAttempt {
    pub id: String,
    #[serde(default)]
    pub ordinal: u32,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub builder: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptObservation {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub authorized: bool,
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub seen_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinClaim {
    pub key: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub cache: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub pin_name: Option<String>,
    #[serde(default)]
    pub store_path: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferPinReq {
    pub repo: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CastMetrics {
    pub available: bool,
    #[serde(default)]
    pub runs_total: u64,
    #[serde(default)]
    pub runs_by_status: BTreeMap<String, u64>,
    #[serde(default)]
    pub jobs_total: u64,
    #[serde(default)]
    pub jobs_by_status: BTreeMap<String, u64>,
    #[serde(default)]
    pub publish_queue_pending: u64,
    #[serde(default)]
    pub s3_storage_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedEvent {
    #[serde(default)]
    pub seq: Option<String>,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum LogStreamEvent {
    Reset { offset: usize, truncated: bool },
    Data { chunk: String },
    Done,
    Error { error: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRefItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub commit_oid: String,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub latest_run_id: Option<String>,
    #[serde(default)]
    pub latest_run_status: Option<String>,
    #[serde(default)]
    pub latest_run_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRefsPage {
    #[serde(default)]
    pub items: Vec<RepoRefItem>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeInputChange {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub from_rev: Option<String>,
    #[serde(default)]
    pub to_rev: Option<String>,
    #[serde(default)]
    pub from_nar_hash: Option<String>,
    #[serde(default)]
    pub to_nar_hash: Option<String>,
    #[serde(default)]
    pub from_last_modified: Option<i64>,
    #[serde(default)]
    pub to_last_modified: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FlakeInputDiff {
    #[serde(default)]
    pub added: Vec<serde_json::Value>,
    #[serde(default)]
    pub removed: Vec<serde_json::Value>,
    #[serde(default)]
    pub changed: Vec<FlakeInputChange>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FlakeInputsSnapshot {
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub previous_run_id: Option<String>,
    #[serde(default)]
    pub inputs: BTreeMap<String, FlakeInputNode>,
    #[serde(default)]
    pub diff: Option<FlakeInputDiff>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoOutputItem {
    #[serde(default)]
    pub job_id: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub attr: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub drv_path: Option<String>,
    #[serde(default)]
    pub out_path: Option<String>,
    #[serde(default)]
    pub last_status: String,
    #[serde(default)]
    pub cache_status: String,
    #[serde(default)]
    pub last_duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoOutputsPage {
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub items: Vec<RepoOutputItem>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleEntry {
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cron: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub last_run_id: Option<String>,
    #[serde(default)]
    pub last_run_status: Option<String>,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default)]
    pub next_fire_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCompareSummary {
    #[serde(default)]
    pub regressions: usize,
    #[serde(default)]
    pub fixes: usize,
    #[serde(default)]
    pub still_failing: usize,
    #[serde(default)]
    pub unchanged: usize,
    #[serde(default)]
    pub added: usize,
    #[serde(default)]
    pub removed: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCompareJob {
    #[serde(default)]
    pub attr: String,
    #[serde(default)]
    pub system: Option<String>,
    #[serde(default)]
    pub change: String,
    #[serde(default)]
    pub from_job_id: Option<String>,
    #[serde(default)]
    pub to_job_id: Option<String>,
    #[serde(default)]
    pub from_status: Option<String>,
    #[serde(default)]
    pub to_status: Option<String>,
    #[serde(default)]
    pub from_duration_ms: Option<i64>,
    #[serde(default)]
    pub to_duration_ms: Option<i64>,
    #[serde(default)]
    pub duration_delta_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunCompareResult {
    pub from: RunSummary,
    pub to: RunSummary,
    #[serde(default)]
    pub summary: RunCompareSummary,
    #[serde(default)]
    pub jobs: Vec<RunCompareJob>,
    #[serde(default)]
    pub flake_inputs: FlakeInputDiff,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProvenanceRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub job_id: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub out_path: String,
    #[serde(default)]
    pub subject_digest: String,
    #[serde(default)]
    pub predicate_type: String,
    #[serde(default)]
    pub signer_key_id: Option<String>,
    #[serde(default)]
    pub bank_referrer_digest: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub envelope: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProvenanceList {
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub records: Vec<ProvenanceRecord>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProvenanceVerifyReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProvenanceVerifyResult {
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub subject_digest: Option<String>,
    #[serde(default)]
    pub predicate_type: Option<String>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub job_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub attr: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub target_cache: String,
    #[serde(default)]
    pub pin_name: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub next_attempt_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationsPage {
    #[serde(default)]
    pub items: Vec<PublicationEntry>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryFailedPublicationsReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogSearchMatch {
    #[serde(default)]
    pub line: usize,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogSearchResponse {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub total_matches: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub matches: Vec<LogSearchMatch>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyticsTotals {
    #[serde(default)]
    pub runs: usize,
    #[serde(default)]
    pub runs_succeeded: usize,
    #[serde(default)]
    pub runs_failed: usize,
    #[serde(default)]
    pub runs_cancelled: usize,
    #[serde(default)]
    pub jobs: usize,
    #[serde(default)]
    pub jobs_succeeded: usize,
    #[serde(default)]
    pub jobs_cached: usize,
    #[serde(default)]
    pub jobs_failed: usize,
    #[serde(default)]
    pub jobs_reused: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyticsDuration {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub avg_ms: Option<i64>,
    #[serde(default)]
    pub p50_ms: Option<i64>,
    #[serde(default)]
    pub p95_ms: Option<i64>,
    #[serde(default)]
    pub min_ms: Option<i64>,
    #[serde(default)]
    pub max_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsCacheHitRates {
    #[serde(default)]
    pub total_jobs: usize,
    #[serde(default)]
    pub cached_jobs: usize,
    #[serde(default)]
    pub reused_jobs: usize,
    #[serde(default)]
    pub nix_cache_hit_rate: f64,
    #[serde(default)]
    pub reuse_hit_rate: f64,
    #[serde(default)]
    pub action_cache_entries: usize,
    #[serde(default)]
    pub action_cache_hits: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsFlakyJob {
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub attr: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub pass_count: usize,
    #[serde(default)]
    pub fail_count: usize,
    #[serde(default)]
    pub same_commit_flips: usize,
    #[serde(default)]
    pub status_transitions: usize,
    #[serde(default)]
    pub flake_rate: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsDailyTrend {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub succeeded: usize,
    #[serde(default)]
    pub failed: usize,
    #[serde(default)]
    pub cancelled: usize,
    #[serde(default)]
    pub pass_rate: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsBuilderStat {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub jobs_total: usize,
    #[serde(default)]
    pub jobs_succeeded: usize,
    #[serde(default)]
    pub jobs_failed: usize,
    #[serde(default)]
    pub avg_duration_ms: Option<i64>,
    #[serde(default)]
    pub active_jobs: usize,
    #[serde(default)]
    pub max_jobs: usize,
    #[serde(default)]
    pub utilization: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CastAnalytics {
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub window_days: u64,
    #[serde(default)]
    pub totals: AnalyticsTotals,
    #[serde(default)]
    pub daily_trends: Vec<AnalyticsDailyTrend>,
    #[serde(default)]
    pub duration_ms: AnalyticsDuration,
    #[serde(default)]
    pub cache_hit_rates: AnalyticsCacheHitRates,
    #[serde(default)]
    pub flaky_jobs: Vec<AnalyticsFlakyJob>,
    #[serde(default)]
    pub builders: Vec<AnalyticsBuilderStat>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CastTokenItem {
    #[serde(default)]
    pub jti: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub scopes: serde_json::Value,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub issued_by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCastTokenReq {
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validity: Option<String>,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub trigger: Vec<String>,
    #[serde(default)]
    pub control: Vec<String>,
    #[serde(default)]
    pub register: Vec<String>,
    #[serde(default)]
    pub exec: Vec<String>,
    #[serde(default)]
    pub allow_exec: bool,
    #[serde(default)]
    pub repo_admin: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CreatedCastToken {
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub jti: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub alg: String,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcReq {
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcReport {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub runs: usize,
    #[serde(default)]
    pub logs: usize,
    #[serde(default)]
    pub directories: usize,
    #[serde(default)]
    pub feed: usize,
    #[serde(default)]
    pub artifacts: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastWebhookItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub has_secret: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCastWebhookReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub url: String,
    #[serde(default)]
    pub format: String,
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCastWebhookReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WebhookDeliveryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub webhook_id: String,
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub status_code: Option<i32>,
    #[serde(default)]
    pub response_body: Option<String>,
    #[serde(default)]
    pub attempts: i32,
    #[serde(default)]
    pub succeeded: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub delivered_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WebhookDeliveriesPage {
    #[serde(default)]
    pub items: Vec<WebhookDeliveryItem>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub has_more: bool,
}

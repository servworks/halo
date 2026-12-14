//! DTOs and actions for the `silo` (S3 object storage) app.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketSummary {
    pub name: String,
    #[serde(default)]
    pub owner_sub: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub objects: Option<u64>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub public_read: bool,
    #[serde(default)]
    pub anonymous: Option<String>,
    #[serde(default)]
    pub versioning: Option<String>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
}

/// Lifecycle rule preserving multipart abort, noncurrent version, tag, size, and date fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleRule {
    pub id: String,
    #[serde(default)]
    pub prefix: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noncurrent_expiry_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abort_incomplete_multipart_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_size_greater_than: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_size_less_than: Option<u64>,
    #[serde(default)]
    pub filter_tags: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorsRule {
    #[serde(default)]
    pub origins: Vec<String>,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub max_age_seconds: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub arn: String,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketConfig {
    pub name: String,
    pub versioning: String,
    pub public_read: bool,
    #[serde(default)]
    pub anonymous: String,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub objects: u64,
    #[serde(default)]
    pub encryption: String,
    #[serde(default)]
    pub object_lock_enabled: bool,
    #[serde(default)]
    pub default_retention: Option<String>,
    #[serde(default)]
    pub lifecycle_rules: Vec<LifecycleRule>,
    #[serde(default)]
    pub cors_rules: Vec<CorsRule>,
    #[serde(default)]
    pub event_rules: Vec<EventRule>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectEntry {
    pub key: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default = "default_true")]
    pub is_latest: bool,
    #[serde(default)]
    pub is_delete_marker: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectListResult {
    pub bucket: String,
    pub prefix: String,
    pub entries: Vec<ObjectEntry>,
    #[serde(default)]
    pub next_continuation_token: Option<String>,
    #[serde(default)]
    pub is_truncated: bool,
    #[serde(default)]
    pub versions: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectStat {
    pub bucket: String,
    pub key: String,
    pub size_bytes: u64,
    pub content_type: String,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub storage_class: Option<String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLink {
    pub url: String,
    pub expires_at: i64,
    pub ttl_seconds: u64,
    pub method: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerNodeInfo {
    pub endpoint: String,
    pub state: String,
    pub uptime: String,
    pub version: String,
    pub drives_online: u32,
    pub drives_offline: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInfo {
    pub endpoint: String,
    pub path: String,
    pub state: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub healing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolInfo {
    pub id: u32,
    pub cmdline: String,
    pub status: String,
    pub availability: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub decommission_status: String,
    pub rebalance_status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannerSummary {
    pub health: String,
    pub enabled: bool,
    pub freshness: String,
    pub current_cycle: u64,
    pub active_scans: u64,
    pub queued_scans: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdpProvider {
    pub name: String,
    pub r#type: String,
    pub enabled: bool,
    pub endpoint: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClusterInfo {
    pub mode: String,
    pub status: String,
    #[serde(default)]
    pub deployment_id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    pub servers_online: u32,
    pub servers_offline: u32,
    pub drives_online: u32,
    pub drives_offline: u32,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub buckets: usize,
    pub objects: u64,
    #[serde(default)]
    pub servers: Vec<ServerNodeInfo>,
    #[serde(default)]
    pub disks: Vec<DiskInfo>,
    #[serde(default)]
    pub pools: Vec<PoolInfo>,
    #[serde(default)]
    pub scanner: Option<ScannerSummary>,
    #[serde(default)]
    pub idp_providers: Vec<IdpProvider>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3KeySummary {
    pub access_key_id: String,
    #[serde(default)]
    pub owner_sub: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_at: Option<i64>,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub last_used_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedAccessKey {
    pub access_key_id: String,
    pub secret_access_key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiloClusterStatus {
    pub readyz: ReadyzInfo,
    pub bucket_count: usize,
    pub total_used_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiloOverview {
    pub buckets: Vec<BucketSummary>,
    pub cluster: SiloClusterStatus,
    #[serde(default)]
    pub public_s3_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBucketReq {
    pub name: String,
    #[serde(default)]
    pub public_read: bool,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub versioning: bool,
    #[serde(default)]
    pub object_lock: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateBucketReq {
    #[serde(default)]
    pub public_read: Option<bool>,
    #[serde(default)]
    pub anonymous: Option<String>,
    #[serde(default)]
    pub quota_bytes: Option<Option<u64>>,
    #[serde(default)]
    pub versioning: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAccessKeyReq {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub access_key: Option<String>,
    #[serde(default)]
    pub secret_key: Option<String>,
    #[serde(default)]
    pub expiry: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignReq {
    pub bucket: String,
    pub key: String,
    #[serde(default = "default_get")]
    pub method: String,
    #[serde(default = "default_share_ttl")]
    pub ttl_seconds: u64,
}

fn default_get() -> String {
    "GET".to_owned()
}

const fn default_share_ttl() -> u64 {
    3600
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeleteReq {
    pub keys: Vec<String>,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default)]
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateFolderReq {
    #[serde(default)]
    pub prefix: String,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectTagsReq {
    pub key: String,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyObjectReq {
    pub key: String,
    pub dest_bucket: String,
    pub dest_key: String,
    #[serde(default)]
    pub move_object: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecyclePutReq {
    pub rules: Vec<LifecycleRule>,
}

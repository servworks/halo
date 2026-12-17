//! DTOs and actions for the `bank` (Nix binary cache, pins, tokens, artifacts, LFS & OCI) app.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SYSTEMS: [&str; 3] = ["x86_64-linux", "aarch64-linux", "riscv64-linux"];
pub const VALIDITIES: [&str; 3] = ["30d", "1y", "5y"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathRetentionState {
    Pinned,
    Needed,
    Kept,
    Unpinned,
    New,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheSummary {
    pub name: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub is_public: bool,
    #[serde(default)]
    pub path_count: u64,
    #[serde(default)]
    pub total_size_bytes: u64,
    #[serde(default)]
    pub pin_count: u64,
    #[serde(default)]
    pub unpinned_count: u64,
    #[serde(default)]
    pub newest_push: Option<String>,
    #[serde(default)]
    pub pruned: bool,
    #[serde(default)]
    pub oci_count: u64,
    #[serde(default)]
    pub artifact_count: u64,
    #[serde(default)]
    pub release_count: u64,
    #[serde(default)]
    pub lfs_count: u64,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub deduplicated_bytes: u64,
    #[serde(default)]
    pub retention_period: Option<i32>,
    #[serde(default)]
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheRetentionConfig {
    Global,
    Period(u32),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheConfigInfo {
    #[serde(default)]
    pub substituter_endpoint: Option<String>,
    #[serde(default)]
    pub api_endpoint: Option<String>,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub is_public: bool,
    #[serde(default)]
    pub store_dir: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub upstream_cache_key_names: Vec<String>,
    #[serde(default)]
    pub retention_period: Option<CacheRetentionConfig>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorePathItem {
    pub store_path: String,
    pub hash: String,
    pub name: String,
    #[serde(default)]
    pub nar_size_bytes: u64,
    #[serde(default)]
    pub created_at: String,
    pub state: Option<PathRetentionState>,
    #[serde(default)]
    pub held_by_pins: Vec<String>,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub download_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorePathDetail {
    pub cache: String,
    pub store_path: String,
    pub hash: String,
    pub name: String,
    #[serde(default)]
    pub nar_hash: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub deriver: Option<String>,
    #[serde(default)]
    pub sigs: Vec<String>,
    #[serde(default)]
    pub ca: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_accessed_at: Option<String>,
    #[serde(default)]
    pub nar_size: u64,
    #[serde(default)]
    pub compressed_size: u64,
    #[serde(default)]
    pub compression: String,
    #[serde(default)]
    pub num_chunks: u64,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub referrers: Vec<String>,
    #[serde(default)]
    pub held_by_pins: Vec<String>,
    #[serde(default)]
    pub raw_narinfo: Option<String>,
    #[serde(default)]
    pub is_public: bool,
    #[serde(default)]
    pub closure_count: u64,
    #[serde(default)]
    pub closure_size_bytes: u64,
    #[serde(default)]
    pub chunk_sharing_count: u64,
    #[serde(default)]
    pub download_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalPathHit {
    pub cache: String,
    pub store_path: String,
    pub hash: String,
    pub name: String,
    #[serde(default)]
    pub nar_size_bytes: u64,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub is_public: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinEntry {
    pub name: String,
    pub store_path: String,
    #[serde(default)]
    pub cache: String,
    #[serde(default)]
    pub caches: Vec<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub closure_count: u64,
    #[serde(default)]
    pub broken: bool,
    #[serde(default)]
    pub nar_size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedToken {
    pub id: String,
    #[serde(default)]
    pub cache: String,
    pub sub: String,
    pub access: String,
    #[serde(default)]
    pub validity: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(default)]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedBankToken {
    pub id: String,
    pub token: String,
    pub sub: String,
    pub cache: String,
    pub access: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStorageOverview {
    pub stored_bytes: u64,
    pub valid_chunks: u64,
    pub deleted_chunks: u64,
    pub free_disk_bytes: u64,
    pub gc_running: bool,
    #[serde(default)]
    pub gc_last: String,
    #[serde(default)]
    pub pin_token_set: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopPathEntry {
    pub cache: String,
    pub store_path: String,
    pub name: String,
    pub hash: String,
    pub nar_size_bytes: u64,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAnalytics {
    pub uncompressed_nar_bytes: u64,
    pub compressed_chunk_bytes: u64,
    pub blob_bytes: u64,
    pub artifact_bytes: u64,
    pub oci_bytes: u64,
    pub lfs_bytes: u64,
    #[serde(default)]
    pub top_paths: Vec<TopPathEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BankMetricsSnapshot {
    pub uptime_secs: u64,
    pub http_2xx: u64,
    pub http_3xx: u64,
    pub http_4xx: u64,
    pub http_5xx: u64,
    pub caches_total: u64,
    pub blobs_total: u64,
    pub artifacts_total: u64,
    pub revoked_tokens_total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneSamplePath {
    pub cache: String,
    pub store_path: String,
    pub nar_size_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrunePreviewResult {
    pub cache: Option<String>,
    pub count: usize,
    pub reclaimable_bytes: u64,
    #[serde(default)]
    pub sample_paths: Vec<PruneSamplePath>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinTokenStatus {
    pub configured: bool,
    #[serde(default)]
    pub masked: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathListResult {
    pub items: Vec<StorePathItem>,
    pub total: usize,
    pub page: usize,
    pub total_pages: usize,
    #[serde(default)]
    pub counts: BTreeMap<String, usize>,
    #[serde(default)]
    pub systems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactEntry {
    pub cache: String,
    pub path: String,
    #[serde(default)]
    pub kind: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub blake3: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub metadata: serde_json::Value,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub immutable: bool,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub yank_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchArtifactReq {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immutable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yanked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yank_reason: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciRepoSummary {
    #[serde(default)]
    pub cache: String,
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub manifest_count: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub latest_created_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciManifestEntry {
    pub digest: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub layer_count: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub subject_digest: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub download_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciRepoDetail {
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub manifests: Vec<OciManifestEntry>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciCacheListing {
    pub repos: Vec<OciRepoDetail>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciReferrerItem {
    pub digest: String,
    pub media_type: String,
    #[serde(default)]
    pub artifact_type: Option<String>,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub annotations: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciAttestationItem {
    pub referrer_digest: String,
    #[serde(default)]
    pub artifact_type: String,
    #[serde(default)]
    pub payload_type: Option<String>,
    #[serde(default)]
    pub statement: serde_json::Value,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub verification_status: String,
    #[serde(default)]
    pub verification_detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciManifestInspect {
    pub repo: String,
    pub reference: String,
    pub digest: String,
    pub media_type: String,
    pub manifest_json: serde_json::Value,
    #[serde(default)]
    pub referrers: Vec<OciReferrerItem>,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub attestations: Vec<OciAttestationItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub tag: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub blake3: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub immutable: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub yank_reason: Option<String>,
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseVersionSummary {
    pub version: String,
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub asset_count: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub yanked_count: u64,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseChannelRef {
    pub channel: String,
    pub target: String,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRepoView {
    pub repo: String,
    #[serde(default)]
    pub refs: Vec<ReleaseChannelRef>,
    #[serde(default)]
    pub releases: BTreeMap<String, Vec<ReleaseAsset>>,
    #[serde(default)]
    pub versions: Vec<ReleaseVersionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutReleaseRefReq {
    pub repo: String,
    pub channel: String,
    pub target: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsOverview {
    pub enabled: bool,
    pub object_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsObjectEntry {
    pub repo: String,
    pub oid: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub download_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsCacheListing {
    pub repos: Vec<String>,
    pub objects: Vec<LfsObjectEntry>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BankSshKeyItem {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBankSshKeyReq {
    pub name: String,
    pub public_key: String,
    #[serde(default)]
    pub admin: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BankOverview {
    pub caches: Vec<CacheSummary>,
    pub pins: Vec<PinEntry>,
    pub storage: CacheStorageOverview,
    pub artifacts: Vec<ArtifactEntry>,
    pub oci_repos: Vec<OciRepoSummary>,
    pub lfs: LfsOverview,
    pub readyz: ReadyzInfo,
    #[serde(default)]
    pub analytics: StorageAnalytics,
    #[serde(default)]
    pub metrics: Option<BankMetricsSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCacheReq {
    pub name: String,
    #[serde(default)]
    pub is_public: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_period: Option<CacheRetentionConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCacheReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_public: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_cache_key_names: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_period: Option<CacheRetentionConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<Option<u64>>,
    #[serde(default)]
    pub rotate_keypair: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReq {
    #[serde(default)]
    pub cache: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkDeletePathsReq {
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkDeletePinsReq {
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutPinReq {
    pub cache: String,
    pub name: String,
    pub store_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBankTokenReq {
    pub cache: String,
    pub sub: String,
    pub access: String,
    pub validity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alg: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeJtiReq {
    pub jti: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateBankTokenReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alg: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcRunEntry {
    pub id: i64,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub cache_name: Option<String>,
    #[serde(default)]
    pub objects_deleted: i64,
    #[serde(default)]
    pub blobs_deleted: i64,
    #[serde(default)]
    pub chunks_deleted: i64,
    #[serde(default)]
    pub bytes_reclaimed: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheUpstreamItem {
    pub id: i64,
    pub url: String,
    #[serde(default)]
    pub public_keys: Vec<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub pull_through: bool,
    #[serde(default)]
    pub mirror_mode: String,
    #[serde(default)]
    pub hits: i64,
    #[serde(default)]
    pub misses: i64,
    #[serde(default)]
    pub errors: i64,
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateUpstreamReq {
    pub url: String,
    #[serde(default)]
    pub public_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_through: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_mode: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateUpstreamReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_through: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_mode: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrewarmUpstreamReq {
    pub store_paths: Vec<String>,
    #[serde(default)]
    pub include_closure: bool,
}

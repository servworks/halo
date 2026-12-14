//! DTOs and actions for the `bank` (Nix binary cache, pins, artifacts, LFS & OCI) app.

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
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciRepoSummary {
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub manifest_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsOverview {
    pub enabled: bool,
    pub object_count: u64,
    pub total_bytes: u64,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCacheReq {
    pub name: String,
    #[serde(default)]
    pub is_public: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCacheReq {
    pub is_public: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReq {
    #[serde(default)]
    pub cache: Option<String>,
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
}

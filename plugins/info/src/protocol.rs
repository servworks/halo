//! DTOs and actions for the `info` (hive, nest & dump status) app.

use halo_protocol::StatusTone;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const HOSTS: [&str; 2] = ["hive", "nest"];
pub const STALE_SEC: i64 = 15 * 60;
pub const LIVE_STALE_SEC: i64 = 3 * 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewLayout {
    #[default]
    Machine,
    Function,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemInfo {
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub available: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Vitals {
    #[serde(default)]
    pub uptime: Option<u64>,
    #[serde(default)]
    pub load: Vec<f64>,
    #[serde(default)]
    pub cpus: Option<u32>,
    #[serde(default)]
    pub temp: Option<f64>,
    #[serde(default)]
    pub kernel: Option<String>,
    #[serde(default)]
    pub mem: Option<MemInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedUnit {
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub sub: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageUnit {
    #[serde(rename = "Id", default)]
    pub id: Option<String>,
    #[serde(rename = "Description", default)]
    pub description: Option<String>,
    #[serde(rename = "ActiveState", default)]
    pub active_state: Option<String>,
    #[serde(rename = "SubState", default)]
    pub sub_state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerServiceInfo {
    #[serde(rename = "ActiveState", default)]
    pub active_state: Option<String>,
    #[serde(rename = "Result", default)]
    pub result: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerEntry {
    #[serde(default)]
    pub activates: Option<String>,
    #[serde(default)]
    pub machine: Option<String>,
    #[serde(default)]
    pub last: Option<i64>,
    #[serde(default)]
    pub next: Option<i64>,
    #[serde(default)]
    pub service: Option<TimerServiceInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerEntry {
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub sub: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainerStat {
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(rename = "NRestarts", default)]
    pub n_restarts: Option<serde_json::Value>,
    #[serde(rename = "ActiveEnterTimestamp", default)]
    pub active_enter_timestamp: Option<serde_json::Value>,
    #[serde(rename = "MemoryCurrent", default)]
    pub memory_current: Option<serde_json::Value>,
    #[serde(rename = "MemoryPeak", default)]
    pub memory_peak: Option<serde_json::Value>,
    #[serde(rename = "CPUUsageNSec", default)]
    pub cpu_usage_nsec: Option<serde_json::Value>,
    #[serde(rename = "TasksCurrent", default)]
    pub tasks_current: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CertEntry {
    pub name: String,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub until: Option<i64>,
    #[serde(default)]
    pub code: Option<u16>,
    #[serde(default)]
    pub took: Option<f64>,
    #[serde(default)]
    pub issuer: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheChunkStat {
    pub state: String,
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheItemStat {
    pub name: String,
    #[serde(default)]
    pub objects: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub newest: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcLogLine {
    pub at: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheWeekStat {
    #[serde(default)]
    pub objects: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheNarStat {
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub unheld: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    #[serde(default)]
    pub chunks: Vec<CacheChunkStat>,
    #[serde(default)]
    pub caches: Vec<CacheItemStat>,
    #[serde(default)]
    pub gc: Vec<GcLogLine>,
    #[serde(default)]
    pub week: Option<CacheWeekStat>,
    #[serde(default)]
    pub nars: Option<CacheNarStat>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NixStoreReport {
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub paths: Option<u64>,
    #[serde(default)]
    pub gc: Vec<GcLogLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskEntry {
    pub target: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub used: u64,
    #[serde(default)]
    pub avail: u64,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaidEntry {
    pub name: String,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub degraded: Option<String>,
    #[serde(default)]
    pub sync: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SmartEntry {
    pub dev: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usb: Option<bool>,
    #[serde(default)]
    pub passed: Option<bool>,
    #[serde(default)]
    pub temp: Option<f64>,
    #[serde(default)]
    pub used: Option<f64>,
    #[serde(default)]
    pub hours: Option<u64>,
    #[serde(default)]
    pub media_errors: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtrfsErrorEntry {
    pub mount: String,
    #[serde(default)]
    pub mounted: Option<bool>,
    #[serde(default)]
    pub errors: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrubEntry {
    pub mount: String,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupsReport {
    #[serde(default)]
    pub snapshots: Vec<String>,
    #[serde(default)]
    pub taken: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostReport {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub slow_at: Option<i64>,
    #[serde(default)]
    pub live: Option<bool>,
    #[serde(default)]
    pub vitals: Option<Vitals>,
    #[serde(default)]
    pub failed: Vec<FailedUnit>,
    #[serde(default)]
    pub units: Vec<StorageUnit>,
    #[serde(default)]
    pub timers: Vec<TimerEntry>,
    #[serde(default)]
    pub inner_timers: Vec<TimerEntry>,
    #[serde(default)]
    pub containers: Vec<ContainerEntry>,
    #[serde(default)]
    pub container_stats: Vec<ContainerStat>,
    #[serde(default)]
    pub certs: Vec<CertEntry>,
    #[serde(default)]
    pub cache_stats: Option<CacheStats>,
    #[serde(default)]
    pub nix_store: Option<NixStoreReport>,
    #[serde(default)]
    pub disks: Vec<DiskEntry>,
    #[serde(default)]
    pub raid: Vec<RaidEntry>,
    #[serde(default)]
    pub smart: Vec<SmartEntry>,
    #[serde(default)]
    pub btrfs_errors: Vec<BtrfsErrorEntry>,
    #[serde(default)]
    pub scrub: Vec<ScrubEntry>,
    #[serde(default)]
    pub backups: Option<BackupsReport>,
    #[serde(default)]
    pub pins: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerDiskSize {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareDuEntry {
    pub share: String,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub exclusive: Option<u64>,
    #[serde(default)]
    pub count: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharesDu {
    #[serde(default)]
    pub live: Vec<ShareDuEntry>,
    #[serde(default)]
    pub snapshots: Vec<ShareDuEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizesReport {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub container_disk: Vec<ContainerDiskSize>,
    #[serde(default)]
    pub shares_du: Option<SharesDu>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpTarget {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wipe: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagerDisk {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub blank: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagerTargetState {
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub disks: Vec<ManagerDisk>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpManager {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub targets: BTreeMap<String, ManagerTargetState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpDiskUsage {
    #[serde(default)]
    pub used: u64,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpRunOutcome {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub output: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpTargetReport {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub mounted: Option<bool>,
    #[serde(default)]
    pub copies: Vec<String>,
    #[serde(default)]
    pub disk: Option<DumpDiskUsage>,
    #[serde(default)]
    pub btrfs_errors: Option<u64>,
    #[serde(default)]
    pub push: Option<DumpRunOutcome>,
    #[serde(default)]
    pub restic: Option<DumpRunOutcome>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRow {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub chunks: Option<u64>,
    #[serde(default)]
    pub containers: BTreeMap<String, u64>,
    #[serde(default)]
    pub cache: BTreeMap<String, u64>,
    #[serde(default)]
    pub nix: BTreeMap<String, u64>,
    #[serde(default)]
    pub disks: BTreeMap<String, u64>,
    #[serde(default)]
    pub shares: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusProblem {
    pub state: StatusTone,
    pub topic: String,
    pub host: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub now: i64,
    #[serde(default)]
    pub hosts: BTreeMap<String, Option<HostReport>>,
    #[serde(default)]
    pub sizes: BTreeMap<String, Option<SizesReport>>,
    #[serde(default)]
    pub dumped: BTreeMap<String, Option<DumpTargetReport>>,
    #[serde(default)]
    pub history: Vec<HistoryRow>,
    #[serde(default)]
    pub targets: BTreeMap<String, DumpTarget>,
    #[serde(default)]
    pub manager: DumpManager,
    #[serde(default)]
    pub problems: Vec<StatusProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DumpAction {
    Add,
    Disk,
    Remove,
    Forget,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpChangeRequest {
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub keep: Option<String>,
    #[serde(default)]
    pub disk: Option<String>,
    #[serde(default)]
    pub confirm: Option<String>,
    #[serde(default)]
    pub wipe: Option<String>,
}

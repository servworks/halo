//! DTOs, deserializers, and shared analysis helpers for the `info` (hive, nest & dump status) app.

use halo_core::format::{format_bytes, format_duration, format_relative_time};
use halo_protocol::StatusTone;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub const HOSTS: [&str; 2] = ["hive", "nest"];
pub const STALE_SEC: i64 = 15 * 60;
pub const LIVE_STALE_SEC: i64 = 3 * 60;

/// Deserializes JSON `null` as `T::default()` so failed collector parts never drop a host report.
pub fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserializes a JSON object mapping strings to `Option<u64>` (or `null`), dropping null entries.
pub fn deserialize_u64_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<BTreeMap<String, Option<u64>>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| v.map(|n| (k, n)))
        .collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewLayout {
    #[default]
    Machine,
    Function,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeWindow {
    Hours24,
    Days7,
    #[default]
    Days30,
    Days90,
}

impl TimeWindow {
    pub const ALL: [Self; 4] = [Self::Hours24, Self::Days7, Self::Days30, Self::Days90];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::Days90 => "90d",
        }
    }

    pub fn seconds(self) -> i64 {
        match self {
            Self::Hours24 => 24 * 3600,
            Self::Days7 => 7 * 86_400,
            Self::Days30 => 30 * 86_400,
            Self::Days90 => 90 * 86_400,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemInfo {
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub available: Option<u64>,
    #[serde(default)]
    pub swap: Option<u64>,
    #[serde(default)]
    pub swap_free: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Vitals {
    #[serde(default)]
    pub uptime: Option<u64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub load: Vec<f64>,
    #[serde(default)]
    pub cpus: Option<u32>,
    #[serde(default)]
    pub temp: Option<f64>,
    #[serde(default)]
    pub kernel: Option<String>,
    #[serde(default)]
    pub system: Option<String>,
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TimerServiceInfo {
    #[serde(rename = "Id", default)]
    pub id: Option<String>,
    #[serde(rename = "Description", default)]
    pub description: Option<String>,
    #[serde(rename = "LoadState", default)]
    pub load_state: Option<String>,
    #[serde(rename = "ActiveState", default)]
    pub active_state: Option<String>,
    #[serde(rename = "SubState", default)]
    pub sub_state: Option<String>,
    #[serde(rename = "Result", default)]
    pub result: Option<String>,
    #[serde(rename = "ExecMainStartTimestamp", default)]
    pub exec_main_start_timestamp: Option<serde_json::Value>,
    #[serde(rename = "ExecMainExitTimestamp", default)]
    pub exec_main_exit_timestamp: Option<serde_json::Value>,
    #[serde(rename = "ExecMainStatus", default)]
    pub exec_main_status: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TimerEntry {
    #[serde(default)]
    pub unit: Option<String>,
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
pub struct PinReportItem {
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub caches: Vec<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub path: String,
}

fn deserialize_pins<'de, D>(deserializer: D) -> Result<Vec<PinReportItem>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    match val {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(serde_json::Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Ok(pin) = serde_json::from_value::<PinReportItem>(item) {
                    out.push(pin);
                }
            }
            Ok(out)
        }
        Some(serde_json::Value::Object(map)) => {
            let mut out = Vec::new();
            for (cache, count_val) in map {
                let count = count_val.as_u64().unwrap_or(0).min(256);
                for idx in 0..count {
                    out.push(PinReportItem {
                        name: format!("{cache}#{}", idx + 1),
                        caches: vec![cache.clone()],
                        path: String::new(),
                    });
                }
            }
            Ok(out)
        }
        Some(_) => Ok(Vec::new()),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheChunkStat {
    #[serde(default, deserialize_with = "null_to_default")]
    pub state: String,
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheItemStat {
    #[serde(default, deserialize_with = "null_to_default")]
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
    #[serde(default, deserialize_with = "null_to_default")]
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
    #[serde(default, deserialize_with = "null_to_default")]
    pub chunks: Vec<CacheChunkStat>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub caches: Vec<CacheItemStat>,
    #[serde(default, deserialize_with = "null_to_default")]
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
    #[serde(default, deserialize_with = "null_to_default")]
    pub gc: Vec<GcLogLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskEntry {
    #[serde(default, deserialize_with = "null_to_default")]
    pub target: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub source: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub used: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub avail: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaidEntry {
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub degraded: Option<String>,
    #[serde(default)]
    pub sync: Option<String>,
    #[serde(default)]
    pub disks: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SmartEntry {
    #[serde(default, deserialize_with = "null_to_default")]
    pub dev: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub usb: Option<bool>,
    #[serde(default)]
    pub passed: Option<bool>,
    #[serde(default)]
    pub temp: Option<f64>,
    #[serde(default)]
    pub used: Option<f64>,
    #[serde(default)]
    pub spare: Option<f64>,
    #[serde(default)]
    pub hours: Option<u64>,
    #[serde(default)]
    pub media_errors: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtrfsErrorEntry {
    #[serde(default, deserialize_with = "null_to_default")]
    pub mount: String,
    #[serde(default)]
    pub mounted: Option<bool>,
    #[serde(default)]
    pub errors: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrubEntry {
    #[serde(default, deserialize_with = "null_to_default")]
    pub mount: String,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupsReport {
    #[serde(default, deserialize_with = "null_to_default")]
    pub snapshots: Vec<String>,
    #[serde(default, deserialize_with = "null_to_default")]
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
    #[serde(default, deserialize_with = "null_to_default")]
    pub failed: Vec<FailedUnit>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub units: Vec<StorageUnit>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub timers: Vec<TimerEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub inner_timers: Vec<TimerEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub containers: Vec<ContainerEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub container_stats: Vec<ContainerStat>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub certs: Vec<CertEntry>,
    #[serde(default)]
    pub cache_stats: Option<CacheStats>,
    #[serde(default)]
    pub nix_store: Option<NixStoreReport>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub disks: Vec<DiskEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub raid: Vec<RaidEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub smart: Vec<SmartEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub btrfs_errors: Vec<BtrfsErrorEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub scrub: Vec<ScrubEntry>,
    #[serde(default)]
    pub backups: Option<BackupsReport>,
    #[serde(default, deserialize_with = "deserialize_pins")]
    pub pins: Vec<PinReportItem>,
}

impl HostReport {
    pub fn pin_count_for_cache(&self, cache: &str) -> usize {
        self.pins
            .iter()
            .filter(|p| p.caches.iter().any(|c| c == cache))
            .count()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerDiskSize {
    pub name: String,
    #[serde(default, deserialize_with = "null_to_default")]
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
    pub shared: Option<u64>,
    #[serde(default)]
    pub count: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharesDu {
    #[serde(default, deserialize_with = "null_to_default")]
    pub live: Vec<ShareDuEntry>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub snapshots: Vec<ShareDuEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizesReport {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default, deserialize_with = "null_to_default")]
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
    pub tran: Option<String>,
    #[serde(default)]
    pub blank: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagerTargetState {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub mount: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub disks: Vec<ManagerDisk>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RcloneRemoteSummary {
    pub name: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RcloneRemoteRequest {
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub root_folder_id: Option<String>,
    #[serde(default)]
    pub s3_provider: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub access_key_id: Option<String>,
    #[serde(default)]
    pub secret_access_key: Option<String>,
    #[serde(default)]
    pub raw_section: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpManager {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub targets: BTreeMap<String, ManagerTargetState>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub rclone_remotes: Vec<RcloneRemoteSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpDiskUsage {
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub used: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub avail: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpRunOutcome {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub output: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpTargetReport {
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub mounted: Option<bool>,
    #[serde(default, deserialize_with = "null_to_default")]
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
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub containers: BTreeMap<String, u64>,
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub cache: BTreeMap<String, u64>,
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub nix: BTreeMap<String, u64>,
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub disks: BTreeMap<String, u64>,
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub shares: BTreeMap<String, u64>,
    #[serde(default, deserialize_with = "deserialize_u64_map")]
    pub snapshots: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusProblem {
    pub state: StatusTone,
    pub topic: String,
    pub host: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbe {
    pub id: String,
    pub name: String,
    pub url: String,
    pub status: String,
    pub ok: bool,
    pub latency_ms: u64,
    pub checked_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub now: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hosts: BTreeMap<String, Option<HostReport>>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub sizes: BTreeMap<String, Option<SizesReport>>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub dumped: BTreeMap<String, Option<DumpTargetReport>>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub history: Vec<HistoryRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub targets: BTreeMap<String, DumpTarget>,
    #[serde(default)]
    pub manager: DumpManager,
    #[serde(default, deserialize_with = "null_to_default")]
    pub rclone_remotes: Vec<RcloneRemoteSummary>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub pending_triggers: BTreeMap<String, i64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub problems: Vec<StatusProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DumpAction {
    Add,
    Disk,
    Remove,
    Forget,
    Trigger,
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
    #[serde(default)]
    pub password: Option<String>,
}

/// Parses systemd `--timestamp=unix` values (such as `"@1712345678"`, `1712345678`, or usec epochs) into Unix seconds.
pub fn parse_systemd_timestamp(v: Option<&serde_json::Value>) -> Option<i64> {
    let val = v?;
    let raw: i64 = match val {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_u64().map(|u| u as i64))?,
        serde_json::Value::String(s) => {
            let trimmed = s.trim().strip_prefix('@').unwrap_or(s.trim());
            if trimmed.is_empty() {
                return None;
            }
            trimmed.parse::<i64>().ok()?
        }
        _ => return None,
    };
    if raw <= 0 {
        return None;
    }
    Some(if raw > 10_000_000_000 {
        raw / 1_000_000
    } else {
        raw
    })
}

/// Parses numeric or stringified `u64` systemd properties, ignoring unset sentinel values.
pub fn parse_systemd_u64(v: Option<&serde_json::Value>) -> Option<u64> {
    let val = v?;
    let n = match val {
        serde_json::Value::Number(num) => num.as_u64()?,
        serde_json::Value::String(s) => {
            let trimmed = s.trim().strip_prefix('@').unwrap_or(s.trim());
            if trimmed.is_empty() {
                return None;
            }
            trimmed.parse::<u64>().ok()?
        }
        _ => return None,
    };
    (n != u64::MAX).then_some(n)
}

/// Computes elapsed run duration in seconds from `ExecMainStartTimestamp` and `ExecMainExitTimestamp`.
pub fn timer_run_duration(svc: &TimerServiceInfo) -> Option<u64> {
    let start = parse_systemd_timestamp(svc.exec_main_start_timestamp.as_ref())?;
    let exit = parse_systemd_timestamp(svc.exec_main_exit_timestamp.as_ref())?;
    (exit >= start).then_some((exit - start) as u64)
}

/// Extracts the base share name from a snapshot entry (`<share>.<YYYYMMDDTHHMM>`) or subvolume path.
pub fn share_name_from_entry(raw: &str) -> &str {
    let tail = raw.rsplit('/').next().unwrap_or(raw);
    tail.split('.').next().unwrap_or(tail)
}

/// Filters `history.jsonl` rows to the selected `TimeWindow`.
pub fn filter_history(history: &[HistoryRow], now: i64, window: TimeWindow) -> Vec<&HistoryRow> {
    let cutoff = now.saturating_sub(window.seconds());
    history
        .iter()
        .filter(|r| r.at.is_some_and(|at| at >= cutoff))
        .collect()
}

/// Discrete grouped `bank-gc` cleanup run reconstructed from journal lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankGcRun {
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_secs: Option<u64>,
    pub status: StatusTone,
    pub status_label: String,
    pub summary: String,
    pub lines: Vec<GcLogLine>,
}

/// Groups raw `bank-gc.service` journal lines into discrete chronological runs (newest first).
pub fn group_bank_gc_runs(lines: &[GcLogLine]) -> Vec<BankGcRun> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut chunks: Vec<Vec<GcLogLine>> = Vec::new();
    let mut current: Vec<GcLogLine> = Vec::new();
    let mut current_closed = false;

    for line in lines {
        let lower = line.text.to_ascii_lowercase();
        let is_start = lower.contains("starting ");
        let is_end = lower.contains("finished ") || lower.contains("failed ");
        let large_gap = current
            .last()
            .is_some_and(|prev| (line.at - prev.at).abs() > 3600);

        if !current.is_empty() && (is_start || current_closed || large_gap) {
            chunks.push(std::mem::take(&mut current));
            current_closed = false;
        }
        current.push(line.clone());
        if is_end {
            current_closed = true;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }

    let mut runs: Vec<BankGcRun> = chunks
        .into_iter()
        .map(|run_lines| {
            let started_at = run_lines.first().map(|l| l.at).unwrap_or(0);
            let last = run_lines.last();
            let last_at = last.map(|l| l.at);
            let mut failed = false;
            let mut finished = false;
            let mut detail_summary: Option<String> = None;

            for l in &run_lines {
                let low = l.text.to_ascii_lowercase();
                if low.contains("failed") || low.contains("error") {
                    failed = true;
                }
                if low.contains("finished") {
                    finished = true;
                }
                if low.contains("deleted chunks left") || low.contains("deleting:") {
                    detail_summary = Some(l.text.clone());
                }
            }

            let ended_at = if finished || failed { last_at } else { None };
            let duration_secs = ended_at.map(|e| (e - started_at).max(0) as u64);
            let (status, status_label) = if failed {
                (StatusTone::Fail, "failed".to_owned())
            } else if finished {
                (StatusTone::Ok, "ok".to_owned())
            } else {
                (StatusTone::Warn, "incomplete".to_owned())
            };
            let summary = detail_summary
                .or_else(|| last.map(|l| l.text.clone()))
                .unwrap_or_else(|| "—".to_owned());

            BankGcRun {
                started_at,
                ended_at,
                duration_secs,
                status,
                status_label,
                summary,
                lines: run_lines,
            }
        })
        .collect();

    runs.reverse();
    runs
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertIssuerKind {
    LetsEncrypt,
    StepCa,
    Other,
}

/// Classifies an X.509 issuer string into Let's Encrypt, internal step-ca, or other.
pub fn classify_cert_issuer(issuer: Option<&str>) -> (CertIssuerKind, String) {
    let Some(raw) = issuer.map(str::trim).filter(|s| !s.is_empty()) else {
        return (CertIssuerKind::Other, "—".to_owned());
    };
    let lower = raw.to_ascii_lowercase();
    let cn = raw
        .split([',', '/'])
        .map(str::trim)
        .find_map(|part| {
            part.strip_prefix("CN=")
                .or_else(|| part.strip_prefix("CN = "))
        })
        .map(str::trim)
        .unwrap_or(raw);

    if lower.contains("let's encrypt") || lower.contains("letsencrypt") {
        (CertIssuerKind::LetsEncrypt, format!("Let's Encrypt ({cn})"))
    } else if lower.contains("bresilla") || lower.contains("step") {
        (CertIssuerKind::StepCa, format!("step-ca ({cn})"))
    } else {
        (CertIssuerKind::Other, cn.to_owned())
    }
}

/// Identifies PKI root/intermediate certificate entries (no HTTP probe code).
pub fn is_pki_ca_entry(cert: &CertEntry) -> bool {
    cert.code.is_none() || cert.name == "bresilla-root" || cert.name == "bresilla-intermediate"
}

/// Computes elapsed certificate lifetime fraction `[0.0, 1.0]`.
pub fn cert_elapsed_ratio(from: Option<i64>, until: Option<i64>, now: i64) -> Option<f64> {
    let f = from?;
    let u = until?;
    if u <= f {
        return None;
    }
    Some(((now - f) as f64 / (u - f) as f64).clamp(0.0, 1.0))
}

/// Generates a crisp Markdown diagnostic summary for copying to clipboard.
pub fn build_diagnostics_markdown(snap: &StatusSnapshot, probes: &[ServiceProbe]) -> String {
    let fails = snap
        .problems
        .iter()
        .filter(|p| p.state == StatusTone::Fail)
        .count();
    let warns = snap
        .problems
        .iter()
        .filter(|p| p.state == StatusTone::Warn)
        .count();

    let mut out = String::new();
    out.push_str("# Servworks Diagnostics\n\n");
    out.push_str(&format!("- **Status**: {fails} failed, {warns} warnings\n"));
    out.push_str(&format!("- **Snapshot epoch**: `{}`\n\n", snap.now));

    out.push_str("## Hosts\n");
    for host in HOSTS {
        if let Some(Some(h)) = snap.hosts.get(host) {
            let v = h.vitals.as_ref();
            let up = v
                .and_then(|x| x.uptime)
                .map(format_duration)
                .unwrap_or_else(|| "—".into());
            let load = v
                .map(|x| {
                    x.load
                        .iter()
                        .map(|n| format!("{n:.2}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "—".into());
            let mem = v
                .and_then(|x| x.mem.as_ref())
                .and_then(|m| {
                    let t = m.total?;
                    let a = m.available.unwrap_or(0);
                    Some(format!(
                        "{} / {}",
                        format_bytes(t.saturating_sub(a)),
                        format_bytes(t)
                    ))
                })
                .unwrap_or_else(|| "—".into());
            let swap = v
                .and_then(|x| x.mem.as_ref())
                .and_then(|m| {
                    let t = m.swap.filter(|&s| s > 0)?;
                    let f = m.swap_free.unwrap_or(0);
                    Some(format!(
                        "{} / {}",
                        format_bytes(t.saturating_sub(f)),
                        format_bytes(t)
                    ))
                })
                .unwrap_or_else(|| "none".into());
            let rev = v.and_then(|x| x.system.as_deref()).unwrap_or("—");
            let kern = v.and_then(|x| x.kernel.as_deref()).unwrap_or("—");
            out.push_str(&format!(
                "- **{host}**: live {}, slow {}, up {up}, load [{load}], mem {mem}, swap {swap}, failed {}, kernel `{kern}`, system `{rev}`\n",
                format_relative_time(h.at, snap.now),
                format_relative_time(h.slow_at.or(h.at), snap.now),
                h.failed.len(),
            ));
        } else {
            out.push_str(&format!("- **{host}**: NO REPORT\n"));
        }
    }

    if !snap.problems.is_empty() {
        out.push_str("\n## Active Problems\n");
        for p in &snap.problems {
            let tag = match p.state {
                StatusTone::Fail => "FAIL",
                StatusTone::Warn => "WARN",
                _ => "INFO",
            };
            out.push_str(&format!("- [{tag}] `{}/{}`: {}\n", p.host, p.topic, p.text));
        }
    }

    let mut failed_lines = Vec::new();
    for host in HOSTS {
        if let Some(Some(h)) = snap.hosts.get(host) {
            for u in &h.failed {
                failed_lines.push(format!(
                    "- `{host}` `{}` ({})",
                    u.unit.as_deref().unwrap_or("unknown"),
                    u.sub.as_deref().unwrap_or("failed")
                ));
            }
        }
    }
    if !failed_lines.is_empty() {
        out.push_str("\n## Failed Units\n");
        for line in failed_lines {
            out.push_str(&line);
            out.push('\n');
        }
    }

    if !probes.is_empty() {
        out.push_str("\n## Live Service Probes\n");
        for pr in probes {
            out.push_str(&format!(
                "- **{}**: `{}` ({} ms)\n",
                pr.name, pr.status, pr.latency_ms
            ));
        }
    }

    if let Some(Some(hive)) = snap.hosts.get("hive")
        && !hive.certs.is_empty()
    {
        out.push_str("\n## Certificates\n");
        for c in &hive.certs {
            let code = c
                .code
                .map(|n| format!("HTTP {n}"))
                .unwrap_or_else(|| "CA".into());
            out.push_str(&format!(
                "- `{}`: {code}, expires {}\n",
                c.name,
                format_relative_time(c.until, snap.now)
            ));
        }
    }

    out.push_str("\n## Disks\n");
    for host in HOSTS {
        if let Some(Some(h)) = snap.hosts.get(host) {
            for d in &h.disks {
                let pct = if d.size > 0 {
                    ((d.used as f64 / d.size as f64) * 100.0).round() as u8
                } else {
                    0
                };
                out.push_str(&format!(
                    "- `{host}:{}` (`{}`): {pct}% ({} / {}, {} free)\n",
                    d.target,
                    d.source,
                    format_bytes(d.used),
                    format_bytes(d.size),
                    format_bytes(d.avail),
                ));
            }
        }
    }

    out
}

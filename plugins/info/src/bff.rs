//! BFF plugin & in-process status reader / atomic dump-target writer for `info`.

use crate::protocol::{
    DumpAction, DumpChangeRequest, DumpManager, DumpTarget, DumpTargetReport, HOSTS, HistoryRow,
    HostReport, LIVE_STALE_SEC, RcloneRemoteRequest, RcloneRemoteSummary, STALE_SEC, ServiceProbe,
    SizesReport, StatusProblem, StatusSnapshot, TimerEntry, group_bank_gc_runs, parse_systemd_u64,
    share_name_from_entry,
};
use axum::{
    Json, Router,
    extract::{Path as AxumPath, State},
    http::HeaderMap,
    routing::{delete, get, post},
};
use fs2::FileExt;
use halo_core::format::{
    bar_state, format_bytes, format_relative_time, validate_host, validate_keep,
    validate_repository, validate_target_name, validate_user,
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, check_readyz, env_path,
    unix_now,
};
use halo_protocol::{ActionResult, PluginManifest, StatusTone};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PROBE_CACHE_TTL_SEC: i64 = 15;

const SERVWORKS_PROBES: [(&str, &str, &str, Option<&str>); 8] = [
    (
        "info",
        "info",
        "https://info.bresilla.com/readyz",
        Some("http://127.0.0.1:8093/readyz"),
    ),
    ("gate", "gate", "https://gate.bresilla.com/readyz", None),
    ("silo", "silo", "https://silo.bresilla.com/readyz", None),
    ("bank", "bank", "https://bank.bresilla.com/readyz", None),
    ("cast", "cast", "https://cast.bresilla.com/readyz", None),
    ("warp", "warp", "https://warp.bresilla.com/readyz", None),
    ("veco", "veco", "https://veco.bresilla.com/readyz", None),
    ("desk", "desk", "https://desk.bresilla.com/readyz", None),
];

#[derive(Debug, Clone)]
pub struct InfoPluginConfig {
    pub status_data_dir: PathBuf,
    pub dump_dir: PathBuf,
}

impl Default for InfoPluginConfig {
    fn default() -> Self {
        Self {
            status_data_dir: PathBuf::from("/var/lib/status"),
            dump_dir: PathBuf::from("/var/lib/dump"),
        }
    }
}

impl InfoPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(p) = env_path("HALO_STATUS_DATA_DIR") {
            cfg.status_data_dir = p;
        }
        if let Some(p) = env_path("HALO_DUMP_DIR") {
            cfg.dump_dir = p;
        }
        cfg
    }
}

pub struct InfoPlugin {
    config: InfoPluginConfig,
}

impl InfoPlugin {
    pub fn new(config: InfoPluginConfig) -> Self {
        Self { config }
    }

    pub fn from_env() -> Self {
        Self::new(InfoPluginConfig::from_env())
    }

    pub fn config(&self) -> &InfoPluginConfig {
        &self.config
    }

    pub fn backend(&self, cache: BffCache) -> InfoBackend {
        InfoBackend::new(
            self.config.status_data_dir.clone(),
            self.config.dump_dir.clone(),
            cache,
        )
    }
}

struct InfoRouteState {
    host: Arc<BffHost>,
    backend: Arc<InfoBackend>,
}

impl HaloBffPlugin for InfoPlugin {
    fn id(&self) -> &'static str {
        "info"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let backend = Arc::new(self.backend(host.cache.clone()));
        let state = Arc::new(InfoRouteState { host, backend });
        Ok(Router::new()
            .route("/bff/v1/info/snapshot", get(info_snapshot))
            .route("/bff/v1/info/probes", get(info_probes))
            .route("/bff/v1/info/dump/{action}", post(info_dump_action))
            .route("/bff/v1/info/rclone/save", post(info_rclone_save))
            .route("/bff/v1/info/rclone/{name}", delete(info_rclone_delete))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        let data_dir = self.config.status_data_dir.clone();
        Box::pin(async move {
            let status = if data_dir.is_dir() {
                "ok".to_owned()
            } else {
                "missing_data_dir".to_owned()
            };
            ("info".to_owned(), status)
        })
    }
}

async fn info_snapshot(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<StatusSnapshot>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.snapshot().await?))
}

async fn info_probes(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<ServiceProbe>>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.probes(&state.host).await))
}

async fn info_dump_action(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
    AxumPath(action): AxumPath<DumpAction>,
    Json(req): Json<DumpChangeRequest>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "info")?;
    Ok(Json(state.backend.apply_dump_action(action, req).await?))
}

async fn info_rclone_save(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RcloneRemoteRequest>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "info")?;
    Ok(Json(state.backend.save_rclone_remote(req).await?))
}

async fn info_rclone_delete(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "info")?;
    Ok(Json(state.backend.delete_rclone_remote(name).await?))
}

pub struct InfoBackend {
    data_dir: PathBuf,
    dump_dir: PathBuf,
    cache: BffCache,
    probe_cache: Mutex<Option<(i64, Vec<ServiceProbe>)>>,
}

impl InfoBackend {
    pub fn new(data_dir: PathBuf, dump_dir: PathBuf, cache: BffCache) -> Self {
        Self {
            data_dir,
            dump_dir,
            cache,
            probe_cache: Mutex::new(None),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn dump_dir(&self) -> &Path {
        &self.dump_dir
    }

    pub async fn snapshot(&self) -> BffResult<StatusSnapshot> {
        const KEY: &str = "info:snapshot";
        if let Some(cached) = self.cache.get_json::<StatusSnapshot>(KEY).await {
            return Ok(cached);
        }
        let data_dir = self.data_dir.clone();
        let dump_dir = self.dump_dir.clone();
        let snap = tokio::task::spawn_blocking(move || {
            load_snapshot_from_dirs(&data_dir, &dump_dir, unix_now())
        })
        .await
        .map_err(|e| BffError::internal(format!("snapshot task failed: {e}")))?;
        self.cache.put_json(KEY, &snap).await;
        Ok(snap)
    }

    /// Probes `/readyz` across all 7 Servworks apps in parallel (2s timeout, cached 15s).
    pub async fn probes(&self, host: &BffHost) -> Vec<ServiceProbe> {
        let now = unix_now();
        if let Ok(guard) = self.probe_cache.lock()
            && let Some((cached_at, cached)) = guard.as_ref()
            && now - *cached_at < PROBE_CACHE_TTL_SEC
        {
            return cached.clone();
        }

        if host.mode_is_fixture {
            let out: Vec<ServiceProbe> = SERVWORKS_PROBES
                .iter()
                .map(|(id, name, url, _)| ServiceProbe {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    url: (*url).to_owned(),
                    status: "ok".to_owned(),
                    ok: true,
                    latency_ms: 12,
                    checked_at: now,
                })
                .collect();
            if let Ok(mut guard) = self.probe_cache.lock() {
                *guard = Some((now, out.clone()));
            }
            return out;
        }

        let mut set = tokio::task::JoinSet::new();
        for (idx, (id, name, public_url, local_url)) in SERVWORKS_PROBES.iter().enumerate() {
            let http = host.http.clone();
            let id = (*id).to_owned();
            let name = (*name).to_owned();
            let public_url = (*public_url).to_owned();
            let local_url = local_url.map(str::to_owned);
            set.spawn(async move {
                let start = Instant::now();
                let mut status = if let Some(local) = &local_url {
                    let s = check_readyz(&http, local).await;
                    if s == "unreachable" {
                        check_readyz(&http, &public_url).await
                    } else {
                        s
                    }
                } else {
                    check_readyz(&http, &public_url).await
                };
                if status.is_empty() {
                    status = "unreachable".to_owned();
                }
                let latency_ms = start.elapsed().as_millis() as u64;
                let ok = status == "ok";
                (
                    idx,
                    ServiceProbe {
                        id,
                        name,
                        url: public_url,
                        status,
                        ok,
                        latency_ms,
                        checked_at: unix_now(),
                    },
                )
            });
        }

        let mut indexed = Vec::with_capacity(SERVWORKS_PROBES.len());
        while let Some(res) = set.join_next().await {
            if let Ok(item) = res {
                indexed.push(item);
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let probes: Vec<ServiceProbe> = indexed.into_iter().map(|(_, p)| p).collect();

        if let Ok(mut guard) = self.probe_cache.lock() {
            *guard = Some((unix_now(), probes.clone()));
        }
        probes
    }

    pub async fn apply_dump_action(
        &self,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> BffResult<ActionResult> {
        let dump_dir = self.dump_dir.clone();
        let res = tokio::task::spawn_blocking(move || mutate_dump_targets(&dump_dir, action, &req))
            .await
            .map_err(|e| BffError::internal(format!("dump action task failed: {e}")))??;
        self.cache.invalidate("info:snapshot").await;
        Ok(res)
    }

    pub async fn save_rclone_remote(&self, req: RcloneRemoteRequest) -> BffResult<ActionResult> {
        let dump_dir = self.dump_dir.clone();
        let res = tokio::task::spawn_blocking(move || mutate_rclone_remote(&dump_dir, &req))
            .await
            .map_err(|e| BffError::internal(format!("rclone save task failed: {e}")))??;
        self.cache.invalidate("info:snapshot").await;
        Ok(res)
    }

    pub async fn delete_rclone_remote(&self, name: String) -> BffResult<ActionResult> {
        let dump_dir = self.dump_dir.clone();
        let res = tokio::task::spawn_blocking(move || remove_rclone_remote(&dump_dir, &name))
            .await
            .map_err(|e| BffError::internal(format!("rclone delete task failed: {e}")))??;
        self.cache.invalidate("info:snapshot").await;
        Ok(res)
    }
}

fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Reads status and dump directories in-process and evaluates all health rules.
pub fn load_snapshot_from_dirs(data_dir: &Path, dump_dir: &Path, now: i64) -> StatusSnapshot {
    let targets: BTreeMap<String, DumpTarget> =
        read_json_file(&dump_dir.join("targets.json")).unwrap_or_default();
    let manager: DumpManager = read_json_file::<serde_json::Value>(&dump_dir.join("agents.json"))
        .and_then(|v| v.get("manager").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    let mut hosts: BTreeMap<String, Option<HostReport>> = BTreeMap::new();
    let mut sizes: BTreeMap<String, Option<SizesReport>> = BTreeMap::new();

    for host in HOSTS {
        let slow: Option<serde_json::Map<String, serde_json::Value>> =
            read_json_file(&data_dir.join(format!("{host}.json")));
        let live: Option<serde_json::Map<String, serde_json::Value>> =
            read_json_file(&data_dir.join(format!("{host}-live.json")));
        let merged = match (slow, live) {
            (None, None) => None,
            (slow_opt, live_opt) => {
                let slow_at = slow_opt.as_ref().and_then(|m| m.get("at")).cloned();
                let live_present = live_opt.is_some();
                let mut combined = slow_opt.unwrap_or_default();
                if let Some(live_map) = live_opt {
                    for (k, v) in live_map {
                        combined.insert(k, v);
                    }
                }
                if let Some(sa) = slow_at {
                    combined.insert("slow_at".to_owned(), sa);
                }
                combined.insert("live".to_owned(), serde_json::Value::Bool(live_present));
                serde_json::from_value::<HostReport>(serde_json::Value::Object(combined)).ok()
            }
        };
        hosts.insert(host.to_owned(), merged);
        sizes.insert(
            host.to_owned(),
            read_json_file(&data_dir.join(format!("{host}-sizes.json"))),
        );
    }

    let mut dumped: BTreeMap<String, Option<DumpTargetReport>> = BTreeMap::new();
    for name in targets.keys() {
        dumped.insert(
            name.clone(),
            read_json_file(&data_dir.join(format!("dump-{name}.json"))),
        );
    }

    let mut history = Vec::new();
    if let Ok(text) = std::fs::read_to_string(data_dir.join("history.jsonl")) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(row) = serde_json::from_str::<HistoryRow>(trimmed) {
                history.push(row);
            }
        }
    }

    let rclone_remotes = read_rclone_summaries(&dump_dir.join("rclone.conf"));
    let pending_triggers: BTreeMap<String, i64> =
        read_json_file(&dump_dir.join("triggers.json")).unwrap_or_default();

    let mut snap = StatusSnapshot {
        now,
        hosts,
        sizes,
        dumped,
        history,
        targets,
        manager,
        rclone_remotes,
        pending_triggers,
        problems: Vec::new(),
    };
    snap.problems = evaluate_problems(&snap);
    snap
}

/// Evaluates all hive, nest, and dump health checks.
pub fn evaluate_problems(snap: &StatusSnapshot) -> Vec<StatusProblem> {
    let now = snap.now;
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    let mut flag = |state: StatusTone, topic: &str, host: &str, text: String| {
        if matches!(state, StatusTone::Warn | StatusTone::Fail) && seen.insert(text.clone()) {
            problems.push(StatusProblem {
                state,
                topic: topic.to_owned(),
                host: host.to_owned(),
                text,
            });
        }
    };

    for host in HOSTS {
        let Some(Some(data)) = snap.hosts.get(host) else {
            flag(
                StatusTone::Fail,
                "host",
                host,
                format!("{host} has sent no report"),
            );
            continue;
        };
        let at = data.at.unwrap_or(0);
        let slow_at = data.slow_at.or(data.at).unwrap_or(0);
        if data.live == Some(true) && now - at > LIVE_STALE_SEC {
            flag(
                StatusTone::Fail,
                "host",
                host,
                format!(
                    "{host}'s live state is {}",
                    format_relative_time(data.at, now)
                ),
            );
        } else if now - slow_at > STALE_SEC {
            flag(
                StatusTone::Fail,
                "host",
                host,
                format!(
                    "{host}'s report is {}",
                    format_relative_time(Some(slow_at), now)
                ),
            );
        }
        for u in &data.failed {
            let unit = u.unit.as_deref().unwrap_or("unknown");
            flag(
                StatusTone::Fail,
                "host",
                host,
                format!("{host}: {unit} has failed"),
            );
        }
        if let Some(v) = &data.vitals {
            if let Some(temp) = v.temp
                && temp > 85.0
            {
                flag(
                    StatusTone::Warn,
                    "host",
                    host,
                    format!("{host}: CPU at {temp:.0} °C"),
                );
            }
            if let Some(mem) = &v.mem {
                if let Some(total) = mem.total.filter(|t| *t > 0) {
                    let avail = mem.available.unwrap_or(0);
                    if (avail as f64) / (total as f64) < 0.10 {
                        flag(
                            StatusTone::Warn,
                            "host",
                            host,
                            format!("{host}: under 10% of memory free"),
                        );
                    }
                }
                if let Some(swap_total) = mem.swap.filter(|s| *s > 0) {
                    let swap_free = mem.swap_free.unwrap_or(0);
                    let swap_used = swap_total.saturating_sub(swap_free);
                    let ratio = swap_used as f64 / swap_total as f64;
                    if ratio > 0.80 {
                        let pct = (ratio * 100.0).round() as u8;
                        let tone = if ratio >= 0.95 {
                            StatusTone::Fail
                        } else {
                            StatusTone::Warn
                        };
                        flag(tone, "host", host, format!("{host}: swap is {pct}% used"));
                    }
                }
            }
            if let (Some(load5), Some(cpus)) = (v.load.get(1), v.cpus)
                && *load5 > (cpus as f64) * 2.0
            {
                flag(
                    StatusTone::Warn,
                    "host",
                    host,
                    format!("{host}: load {load5:.2} on {cpus} CPUs"),
                );
            }
        }
        for d in &data.disks {
            if d.size == 0 {
                continue;
            }
            let ratio = d.used as f64 / d.size as f64;
            let (pct, tone) = bar_state(ratio);
            flag(
                tone,
                "disks",
                host,
                format!("{host}: {} is {pct}% full", d.target),
            );
        }
        for md in &data.raid {
            let degraded_ok = matches!(md.degraded.as_deref(), None | Some("") | Some("0"));
            let state_ok = matches!(
                md.state.as_deref(),
                Some("clean") | Some("active") | Some("active-idle")
            );
            if !degraded_ok || !state_ok {
                flag(
                    StatusTone::Fail,
                    "disks",
                    host,
                    format!(
                        "{host}: {} is {}, degraded {}",
                        md.name,
                        md.state.as_deref().unwrap_or("unknown"),
                        md.degraded.as_deref().unwrap_or("?")
                    ),
                );
            }
        }
        for sm in &data.smart {
            if sm.usb == Some(true) {
                continue;
            }
            if sm.passed == Some(false) || sm.media_errors.unwrap_or(0) > 0 {
                flag(
                    StatusTone::Fail,
                    "disks",
                    host,
                    format!(
                        "{host}: {} ({}) fails its health check",
                        sm.dev,
                        sm.model.as_deref().unwrap_or("disk")
                    ),
                );
            } else if sm.passed.is_none() {
                flag(
                    StatusTone::Warn,
                    "disks",
                    host,
                    format!("{host}: {} gives no health report", sm.dev),
                );
            } else if sm.temp.unwrap_or(0.0) > 70.0 || sm.used.unwrap_or(0.0) > 80.0 {
                flag(
                    StatusTone::Warn,
                    "disks",
                    host,
                    format!(
                        "{host}: {} is at {:.0} °C, {:.0}% worn",
                        sm.dev,
                        sm.temp.unwrap_or(0.0),
                        sm.used.unwrap_or(0.0)
                    ),
                );
            }
            if let Some(spare) = sm.spare {
                if spare < 10.0 {
                    flag(
                        StatusTone::Fail,
                        "disks",
                        host,
                        format!("{host}: {} NVMe spare critically low ({spare:.0}%)", sm.dev),
                    );
                } else if spare < 20.0 {
                    flag(
                        StatusTone::Warn,
                        "disks",
                        host,
                        format!("{host}: {} NVMe spare low ({spare:.0}%)", sm.dev),
                    );
                }
            }
        }
        for btrfs in &data.btrfs_errors {
            if btrfs.mounted == Some(false) {
                flag(
                    StatusTone::Fail,
                    "disks",
                    host,
                    format!("{host}: {} is not mounted", btrfs.mount),
                );
            } else if btrfs.errors.unwrap_or(0) > 0 {
                flag(
                    StatusTone::Fail,
                    "disks",
                    host,
                    format!(
                        "{host}: {} has {} btrfs errors",
                        btrfs.mount,
                        btrfs.errors.unwrap_or(0)
                    ),
                );
            }
        }
    }

    if let Some(Some(nest)) = snap.hosts.get("nest") {
        for u in &nest.units {
            if u.active_state.as_deref() != Some("active") {
                flag(
                    StatusTone::Fail,
                    "host",
                    "nest",
                    format!(
                        "nest: {} is {}",
                        u.id.as_deref().unwrap_or("unit"),
                        u.active_state.as_deref().unwrap_or("inactive")
                    ),
                );
            }
        }
    }

    if let Some(Some(hive)) = snap.hosts.get("hive") {
        let mut restarts_by_unit = BTreeMap::new();
        for s in &hive.container_stats {
            if let Some(u) = &s.unit {
                let n = parse_systemd_u64(s.n_restarts.as_ref()).unwrap_or(0);
                restarts_by_unit.insert(u.as_str(), n);
            }
        }
        for c in &hive.containers {
            let unit = c.unit.as_deref().unwrap_or("");
            let name = unit
                .strip_prefix("container@")
                .unwrap_or(unit)
                .strip_suffix(".service")
                .unwrap_or(unit);
            if c.active.as_deref() != Some("active") {
                flag(
                    StatusTone::Fail,
                    "containers",
                    "hive",
                    format!(
                        "hive: container {name} is {}",
                        c.active.as_deref().unwrap_or("inactive")
                    ),
                );
            } else if restarts_by_unit.get(unit).copied().unwrap_or(0) > 3 {
                flag(
                    StatusTone::Warn,
                    "containers",
                    "hive",
                    format!("hive: container {name} restarted often"),
                );
            }
        }
        for cert in &hive.certs {
            if let Some(code) = cert.code
                && (code == 0 || code >= 500)
            {
                flag(
                    StatusTone::Fail,
                    "sites",
                    "hive",
                    format!("{} answers {code}", cert.name),
                );
            }
            match cert.until {
                None => flag(
                    StatusTone::Fail,
                    "sites",
                    "hive",
                    format!("{}: no certificate could be read", cert.name),
                ),
                Some(until) if until < now => flag(
                    StatusTone::Fail,
                    "sites",
                    "hive",
                    format!(
                        "{}: certificate expired {}",
                        cert.name,
                        format_relative_time(Some(until), now)
                    ),
                ),
                Some(until) => {
                    if let Some(start) = cert.from
                        && until > start
                        && (until - now) < (until - start) / 4
                    {
                        flag(
                            StatusTone::Warn,
                            "sites",
                            "hive",
                            format!(
                                "{}: certificate expires {}",
                                cert.name,
                                format_relative_time(Some(until), now)
                            ),
                        );
                    }
                }
            }
        }
        if let Some(cache) = &hive.cache_stats {
            let pending: u64 = cache
                .chunks
                .iter()
                .filter(|c| c.state == "D")
                .map(|c| c.count.unwrap_or(0))
                .sum();
            let pending_bytes: u64 = cache
                .chunks
                .iter()
                .filter(|c| c.state == "D")
                .map(|c| c.size.unwrap_or(0))
                .sum();
            if pending > 0 {
                let text = if pending_bytes > 0 {
                    format!(
                        "{pending} cache chunks ({}) are waiting to be deleted",
                        format_bytes(pending_bytes)
                    )
                } else {
                    format!("{pending} cache chunks are waiting to be deleted")
                };
                flag(StatusTone::Warn, "cache", "hive", text);
            }
        }
    }

    for host in HOSTS {
        if let Some(Some(h)) = snap.hosts.get(host) {
            check_timers(host, host, &h.timers, &mut flag);
            if host == "hive" {
                for t in &h.inner_timers {
                    let where_name = t.machine.as_deref().unwrap_or("?");
                    check_timers("hive", where_name, std::slice::from_ref(t), &mut flag);
                }
            }
        }
    }

    let has_active_targets = snap
        .targets
        .values()
        .any(|t| t.state.as_deref() != Some("removed"));
    if has_active_targets
        && let Some(mgr_at) = snap.manager.at
        && now - mgr_at > STALE_SEC
    {
        flag(
            StatusTone::Fail,
            "dump",
            "dump",
            format!(
                "dump manager heartbeat is {}",
                format_relative_time(Some(mgr_at), now)
            ),
        );
    }

    for (name, target) in &snap.targets {
        if target.state.as_deref() == Some("removed") {
            continue;
        }
        let where_desc = target
            .host
            .as_deref()
            .or(target.repository.as_deref())
            .unwrap_or("?");
        let Some(st) = snap.manager.targets.get(name) else {
            flag(
                StatusTone::Warn,
                name,
                "dump",
                format!("{name}: nest has not set it up yet"),
            );
            continue;
        };
        if st.state.as_deref() == Some("error") {
            flag(
                StatusTone::Fail,
                name,
                "dump",
                format!("{name}: {}", st.detail.as_deref().unwrap_or("failed")),
            );
            continue;
        }
        if st.state.as_deref() == Some("pick-disk") {
            flag(
                StatusTone::Warn,
                name,
                "dump",
                format!(
                    "{name}: {}",
                    st.detail.as_deref().unwrap_or("pick its disk")
                ),
            );
            continue;
        }
        let Some(Some(report)) = snap.dumped.get(name) else {
            flag(
                StatusTone::Warn,
                name,
                "dump",
                format!("{name}: no report yet"),
            );
            continue;
        };
        if now - report.at.unwrap_or(0) > STALE_SEC {
            flag(
                StatusTone::Fail,
                name,
                "dump",
                format!("{name}: report is {}", format_relative_time(report.at, now)),
            );
        }
        if target.kind == "restic" {
            match &report.restic {
                None => flag(
                    StatusTone::Warn,
                    name,
                    "dump",
                    format!("{name}: no backup to {where_desc} yet"),
                ),
                Some(r) if r.ok != Some(true) => flag(
                    StatusTone::Fail,
                    name,
                    "dump",
                    format!("{name}: the last backup to {where_desc} failed"),
                ),
                Some(r) if now - r.at.unwrap_or(0) > 36 * 3600 => flag(
                    StatusTone::Fail,
                    name,
                    "dump",
                    format!(
                        "{name}: the last backup is {}",
                        format_relative_time(r.at, now)
                    ),
                ),
                _ => {}
            }
            continue;
        }
        if report.mounted != Some(true) {
            flag(
                StatusTone::Fail,
                name,
                "dump",
                format!("{name}: its disk is not mounted on {where_desc}"),
            );
        }
        if let Some(push) = &report.push
            && push.ok != Some(true)
        {
            flag(
                StatusTone::Fail,
                name,
                "dump",
                format!("{name}: the last push failed"),
            );
        }
        if let Some(disk) = &report.disk
            && disk.size > 0
        {
            let (pct, tone) = bar_state(disk.used as f64 / disk.size as f64);
            flag(
                tone,
                name,
                "dump",
                format!("{name}: its disk is {pct}% full"),
            );
        }
        if report.btrfs_errors.unwrap_or(0) > 0 {
            flag(
                StatusTone::Fail,
                name,
                "dump",
                format!(
                    "{name}: {} btrfs errors on its disk",
                    report.btrfs_errors.unwrap_or(0)
                ),
            );
        }
        if report.copies.is_empty() {
            flag(
                StatusTone::Warn,
                name,
                "dump",
                format!("{name}: no backup copies on disk yet"),
            );
        }
    }

    // Cache health checks on hive
    if let Some(Some(hive)) = snap.hosts.get("hive") {
        match &hive.cache_stats {
            None => flag(
                StatusTone::Warn,
                "cache",
                "hive",
                "hive sent no cache numbers".to_owned(),
            ),
            Some(cs) => {
                let runs = group_bank_gc_runs(&cs.gc);
                if let Some(latest) = runs.first()
                    && latest.status == StatusTone::Fail
                {
                    flag(
                        StatusTone::Fail,
                        "cache",
                        "hive",
                        "the last cache cleanup failed".to_owned(),
                    );
                }
            }
        }
    }

    // Backup snapshot checks on nest using `backups.taken`
    if let Some(Some(nest)) = snap.hosts.get("nest") {
        match &nest.backups {
            None => flag(
                StatusTone::Warn,
                "backups",
                "nest",
                "nest sent no backup snapshot listing".to_owned(),
            ),
            Some(b) => {
                if b.snapshots.is_empty() {
                    flag(
                        StatusTone::Warn,
                        "backups",
                        "nest",
                        "no snapshots found on nest".to_owned(),
                    );
                } else {
                    for configured in &b.taken {
                        let share = share_name_from_entry(configured);
                        let has_snap = b
                            .snapshots
                            .iter()
                            .any(|s| share_name_from_entry(s) == share);
                        if !has_snap {
                            flag(
                                StatusTone::Warn,
                                "backups",
                                "nest",
                                format!("nest: configured share {share} has no snapshots"),
                            );
                        }
                    }
                }
            }
        }
    }

    problems
}

fn check_timers(
    host: &str,
    where_name: &str,
    timers: &[TimerEntry],
    flag: &mut impl FnMut(StatusTone, &str, &str, String),
) {
    for t in timers {
        let name = t
            .activates
            .as_deref()
            .unwrap_or("")
            .trim_end_matches(".service")
            .replace("\\x2d", "-");
        let topic = if name.starts_with("nix-gc") {
            "nix"
        } else if name.contains("backup")
            || name.contains("btrbk")
            || name.contains("scrub")
            || name.contains("keep")
            || name.contains("dump")
        {
            "backups"
        } else {
            "timers"
        };
        let svc = t.service.as_ref();
        let active = svc.and_then(|s| s.active_state.as_deref()).unwrap_or("");
        let result = svc.and_then(|s| s.result.as_deref()).unwrap_or("");
        if t.last.unwrap_or(0) != 0
            && (active == "failed" || (!result.is_empty() && result != "success"))
        {
            let reason = if result.is_empty() { "failure" } else { result };
            flag(
                StatusTone::Fail,
                topic,
                host,
                format!("{where_name}: {name} ended with {reason}"),
            );
        }
    }
}

/// Validates and atomically updates `targets.json` under an exclusive file lock.
pub fn mutate_dump_targets(
    dump_dir: &Path,
    action: DumpAction,
    req: &DumpChangeRequest,
) -> BffResult<ActionResult> {
    std::fs::create_dir_all(dump_dir)
        .map_err(|e| BffError::internal(format!("failed to create dump dir: {e}")))?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dump_dir.join(".targets.lock"))
        .map_err(|e| BffError::internal(format!("failed to open dump lock: {e}")))?;
    lock_file
        .lock_exclusive()
        .map_err(|e| BffError::internal(format!("failed to lock targets.json: {e}")))?;

    let mut targets: BTreeMap<String, DumpTarget> =
        read_json_file(&dump_dir.join("targets.json")).unwrap_or_default();
    let manager: DumpManager = read_json_file::<serde_json::Value>(&dump_dir.join("agents.json"))
        .and_then(|v| v.get("manager").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    let name = req.name.trim().to_owned();
    let reply = match action {
        DumpAction::Add => {
            if !validate_target_name(&name) || targets.contains_key(&name) {
                return Err(BffError::bad_request(
                    "target name must be unique lowercase letters, digits, and dashes",
                ));
            }
            let keep = req
                .keep
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("14d 8w 12m")
                .to_owned();
            if !validate_keep(&keep) {
                return Err(BffError::bad_request("keep must look like `14d 8w 12m`"));
            }
            let kind = req.kind.as_deref().unwrap_or("btrbk");
            if kind == "restic" {
                let repository = req.repository.as_deref().unwrap_or("").trim().to_owned();
                if !validate_repository(&repository) {
                    return Err(BffError::bad_request(
                        "invalid restic repository (expected rclone: or s3:https://)",
                    ));
                }
                targets.insert(
                    name.clone(),
                    DumpTarget {
                        kind: "restic".to_owned(),
                        repository: Some(repository),
                        keep: Some(keep),
                        state: Some("active".to_owned()),
                        ..Default::default()
                    },
                );
                if let Some(pass) = req
                    .password
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if pass.contains('\n') || pass.contains('\r') {
                        return Err(BffError::bad_request(
                            "encryption password cannot contain newlines",
                        ));
                    }
                    let mut pw_map: BTreeMap<String, String> =
                        read_json_file(&dump_dir.join("restic-passwords.json")).unwrap_or_default();
                    pw_map.insert(name.clone(), pass.to_owned());
                    write_json_atomic(&dump_dir.join("restic-passwords.json"), &pw_map, 0o600)?;
                }
            } else {
                let host = req.host.as_deref().unwrap_or("").trim().to_owned();
                let user = req
                    .user
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("dump")
                    .to_owned();
                if !validate_host(&host) || !validate_user(&user) {
                    return Err(BffError::bad_request("invalid btrbk host or user"));
                }
                targets.insert(
                    name.clone(),
                    DumpTarget {
                        kind: "btrbk".to_owned(),
                        host: Some(host),
                        user: Some(user),
                        keep: Some(keep),
                        state: Some("active".to_owned()),
                        ..Default::default()
                    },
                );
            }
            ActionResult {
                ok: true,
                message: "added; nest looks at it within five minutes".to_owned(),
                redirect: Some(format!("/dump/{name}")),
            }
        }
        DumpAction::Disk => {
            let target = targets
                .get_mut(&name)
                .ok_or_else(|| BffError::not_found("dump target not found"))?;
            let disks = manager
                .targets
                .get(&name)
                .map(|m| m.disks.as_slice())
                .unwrap_or(&[]);
            let disk_id = req.disk.as_deref().unwrap_or("");
            let disk = disks
                .iter()
                .find(|d| d.id.as_deref() == Some(disk_id) && d.blank == Some(true))
                .ok_or_else(|| BffError::bad_request("pick one of the blank disks nest found"))?;
            let serial = disk.serial.as_deref().unwrap_or("");
            if req.confirm.as_deref().map(str::trim) != Some(serial) {
                return Err(BffError::bad_request("serial does not match selected disk"));
            }
            target.disk = disk.id.clone();
            target.serial = disk.serial.clone();
            target.confirm = disk.serial.clone();
            ActionResult {
                ok: true,
                message: "confirmed; nest formats it within five minutes".to_owned(),
                redirect: Some(format!("/dump/{name}")),
            }
        }
        DumpAction::Remove => {
            let target = targets
                .get_mut(&name)
                .ok_or_else(|| BffError::not_found("dump target not found"))?;
            target.state = Some("removed".to_owned());
            if let Some(wipe) = req.wipe.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                target.wipe = Some(wipe.to_owned());
            }
            ActionResult {
                ok: true,
                message: "removed; nest stops sending copies".to_owned(),
                redirect: Some(format!("/dump/{name}")),
            }
        }
        DumpAction::Forget => {
            if targets.remove(&name).is_none() {
                return Err(BffError::not_found("dump target not found"));
            }
            let pw_path = dump_dir.join("restic-passwords.json");
            if let Some(mut pw_map) = read_json_file::<BTreeMap<String, String>>(&pw_path)
                && pw_map.remove(&name).is_some()
            {
                let _ = write_json_atomic(&pw_path, &pw_map, 0o600);
            }
            let trig_path = dump_dir.join("triggers.json");
            if let Some(mut trig_map) = read_json_file::<BTreeMap<String, i64>>(&trig_path)
                && trig_map.remove(&name).is_some()
            {
                let _ = write_json_atomic(&trig_path, &trig_map, 0o644);
            }
            ActionResult {
                ok: true,
                message: format!("{name} deleted from dump targets"),
                redirect: Some("/dump/overview".to_owned()),
            }
        }
        DumpAction::Trigger => {
            let Some(target) = targets.get(&name) else {
                return Err(BffError::not_found("dump target not found"));
            };
            if target.state.as_deref() == Some("removed") {
                return Err(BffError::bad_request(
                    "cannot trigger a removed dump target",
                ));
            }
            let trig_path = dump_dir.join("triggers.json");
            let mut trig_map: BTreeMap<String, i64> =
                read_json_file(&trig_path).unwrap_or_default();
            trig_map.insert(name.clone(), unix_now());
            write_json_atomic(&trig_path, &trig_map, 0o644)?;
            return Ok(ActionResult {
                ok: true,
                message: format!("backup queued for {name}; nest starts it within five minutes"),
                redirect: None,
            });
        }
    };

    write_json_atomic(&dump_dir.join("targets.json"), &targets, 0o644)?;

    Ok(reply)
}

fn write_text_atomic(path: &Path, content: &str, mode: u32) -> BffResult<()> {
    let tmp_path = path.with_extension("new");
    let mut tmp = File::create(&tmp_path)
        .map_err(|e| BffError::internal(format!("failed to write temp file: {e}")))?;
    tmp.write_all(content.as_bytes())
        .and_then(|_| tmp.sync_all())
        .map_err(|e| BffError::internal(format!("failed to flush temp file: {e}")))?;
    let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(mode));
    std::fs::rename(&tmp_path, path)
        .map_err(|e| BffError::internal(format!("failed to replace file: {e}")))?;
    Ok(())
}

fn write_json_atomic<T: serde::Serialize>(path: &Path, data: &T, mode: u32) -> BffResult<()> {
    let json = serde_json::to_string_pretty(data)
        .map_err(|e| BffError::internal(format!("failed to serialize json: {e}")))?;
    write_text_atomic(path, &json, mode)
}

fn validate_remote_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

fn clean_ini_value(raw: &str, field: &str) -> BffResult<String> {
    let trimmed = raw.trim();
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return Err(BffError::bad_request(format!(
            "{field} must be a single line"
        )));
    }
    Ok(trimmed.to_owned())
}

fn parse_rclone_sections(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            out.push((sec.trim().to_owned(), Vec::new()));
        } else if let Some((k, v)) = trimmed.split_once('=')
            && let Some((_, entries)) = out.last_mut()
        {
            entries.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    out
}

fn render_rclone_sections(sections: &[(String, Vec<(String, String)>)]) -> String {
    let mut buf = String::new();
    for (idx, (name, entries)) in sections.iter().enumerate() {
        if idx > 0 {
            buf.push('\n');
        }
        buf.push('[');
        buf.push_str(name);
        buf.push_str("]\n");
        for (k, v) in entries {
            buf.push_str(k);
            buf.push_str(" = ");
            buf.push_str(v);
            buf.push('\n');
        }
    }
    buf
}

fn read_rclone_summaries(path: &Path) -> Vec<RcloneRemoteSummary> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_rclone_sections(&text)
        .into_iter()
        .map(|(name, entries)| {
            let kind = entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("type"))
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "unknown".to_owned());
            RcloneRemoteSummary { name, kind }
        })
        .collect()
}

/// Validates and writes a remote section into `/var/lib/dump/rclone.conf` (`0600`).
pub fn mutate_rclone_remote(dump_dir: &Path, req: &RcloneRemoteRequest) -> BffResult<ActionResult> {
    let name = req.name.trim();
    if !validate_remote_name(name) {
        return Err(BffError::bad_request(
            "remote name must be 1..32 alphanumeric, dash, dot, or underscore characters",
        ));
    }

    let mut entries: Vec<(String, String)> = Vec::new();
    match req.provider.trim() {
        "drive" => {
            let raw_token = req.token.as_deref().unwrap_or("").trim();
            if raw_token.is_empty() {
                return Err(BffError::bad_request(
                    "paste the JSON token printed by `rclone authorize \"drive\"`",
                ));
            }
            let parsed: serde_json::Value = serde_json::from_str(raw_token)
                .map_err(|_| BffError::bad_request("OAuth token must be valid JSON"))?;
            if !parsed.is_object() {
                return Err(BffError::bad_request("OAuth token must be a JSON object"));
            }
            let compact_token = serde_json::to_string(&parsed)
                .map_err(|e| BffError::internal(format!("failed to encode token: {e}")))?;
            entries.push(("type".to_owned(), "drive".to_owned()));
            let scope = clean_ini_value(
                req.scope
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("drive.file"),
                "scope",
            )?;
            entries.push(("scope".to_owned(), scope));
            if let Some(cid) = req
                .client_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entries.push(("client_id".to_owned(), clean_ini_value(cid, "client_id")?));
            }
            if let Some(csec) = req
                .client_secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entries.push((
                    "client_secret".to_owned(),
                    clean_ini_value(csec, "client_secret")?,
                ));
            }
            if let Some(rf) = req
                .root_folder_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entries.push((
                    "root_folder_id".to_owned(),
                    clean_ini_value(rf, "root_folder_id")?,
                ));
            }
            entries.push(("token".to_owned(), compact_token));
        }
        "s3" => {
            let endpoint = clean_ini_value(req.endpoint.as_deref().unwrap_or(""), "endpoint")?;
            let access =
                clean_ini_value(req.access_key_id.as_deref().unwrap_or(""), "access_key_id")?;
            let secret = clean_ini_value(
                req.secret_access_key.as_deref().unwrap_or(""),
                "secret_access_key",
            )?;
            if endpoint.is_empty() || access.is_empty() || secret.is_empty() {
                return Err(BffError::bad_request(
                    "endpoint, access key, and secret key are required for S3 remotes",
                ));
            }
            entries.push(("type".to_owned(), "s3".to_owned()));
            let prov = clean_ini_value(
                req.s3_provider
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Other"),
                "s3_provider",
            )?;
            entries.push(("provider".to_owned(), prov));
            entries.push(("endpoint".to_owned(), endpoint));
            if let Some(reg) = req
                .region
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entries.push(("region".to_owned(), clean_ini_value(reg, "region")?));
            }
            entries.push(("access_key_id".to_owned(), access));
            entries.push(("secret_access_key".to_owned(), secret));
        }
        "raw" => {
            let raw = req.raw_section.as_deref().unwrap_or("");
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                    continue;
                }
                if trimmed.starts_with('[') && trimmed.ends_with(']') {
                    continue;
                }
                let Some((k, v)) = trimmed.split_once('=') else {
                    return Err(BffError::bad_request(format!(
                        "invalid rclone.conf line: {trimmed}"
                    )));
                };
                let key = k.trim();
                if key.is_empty()
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Err(BffError::bad_request(format!("invalid rclone key: {key}")));
                }
                entries.push((key.to_owned(), v.trim().to_owned()));
            }
            if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case("type")) {
                return Err(BffError::bad_request(
                    "raw rclone section must include `type = ...`",
                ));
            }
        }
        other => {
            return Err(BffError::bad_request(format!(
                "unsupported rclone provider: {other}"
            )));
        }
    }

    std::fs::create_dir_all(dump_dir)
        .map_err(|e| BffError::internal(format!("failed to create dump dir: {e}")))?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dump_dir.join(".targets.lock"))
        .map_err(|e| BffError::internal(format!("failed to open dump lock: {e}")))?;
    lock_file
        .lock_exclusive()
        .map_err(|e| BffError::internal(format!("failed to lock rclone.conf: {e}")))?;

    let conf_path = dump_dir.join("rclone.conf");
    let existing = std::fs::read_to_string(&conf_path).unwrap_or_default();
    let mut sections = parse_rclone_sections(&existing);
    if let Some(slot) = sections.iter_mut().find(|(n, _)| n == name) {
        slot.1 = entries;
    } else {
        sections.push((name.to_owned(), entries));
    }
    write_text_atomic(&conf_path, &render_rclone_sections(&sections), 0o600)?;

    Ok(ActionResult {
        ok: true,
        message: format!("saved rclone remote '{name}'; nest syncs it within five minutes"),
        redirect: None,
    })
}

/// Removes a named remote section from `/var/lib/dump/rclone.conf`.
pub fn remove_rclone_remote(dump_dir: &Path, raw_name: &str) -> BffResult<ActionResult> {
    let name = raw_name.trim();
    if !validate_remote_name(name) {
        return Err(BffError::bad_request("invalid remote name"));
    }
    std::fs::create_dir_all(dump_dir)
        .map_err(|e| BffError::internal(format!("failed to create dump dir: {e}")))?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dump_dir.join(".targets.lock"))
        .map_err(|e| BffError::internal(format!("failed to open dump lock: {e}")))?;
    lock_file
        .lock_exclusive()
        .map_err(|e| BffError::internal(format!("failed to lock rclone.conf: {e}")))?;

    let conf_path = dump_dir.join("rclone.conf");
    let existing = std::fs::read_to_string(&conf_path).unwrap_or_default();
    let mut sections = parse_rclone_sections(&existing);
    let before = sections.len();
    sections.retain(|(n, _)| n != name);
    if sections.len() == before {
        return Err(BffError::not_found("rclone remote not found"));
    }
    write_text_atomic(&conf_path, &render_rclone_sections(&sections), 0o600)?;

    Ok(ActionResult {
        ok: true,
        message: format!("deleted rclone remote '{name}'"),
        redirect: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        BackupsReport, GcLogLine, MemInfo, SmartEntry, TimerServiceInfo, Vitals,
        parse_systemd_timestamp, timer_run_duration,
    };

    #[test]
    fn pins_array_legacy_map_and_null_deserialize_cleanly() {
        let arr_json = r#"{
            "at": 1700000000,
            "pins": [
                {"name": "hive-os", "caches": ["main", "systems"], "path": "/nix/store/aaa-nixos"},
                {"name": "nest-os", "caches": ["systems"], "path": "/nix/store/bbb-nixos"}
            ]
        }"#;
        let report: HostReport = serde_json::from_str(arr_json).unwrap();
        assert_eq!(report.pins.len(), 2);
        assert_eq!(report.pins[0].name, "hive-os");
        assert_eq!(report.pins[0].caches, vec!["main", "systems"]);
        assert_eq!(report.pins[0].path, "/nix/store/aaa-nixos");
        assert_eq!(report.pin_count_for_cache("systems"), 2);
        assert_eq!(report.pin_count_for_cache("main"), 1);

        let map_json = r#"{"at": 1700000000, "pins": {"main": 3}}"#;
        let legacy: HostReport = serde_json::from_str(map_json).unwrap();
        assert_eq!(legacy.pin_count_for_cache("main"), 3);

        let null_json = r#"{"at": 1700000000, "pins": null}"#;
        let nulled: HostReport = serde_json::from_str(null_json).unwrap();
        assert!(nulled.pins.is_empty());
    }

    #[test]
    fn null_collector_parts_do_not_drop_host_report_or_history() {
        let json = r#"{
            "at": 1700000000,
            "failed": null,
            "units": null,
            "timers": null,
            "inner_timers": null,
            "containers": null,
            "container_stats": null,
            "certs": null,
            "disks": null,
            "raid": null,
            "smart": null,
            "btrfs_errors": null,
            "scrub": null,
            "pins": null,
            "cache_stats": {"chunks": null, "caches": null, "gc": null},
            "nix_store": {"size": 100, "paths": 2, "gc": null},
            "backups": {"snapshots": null, "taken": null},
            "vitals": {"uptime": 120, "load": null, "system": "abc-nixos"}
        }"#;
        let report: HostReport = serde_json::from_str(json).unwrap();
        assert_eq!(report.at, Some(1700000000));
        assert_eq!(
            report.vitals.as_ref().and_then(|v| v.system.as_deref()),
            Some("abc-nixos")
        );
        assert!(report.failed.is_empty());
        assert!(report.disks.is_empty());
        assert!(report.pins.is_empty());

        let hist_json = r#"{
            "at": 1700000000,
            "shares": {"@docs": 500, "@broken": null},
            "snapshots": {"@docs": 120},
            "nix": {"hive": 900, "nest": null},
            "disks": null,
            "cache": null,
            "containers": null
        }"#;
        let row: HistoryRow = serde_json::from_str(hist_json).unwrap();
        assert_eq!(row.shares.get("@docs"), Some(&500));
        assert!(!row.shares.contains_key("@broken"));
        assert_eq!(row.snapshots.get("@docs"), Some(&120));
        assert_eq!(row.nix.get("hive"), Some(&900));
        assert!(!row.nix.contains_key("nest"));
    }

    #[test]
    fn systemd_at_unix_timestamps_and_durations_parse() {
        assert_eq!(
            parse_systemd_timestamp(Some(&serde_json::json!("@1712345678"))),
            Some(1_712_345_678)
        );
        assert_eq!(
            parse_systemd_timestamp(Some(&serde_json::json!("1712345678"))),
            Some(1_712_345_678)
        );
        assert_eq!(
            parse_systemd_timestamp(Some(&serde_json::json!(1_712_345_678_000_000i64))),
            Some(1_712_345_678)
        );
        assert_eq!(
            parse_systemd_timestamp(Some(&serde_json::json!("@0"))),
            None
        );
        assert_eq!(parse_systemd_timestamp(Some(&serde_json::json!(""))), None);

        let svc = TimerServiceInfo {
            exec_main_start_timestamp: Some(serde_json::json!("@1712345600")),
            exec_main_exit_timestamp: Some(serde_json::json!("@1712345642")),
            ..Default::default()
        };
        assert_eq!(timer_run_duration(&svc), Some(42));
    }

    #[test]
    fn nvme_spare_swap_backups_taken_and_manager_staleness_problems() {
        let now = 1_700_000_000;
        let hive = HostReport {
            at: Some(now - 20),
            slow_at: Some(now - 60),
            live: Some(true),
            vitals: Some(Vitals {
                mem: Some(MemInfo {
                    total: Some(10_000),
                    available: Some(5_000),
                    swap: Some(1_000),
                    swap_free: Some(150),
                }),
                ..Default::default()
            }),
            smart: vec![
                SmartEntry {
                    dev: "nvme0n1".into(),
                    passed: Some(true),
                    spare: Some(15.0),
                    ..Default::default()
                },
                SmartEntry {
                    dev: "nvme1n1".into(),
                    passed: Some(true),
                    spare: Some(7.0),
                    ..Default::default()
                },
                SmartEntry {
                    dev: "nvme2n1".into(),
                    passed: Some(true),
                    spare: Some(100.0),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let nest = HostReport {
            at: Some(now - 20),
            slow_at: Some(now - 60),
            live: Some(true),
            backups: Some(BackupsReport {
                snapshots: vec!["@docs.20260401T0500".into()],
                taken: vec!["@docs".into(), "@photos".into()],
            }),
            ..Default::default()
        };

        let mut hosts = BTreeMap::new();
        hosts.insert("hive".into(), Some(hive));
        hosts.insert("nest".into(), Some(nest));

        let mut targets = BTreeMap::new();
        targets.insert(
            "cold1".into(),
            DumpTarget {
                kind: "btrbk".into(),
                host: Some("pc2.warp".into()),
                state: Some("active".into()),
                ..Default::default()
            },
        );

        let snap = StatusSnapshot {
            now,
            hosts,
            targets,
            manager: DumpManager {
                at: Some(now - 3600),
                ..Default::default()
            },
            ..Default::default()
        };

        let problems = evaluate_problems(&snap);
        assert!(problems.iter().any(|p| {
            p.state == StatusTone::Warn && p.text.contains("nvme0n1 NVMe spare low (15%)")
        }));
        assert!(problems.iter().any(|p| {
            p.state == StatusTone::Fail && p.text.contains("nvme1n1 NVMe spare critically low (7%)")
        }));
        assert!(!problems.iter().any(|p| p.text.contains("nvme2n1")));
        assert!(
            problems
                .iter()
                .any(|p| p.state == StatusTone::Warn && p.text.contains("swap is 85% used"))
        );
        assert!(problems.iter().any(|p| {
            p.state == StatusTone::Warn
                && p.text.contains("configured share @photos has no snapshots")
        }));
        assert!(!problems.iter().any(|p| p.text.contains("@docs")));
        assert!(problems.iter().any(|p| {
            p.state == StatusTone::Fail && p.text.contains("dump manager heartbeat is")
        }));
    }

    #[test]
    fn bank_gc_lines_group_into_discrete_runs() {
        let lines = vec![
            GcLogLine {
                at: 1000,
                text: "Starting bank-gc.service...".into(),
            },
            GcLogLine {
                at: 1005,
                text: "deleting: 12 chunks".into(),
            },
            GcLogLine {
                at: 1018,
                text: "Finished bank-gc.service.".into(),
            },
            GcLogLine {
                at: 5000,
                text: "Starting bank-gc.service...".into(),
            },
            GcLogLine {
                at: 5004,
                text: "Failed with result 'exit-code'.".into(),
            },
        ];

        let runs = group_bank_gc_runs(&lines);
        assert_eq!(runs.len(), 2);
        // Newest first
        assert_eq!(runs[0].started_at, 5000);
        assert_eq!(runs[0].duration_secs, Some(4));
        assert_eq!(runs[0].status, StatusTone::Fail);
        assert_eq!(runs[0].lines.len(), 2);

        assert_eq!(runs[1].started_at, 1000);
        assert_eq!(runs[1].duration_secs, Some(18));
        assert_eq!(runs[1].status, StatusTone::Ok);
        assert_eq!(runs[1].summary, "deleting: 12 chunks");
        assert_eq!(runs[1].lines.len(), 3);
    }

    #[test]
    fn time_window_filtering_and_cert_classification_work() {
        use crate::protocol::{
            CertEntry, CertIssuerKind, TimeWindow, cert_elapsed_ratio, classify_cert_issuer,
            filter_history, is_pki_ca_entry,
        };

        let now = 1_700_000_000;
        let rows = vec![
            HistoryRow {
                at: Some(now - 80 * 86_400),
                chunks: Some(10),
                ..Default::default()
            },
            HistoryRow {
                at: Some(now - 20 * 86_400),
                chunks: Some(20),
                ..Default::default()
            },
            HistoryRow {
                at: Some(now - 3 * 86_400),
                chunks: Some(30),
                ..Default::default()
            },
            HistoryRow {
                at: Some(now - 3600),
                chunks: Some(40),
                ..Default::default()
            },
        ];
        assert_eq!(filter_history(&rows, now, TimeWindow::Hours24).len(), 1);
        assert_eq!(filter_history(&rows, now, TimeWindow::Days7).len(), 2);
        assert_eq!(filter_history(&rows, now, TimeWindow::Days30).len(), 3);
        assert_eq!(filter_history(&rows, now, TimeWindow::Days90).len(), 4);

        let (k1, l1) = classify_cert_issuer(Some("C=US, O=Let's Encrypt, CN=R10"));
        assert_eq!(k1, CertIssuerKind::LetsEncrypt);
        assert!(l1.contains("R10"));

        let (k2, l2) = classify_cert_issuer(Some("CN=bresilla-intermediate"));
        assert_eq!(k2, CertIssuerKind::StepCa);
        assert!(l2.contains("step-ca"));

        let root = CertEntry {
            name: "bresilla-root".into(),
            from: Some(now - 100),
            until: Some(now + 100),
            code: None,
            ..Default::default()
        };
        assert!(is_pki_ca_entry(&root));
        assert_eq!(cert_elapsed_ratio(root.from, root.until, now), Some(0.5));
    }

    #[test]
    fn state_refresh_preserves_ready_snapshot_and_records_error() {
        use crate::state::{InfoStore, LoadState};
        use halo_core::MockHaloTransport;
        use halo_protocol::UiError;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut store = InfoStore::new();
            let ok_snap = StatusSnapshot {
                now: 1_700_000_000,
                ..Default::default()
            };
            let mock = MockHaloTransport::new();
            mock.push_json("GET", "/bff/v1/info/snapshot", &ok_snap);
            store.refresh(&mock).await;
            assert!(matches!(store.snapshot, LoadState::Ready(_)));
            assert!(store.last_refresh_error.is_none());

            mock.push_err(
                "GET",
                "/bff/v1/info/snapshot",
                UiError::upstream("gateway timeout"),
            );
            store.refresh(&mock).await;
            assert!(matches!(store.snapshot, LoadState::Ready(_)));
            assert_eq!(store.last_refresh_error.as_deref(), Some("gateway timeout"));
        });
    }

    #[test]
    fn dump_forget_deletes_active_and_removed_targets_and_manifest_omits_theme() {
        let nav_ids: Vec<String> = crate::manifest().nav.into_iter().map(|n| n.id).collect();
        assert_eq!(nav_ids, vec!["hive", "nest", "dump"]);

        let dir = std::env::temp_dir().join(format!("halo-info-dump-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        mutate_dump_targets(
            &dir,
            DumpAction::Add,
            &DumpChangeRequest {
                name: "tron".into(),
                kind: Some("btrbk".into()),
                host: Some("tron.netbird".into()),
                user: Some("dump".into()),
                keep: Some("14d 8w 12m".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let res = mutate_dump_targets(
            &dir,
            DumpAction::Forget,
            &DumpChangeRequest {
                name: "tron".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(res.ok);

        let targets: BTreeMap<String, DumpTarget> =
            read_json_file(&dir.join("targets.json")).unwrap_or_default();
        assert!(targets.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rclone_remote_save_summary_trigger_and_secret_redaction() {
        let dir =
            std::env::temp_dir().join(format!("halo-info-rclone-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        mutate_rclone_remote(
            &dir,
            &RcloneRemoteRequest {
                name: "gdrive".into(),
                provider: "drive".into(),
                token: Some(r#"{"access_token":"secret-tok","refresh_token":"secret-ref"}"#.into()),
                scope: Some("drive.file".into()),
                ..Default::default()
            },
        )
        .unwrap();

        mutate_dump_targets(
            &dir,
            DumpAction::Add,
            &DumpChangeRequest {
                name: "gdrive".into(),
                kind: Some("restic".into()),
                repository: Some("rclone:gdrive:backups/nest".into()),
                keep: Some("7d 4w 12m".into()),
                password: Some("super-secret-restic-pass".into()),
                ..Default::default()
            },
        )
        .unwrap();

        mutate_dump_targets(
            &dir,
            DumpAction::Trigger,
            &DumpChangeRequest {
                name: "gdrive".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let snap = load_snapshot_from_dirs(&dir, &dir, 1_700_000_000);
        assert_eq!(snap.rclone_remotes.len(), 1);
        assert_eq!(snap.rclone_remotes[0].name, "gdrive");
        assert_eq!(snap.rclone_remotes[0].kind, "drive");
        assert!(snap.pending_triggers.contains_key("gdrive"));

        let snap_json = serde_json::to_string(&snap).unwrap();
        assert!(!snap_json.contains("secret-tok"));
        assert!(!snap_json.contains("secret-ref"));
        assert!(!snap_json.contains("super-secret-restic-pass"));

        remove_rclone_remote(&dir, "gdrive").unwrap();
        assert!(read_rclone_summaries(&dir.join("rclone.conf")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! BFF plugin & in-process status reader / atomic dump-target writer for `info`.

use crate::protocol::{
    DumpAction, DumpChangeRequest, DumpManager, DumpTarget, DumpTargetReport, HOSTS, HistoryRow,
    HostReport, LIVE_STALE_SEC, STALE_SEC, SizesReport, StatusProblem, StatusSnapshot, TimerEntry,
};
use axum::{
    Json, Router,
    extract::{Path as AxumPath, State},
    http::HeaderMap,
    routing::{get, post},
};
use fs2::FileExt;
use halo_core::format::{
    bar_state, format_relative_time, validate_host, validate_keep, validate_repository,
    validate_target_name, validate_user,
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, env_path, unix_now,
};
use halo_protocol::{ActionResult, PluginManifest, StatusTone};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
            .route("/bff/v1/info/dump/{action}", post(info_dump_action))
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

async fn info_dump_action(
    State(state): State<Arc<InfoRouteState>>,
    headers: HeaderMap,
    AxumPath(action): AxumPath<DumpAction>,
    Json(req): Json<DumpChangeRequest>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "info")?;
    Ok(Json(state.backend.apply_dump_action(action, req).await?))
}

pub struct InfoBackend {
    data_dir: PathBuf,
    dump_dir: PathBuf,
    cache: BffCache,
}

impl InfoBackend {
    pub fn new(data_dir: PathBuf, dump_dir: PathBuf, cache: BffCache) -> Self {
        Self {
            data_dir,
            dump_dir,
            cache,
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

    let mut snap = StatusSnapshot {
        now,
        hosts,
        sizes,
        dumped,
        history,
        targets,
        manager,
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
            if let Some(mem) = &v.mem
                && let Some(total) = mem.total.filter(|t| *t > 0)
            {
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
                let n = s
                    .n_restarts
                    .as_ref()
                    .and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    })
                    .unwrap_or(0);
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
            if pending > 0 {
                flag(
                    StatusTone::Warn,
                    "cache",
                    "hive",
                    format!("{pending} cache chunks are waiting to be deleted"),
                );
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
                if let Some(last_gc) = cs.gc.last()
                    && (last_gc.text.to_ascii_lowercase().contains("error")
                        || last_gc.text.to_ascii_lowercase().contains("fail"))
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

    // Backup snapshot checks on nest
    if let Some(Some(nest)) = snap.hosts.get("nest") {
        match &nest.backups {
            None => flag(
                StatusTone::Warn,
                "backups",
                "nest",
                "nest sent no backup snapshot listing".to_owned(),
            ),
            Some(b) if b.snapshots.is_empty() => flag(
                StatusTone::Warn,
                "backups",
                "nest",
                "no snapshots found on nest".to_owned(),
            ),
            _ => {}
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
            let is_removed = targets.get(&name).and_then(|t| t.state.as_deref()) == Some("removed");
            if !is_removed {
                return Err(BffError::bad_request(
                    "only removed targets can be forgotten",
                ));
            }
            targets.remove(&name);
            ActionResult {
                ok: true,
                message: format!("{name} removed from list"),
                redirect: Some("/dump/overview".to_owned()),
            }
        }
    };

    let tmp_path = dump_dir.join("targets.json.new");
    let json = serde_json::to_string_pretty(&targets)
        .map_err(|e| BffError::internal(format!("failed to serialize targets: {e}")))?;
    let mut tmp = File::create(&tmp_path)
        .map_err(|e| BffError::internal(format!("failed to write temp targets: {e}")))?;
    tmp.write_all(json.as_bytes())
        .and_then(|_| tmp.sync_all())
        .map_err(|e| BffError::internal(format!("failed to flush targets: {e}")))?;
    let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp_path, dump_dir.join("targets.json")).map_err(|e| {
        BffError::internal(format!("failed to atomically replace targets.json: {e}"))
    })?;

    Ok(reply)
}

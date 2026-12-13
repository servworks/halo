//! Dioxus web plugin and views for the `info` (hive, nest & dump status) app.

use crate::protocol::{
    DumpAction, DumpChangeRequest, HostReport, SizesReport, StatusProblem, StatusSnapshot,
    ViewLayout,
};
use crate::state::{InfoStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_duration, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, StatusDot, UsageBar},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

pub struct InfoWebPlugin;

impl HaloWebPlugin for InfoWebPlugin {
    fn id(&self) -> &'static str {
        "info"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn nav_tabs(&self) -> Vec<(String, String)> {
        crate::manifest()
            .nav
            .into_iter()
            .map(|n| (n.id, n.label))
            .collect()
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            InfoView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

fn val_u64(v: Option<&serde_json::Value>) -> Option<u64> {
    let val = v?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.parse::<u64>().ok()))
}

fn host_tone(problems: &[StatusProblem], host: &str) -> StatusTone {
    let mut worst = StatusTone::Ok;
    for p in problems {
        if p.host == host {
            match p.state {
                StatusTone::Fail => return StatusTone::Fail,
                StatusTone::Warn => worst = StatusTone::Warn,
                _ => {}
            }
        }
    }
    worst
}

fn render_machine_tile(
    host: &str,
    data: Option<&HostReport>,
    now: i64,
    tone: StatusTone,
) -> Element {
    let Some(h) = data else {
        return rsx! {
            div { class: "tile",
                h3 { StatusDot { tone: StatusTone::Fail } "{host}" }
                dl { dt { "report" } dd { "none" } }
            }
        };
    };
    let v = h.vitals.as_ref();
    let mem = v.and_then(|x| x.mem.as_ref());
    let mem_total = mem.and_then(|m| m.total).unwrap_or(0);
    let mem_avail = mem.and_then(|m| m.available).unwrap_or(0);
    let mem_used = mem_total.saturating_sub(mem_avail);
    let mem_ratio = if mem_total > 0 {
        mem_used as f64 / mem_total as f64
    } else {
        0.0
    };
    let load_str = v
        .map(|x| {
            let nums: Vec<String> = x.load.iter().map(|n| format!("{n:.2}")).collect();
            let base = nums.join(" · ");
            match x.cpus {
                Some(c) if !base.is_empty() => format!("{base} on {c} CPUs"),
                _ if !base.is_empty() => base,
                _ => "—".to_owned(),
            }
        })
        .unwrap_or_else(|| "—".to_owned());
    let uptime_str = v
        .and_then(|x| x.uptime)
        .map(format_duration)
        .unwrap_or_else(|| "—".to_owned());
    let temp_str = v
        .and_then(|x| x.temp)
        .map(|t| format!("{t:.0} °C"))
        .unwrap_or_else(|| "—".to_owned());
    let kernel_str = v
        .and_then(|x| x.kernel.clone())
        .unwrap_or_else(|| "—".to_owned());

    rsx! {
        div { class: "tile",
            h3 { StatusDot { tone } "{host}" }
            dl {
                dt { "report" } dd { "{format_relative_time(h.at, now)}" }
                dt { "up" } dd { "{uptime_str}" }
                dt { "load" } dd { "{load_str}" }
                dt { "memory" }
                dd {
                    if mem_total > 0 {
                        UsageBar { ratio: mem_ratio }
                        div { class: "mute", style: "margin-top:2px;font-size:var(--site-font-tiny)",
                            "{format_bytes(mem_used)} of {format_bytes(mem_total)}"
                        }
                    } else {
                        "—"
                    }
                }
                dt { "CPU" } dd { "{temp_str}" }
                dt { "failed units" } dd { "{h.failed.len()}" }
                dt { "kernel" } dd { "{kernel_str}" }
            }
        }
    }
}

fn render_problems_set(problems: &[&StatusProblem]) -> Element {
    let tone = if problems.iter().any(|p| p.state == StatusTone::Fail) {
        StatusTone::Fail
    } else if problems.iter().any(|p| p.state == StatusTone::Warn) {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };
    rsx! {
        section { class: "set",
            h3 {
                StatusDot { tone }
                "Problems"
            }
            div {
                if problems.is_empty() {
                    div { class: "empty mute", "nothing failed and nothing to look at" }
                } else {
                    ul { class: "problems",
                        for p in problems {
                            li {
                                StatusDot { tone: p.state }
                                span { "{p.text}" }
                                Badge { label: p.host.clone(), tone: p.state }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_containers_view(hive: Option<&HostReport>, sizes: Option<&SizesReport>) -> Element {
    let Some(h) = hive else {
        return rsx! { div { class: "card empty mute", "No hive report available." } };
    };
    rsx! {
        section { class: "set",
            h3 { "Containers on hive" span { class: "note", "{h.containers.len()}" } }
            div {
                if h.containers.is_empty() {
                    div { class: "empty mute", "No containers reported." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "container" }
                                th { "state" }
                                th { class: "num", "memory" }
                                th { class: "num", "peak" }
                                th { class: "num", "tasks" }
                                th { class: "num", "restarts" }
                                th { class: "num", "disk" }
                            }
                        }
                        tbody {
                            for c in &h.containers {
                                {
                                    let unit = c.unit.as_deref().unwrap_or("-");
                                    let name = unit
                                        .trim_start_matches("container@")
                                        .trim_end_matches(".service");
                                    let active = c.active.as_deref().unwrap_or("unknown");
                                    let tone = if active == "active" { StatusTone::Ok } else { StatusTone::Fail };
                                    let stat = h.container_stats.iter().find(|s| {
                                        s.unit.as_deref().is_some_and(|u| u == unit || u == name)
                                    });
                                    let mem = stat
                                        .and_then(|s| val_u64(s.memory_current.as_ref()))
                                        .map(format_bytes)
                                        .unwrap_or_else(|| "—".to_owned());
                                    let peak = stat
                                        .and_then(|s| val_u64(s.memory_peak.as_ref()))
                                        .map(format_bytes)
                                        .unwrap_or_else(|| "—".to_owned());
                                    let tasks = stat
                                        .and_then(|s| val_u64(s.tasks_current.as_ref()))
                                        .map(|n| n.to_string())
                                        .unwrap_or_else(|| "—".to_owned());
                                    let restarts = stat
                                        .and_then(|s| val_u64(s.n_restarts.as_ref()))
                                        .map(|n| n.to_string())
                                        .unwrap_or_else(|| "0".to_owned());
                                    let disk = sizes
                                        .and_then(|sz| sz.container_disk.iter().find(|d| d.name == name))
                                        .map(|d| format_bytes(d.size))
                                        .unwrap_or_else(|| "—".to_owned());
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } b { "{name}" } }
                                            td { Badge { label: active.to_owned(), tone } }
                                            td { class: "num", "{mem}" }
                                            td { class: "num mute", "{peak}" }
                                            td { class: "num", "{tasks}" }
                                            td { class: "num", "{restarts}" }
                                            td { class: "num", "{disk}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_timers_view(snap: &StatusSnapshot, hosts: &[&str]) -> Element {
    let mut rows: Vec<(String, &crate::protocol::TimerEntry)> = Vec::new();
    for host in hosts {
        if let Some(Some(h)) = snap.hosts.get(*host) {
            for t in &h.timers {
                rows.push(((*host).to_owned(), t));
            }
            for t in &h.inner_timers {
                let where_name = t
                    .machine
                    .as_deref()
                    .map(|m| format!("{host}/{m}"))
                    .unwrap_or_else(|| (*host).to_owned());
                rows.push((where_name, t));
            }
        }
    }
    rsx! {
        section { class: "set",
            h3 { "Timers" span { class: "note", "{rows.len()}" } }
            div {
                if rows.is_empty() {
                    div { class: "empty mute", "No timers reported." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "timer" }
                                th { "where" }
                                th { "result" }
                                th { "last" }
                                th { "next" }
                            }
                        }
                        tbody {
                            for (host, t) in rows {
                                {
                                    let name = t.activates.as_deref().unwrap_or("—").trim_end_matches(".service");
                                    let res = t
                                        .service
                                        .as_ref()
                                        .and_then(|s| s.result.as_deref())
                                        .unwrap_or("ok");
                                    let active = t
                                        .service
                                        .as_ref()
                                        .and_then(|s| s.active_state.as_deref())
                                        .unwrap_or("");
                                    let bad = active == "failed" || (!res.is_empty() && res != "success" && res != "ok");
                                    let tone = if bad { StatusTone::Fail } else { StatusTone::Ok };
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{name}" }
                                            td { class: "mute", "{host}" }
                                            td { Badge { label: if bad { res.to_owned() } else { "ok".to_owned() }, tone } }
                                            td { class: "mute", "{format_relative_time(t.last, snap.now)}" }
                                            td { class: "mute", "{format_relative_time(t.next, snap.now)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_sites_view(hive: Option<&HostReport>, now: i64) -> Element {
    let Some(h) = hive else {
        return rsx! { div { class: "card empty mute", "No hive report available." } };
    };
    rsx! {
        section { class: "set",
            h3 { "Sites & TLS certificates" span { class: "note", "{h.certs.len()}" } }
            div {
                if h.certs.is_empty() {
                    div { class: "empty mute", "No sites configured." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "site" }
                                th { "HTTP" }
                                th { class: "num", "took" }
                                th { "issuer" }
                                th { "expires" }
                            }
                        }
                        tbody {
                            for cert in &h.certs {
                                {
                                    let ok = cert.code.is_some_and(|c| (200..500).contains(&c));
                                    let tone = if ok { StatusTone::Ok } else { StatusTone::Fail };
                                    let took_str = cert
                                        .took
                                        .map(|ms| format!("{:.0} ms", ms * 1000.0))
                                        .unwrap_or_else(|| "—".to_owned());
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{cert.name}" }
                                            td { Badge { label: cert.code.map(|c| c.to_string()).unwrap_or_else(|| "—".into()), tone } }
                                            td { class: "num mute", "{took_str}" }
                                            td { class: "mute", "{cert.issuer.as_deref().unwrap_or(\"—\")}" }
                                            td { class: "mute", "{format_relative_time(cert.until, now)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_cache_view(hive: Option<&HostReport>, now: i64) -> Element {
    let Some(cs) = hive.and_then(|h| h.cache_stats.as_ref()) else {
        return rsx! { div { class: "card empty mute", "No cache statistics reported." } };
    };
    let valid_chunks: u64 = cs
        .chunks
        .iter()
        .filter(|c| c.state == "V")
        .filter_map(|c| c.count)
        .sum();
    let valid_bytes: u64 = cs
        .chunks
        .iter()
        .filter(|c| c.state == "V")
        .filter_map(|c| c.size)
        .sum();
    let pending_chunks: u64 = cs
        .chunks
        .iter()
        .filter(|c| c.state == "D")
        .filter_map(|c| c.count)
        .sum();
    rsx! {
        div { class: "grid",
            div { class: "tile",
                h3 { "Stored" }
                dl {
                    dt { "valid size" } dd { "{format_bytes(valid_bytes)}" }
                    dt { "chunks" } dd { "{valid_chunks}" }
                    dt { "caches" } dd { "{cs.caches.len()}" }
                }
            }
            div { class: "tile",
                h3 { "Cleanup" }
                dl {
                    dt { "pending delete" } dd { "{pending_chunks} chunks" }
                    dt { "gc runs" } dd { "{cs.gc.len()}" }
                }
            }
        }
        section { class: "set",
            h3 { "Caches" span { class: "note", "{cs.caches.len()}" } }
            div {
                table {
                    thead { tr { th { "cache" } th { class: "num", "objects" } th { class: "num", "size" } th { "newest" } } }
                    tbody {
                        for c in &cs.caches {
                            tr {
                                td { b { "{c.name}" } }
                                td { class: "num", "{c.objects.unwrap_or(0)}" }
                                td { class: "num", "{format_bytes(c.size.unwrap_or(0))}" }
                                td { class: "mute", "{c.newest.as_deref().unwrap_or(\"—\")}" }
                            }
                        }
                    }
                }
            }
        }
        if !cs.gc.is_empty() {
            section { class: "set",
                h3 { "GC runs" }
                div {
                    table {
                        thead { tr { th { "when" } th { "message" } } }
                        tbody {
                            for line in &cs.gc {
                                tr {
                                    td { class: "mute", "{format_relative_time(Some(line.at), now)}" }
                                    td { code { "{line.text}" } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_nix_view(snap: &StatusSnapshot, hosts: &[&str]) -> Element {
    rsx! {
        div { class: "grid",
            for host in hosts {
                if let Some(Some(h)) = snap.hosts.get(*host) {
                    if let Some(ns) = &h.nix_store {
                        div { class: "tile",
                            h3 { "{host} Nix store" }
                            dl {
                                dt { "size" } dd { "{ns.size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                dt { "paths" } dd { "{ns.paths.map(|p| p.to_string()).unwrap_or_else(|| \"—\".into())}" }
                                dt { "gc logs" } dd { "{ns.gc.len()}" }
                            }
                        }
                    }
                }
            }
        }
        for host in hosts {
            if let Some(Some(h)) = snap.hosts.get(*host) {
                if let Some(ns) = &h.nix_store {
                    if !ns.gc.is_empty() {
                        section { class: "set",
                            h3 { "{host} nix-gc" }
                            div {
                                table {
                                    thead { tr { th { "when" } th { "output" } } }
                                    tbody {
                                        for line in &ns.gc {
                                            tr {
                                                td { class: "mute", "{format_relative_time(Some(line.at), snap.now)}" }
                                                td { code { "{line.text}" } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_disks_view(snap: &StatusSnapshot, hosts: &[&str]) -> Element {
    rsx! {
        for host in hosts {
            if let Some(Some(h)) = snap.hosts.get(*host) {
                section { class: "set",
                    h3 { "Filesystems on {host}" span { class: "note", "{h.disks.len()}" } }
                    div {
                        if h.disks.is_empty() {
                            div { class: "empty mute", "No filesystems reported." }
                        } else {
                            table {
                                thead { tr { th { "mount" } th { "source" } th { "usage" } th { class: "num", "used / size" } } }
                                tbody {
                                    for d in &h.disks {
                                        {
                                            let ratio = if d.size > 0 { d.used as f64 / d.size as f64 } else { 0.0 };
                                            rsx! {
                                                tr {
                                                    td { code { "{d.target}" } }
                                                    td { class: "mute", code { "{d.source}" } }
                                                    td { UsageBar { ratio } }
                                                    td { class: "num", "{format_bytes(d.used)} / {format_bytes(d.size)}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !h.raid.is_empty() {
                    section { class: "set",
                        h3 { "RAID on {host}" }
                        div {
                            table {
                                thead { tr { th { "array" } th { "level" } th { "state" } th { "degraded" } th { "sync" } } }
                                tbody {
                                    for r in &h.raid {
                                        tr {
                                            td { b { "{r.name}" } }
                                            td { "{r.level.as_deref().unwrap_or(\"—\")}" }
                                            td { "{r.state.as_deref().unwrap_or(\"—\")}" }
                                            td { "{r.degraded.as_deref().unwrap_or(\"0\")}" }
                                            td { class: "mute", "{r.sync.as_deref().unwrap_or(\"idle\")}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !h.smart.is_empty() {
                    section { class: "set",
                        h3 { "Drives on {host}" }
                        div {
                            table {
                                thead { tr { th { "device" } th { "model" } th { "SMART" } th { class: "num", "temp" } th { class: "num", "hours" } } }
                                tbody {
                                    for s in &h.smart {
                                        {
                                            let tone = if s.passed == Some(false) { StatusTone::Fail } else { StatusTone::Ok };
                                            let label = match s.passed {
                                                Some(true) => "PASSED",
                                                Some(false) => "FAILED",
                                                None => "—",
                                            };
                                            let temp_str = s
                                                .temp
                                                .map(|t| format!("{t:.0} °C"))
                                                .unwrap_or_else(|| "—".to_owned());
                                            let hours_str = s
                                                .hours
                                                .map(|hr| hr.to_string())
                                                .unwrap_or_else(|| "—".to_owned());
                                            rsx! {
                                                tr {
                                                    td { code { "{s.dev}" } }
                                                    td { "{s.model.as_deref().unwrap_or(\"—\")}" }
                                                    td { Badge { label: label.to_owned(), tone } }
                                                    td { class: "num", "{temp_str}" }
                                                    td { class: "num mute", "{hours_str}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_shares_view(nest: Option<&HostReport>, sizes: Option<&SizesReport>) -> Element {
    let live_shares = sizes
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.live.as_slice())
        .unwrap_or(&[]);
    let snap_shares = sizes
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.snapshots.as_slice())
        .unwrap_or(&[]);
    rsx! {
        section { class: "set",
            h3 { "Shares" span { class: "note", "{live_shares.len()}" } }
            div {
                if live_shares.is_empty() {
                    div { class: "empty mute", "No share usage reported." }
                } else {
                    table {
                        thead { tr { th { "share" } th { class: "num", "live" } th { class: "num", "snapshots" } th { class: "num", "snap count" } } }
                        tbody {
                            for sh in live_shares {
                                {
                                    let sn = snap_shares.iter().find(|x| x.share == sh.share);
                                    rsx! {
                                        tr {
                                            td { b { "{sh.share}" } }
                                            td { class: "num", "{sh.total.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                            td { class: "num", "{sn.and_then(|x| x.exclusive.or(x.total)).map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                            td { class: "num mute", "{sn.and_then(|x| x.count).map(|n| n.to_string()).unwrap_or_else(|| \"0\".into())}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(n) = nest {
            if !n.units.is_empty() {
                section { class: "set",
                    h3 { "Storage units" }
                    div {
                        table {
                            thead { tr { th { "unit" } th { "state" } th { "sub" } } }
                            tbody {
                                for u in &n.units {
                                    {
                                        let active = u.active_state.as_deref().unwrap_or("unknown");
                                        let tone = if active == "active" { StatusTone::Ok } else { StatusTone::Warn };
                                        rsx! {
                                            tr {
                                                td { StatusDot { tone } "{u.id.as_deref().unwrap_or(\"—\")}" }
                                                td { Badge { label: active.to_owned(), tone } }
                                                td { class: "mute", "{u.sub_state.as_deref().unwrap_or(\"—\")}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn render_backups_view(nest: Option<&HostReport>) -> Element {
    let Some(b) = nest.and_then(|n| n.backups.as_ref()) else {
        return rsx! { div { class: "card empty mute", "No backup snapshots reported." } };
    };
    rsx! {
        div { class: "grid",
            div { class: "tile",
                h3 { "Snapshots on nest" }
                dl {
                    dt { "total" } dd { "{b.snapshots.len()}" }
                    dt { "taken" } dd { "{b.taken.len()}" }
                }
            }
        }
        if !b.snapshots.is_empty() {
            section { class: "set",
                h3 { "Recent snapshots" span { class: "note", "{b.snapshots.len()}" } }
                div {
                    pre { "{b.snapshots.join(\"\\n\")}" }
                }
            }
        }
    }
}

#[component]
pub fn InfoView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(InfoStore::new);
    let mut loaded = use_signal(|| false);
    let mut subtab = use_signal(|| "overview".to_owned());
    let mut last_section = use_signal(String::new);
    let mut new_name = use_signal(String::new);
    let mut new_kind = use_signal(|| "btrbk".to_owned());
    let mut new_host = use_signal(String::new);
    let mut new_user = use_signal(|| "dump".to_owned());
    let mut new_repo = use_signal(String::new);
    let mut new_keep = use_signal(|| "14d 8w 12m".to_owned());

    if last_section() != active_tab {
        last_section.set(active_tab.clone());
        subtab.set("overview".to_owned());
    }

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&client).await;
                store.set(st);
            });
            let poll_client = t_init.clone();
            spawn(async move {
                loop {
                    gloo_timers::future::TimeoutFuture::new(30_000).await;
                    let mut st = store.read().clone();
                    st.refresh(&poll_client).await;
                    store.set(st);
                }
            });
        }
    });

    let current = store.read().clone();
    let is_machine = current.layout == ViewLayout::Machine;

    let (band_title, band_icon) = match active_tab.as_str() {
        "nest" => (if is_machine { "nest" } else { "Storage" }, "drive"),
        "dump" => ("dump", "drive"),
        _ => (if is_machine { "hive" } else { "Servers" }, "server"),
    };

    let target_names: Vec<String> = current
        .snapshot
        .data()
        .map(|s| s.targets.keys().cloned().collect())
        .unwrap_or_default();

    let band_tabs: Vec<(String, String, String)> = match (is_machine, active_tab.as_str()) {
        (true, "nest") => vec![
            ("overview".into(), "Overview".into(), "overview".into()),
            ("shares".into(), "Shares".into(), "folder".into()),
            ("backups".into(), "Backups".into(), "history".into()),
            ("nix".into(), "Nix".into(), "snow".into()),
            ("disks".into(), "Disks".into(), "disk".into()),
        ],
        (true, "dump") => {
            let mut v = vec![("overview".into(), "Overview".into(), "overview".into())];
            for name in &target_names {
                v.push((format!("target:{name}"), name.clone(), "drive".into()));
            }
            v
        }
        (true, _) => vec![
            ("overview".into(), "Overview".into(), "overview".into()),
            ("containers".into(), "Containers".into(), "box".into()),
            ("timers".into(), "Timers".into(), "clock".into()),
            ("sites".into(), "Sites".into(), "globe".into()),
            ("cache".into(), "Cache".into(), "database".into()),
            ("nix".into(), "Nix".into(), "snow".into()),
            ("disks".into(), "Disks".into(), "disk".into()),
        ],
        (false, "nest" | "dump") => vec![
            ("shares".into(), "Shares".into(), "folder".into()),
            ("backups".into(), "Backups".into(), "history".into()),
            ("dump".into(), "Dump".into(), "drive".into()),
            ("cache".into(), "Cache".into(), "database".into()),
            ("nix".into(), "Nix".into(), "snow".into()),
            ("disks".into(), "Disks".into(), "disk".into()),
        ],
        (false, _) => vec![
            ("overview".into(), "Overview".into(), "overview".into()),
            ("containers".into(), "Containers".into(), "box".into()),
            ("timers".into(), "Timers".into(), "clock".into()),
            ("sites".into(), "Sites".into(), "globe".into()),
        ],
    };

    let active_sub = if band_tabs.iter().any(|(k, _, _)| k == &subtab()) {
        subtab()
    } else {
        band_tabs
            .first()
            .map(|(k, _, _)| k.clone())
            .unwrap_or_else(|| "overview".to_owned())
    };

    let (fail_count, warn_count, reported_str) = if let Some(snap) = current.snapshot.data() {
        let host_filter: Option<&str> = if is_machine {
            match active_tab.as_str() {
                "hive" => Some("hive"),
                "nest" => Some("nest"),
                "dump" => Some("dump"),
                _ => None,
            }
        } else {
            None
        };
        let fails = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Fail && host_filter.is_none_or(|h| p.host == h))
            .count();
        let warns = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Warn && host_filter.is_none_or(|h| p.host == h))
            .count();
        let rep = match active_tab.as_str() {
            "nest" => snap
                .hosts
                .get("nest")
                .and_then(|x| x.as_ref())
                .map(|h| format!("reported nest {}", format_relative_time(h.at, snap.now)))
                .unwrap_or_default(),
            "hive" => snap
                .hosts
                .get("hive")
                .and_then(|x| x.as_ref())
                .map(|h| format!("reported hive {}", format_relative_time(h.at, snap.now)))
                .unwrap_or_default(),
            _ => String::new(),
        };
        (fails, warns, rep)
    } else {
        (0, 0, String::new())
    };

    rsx! {
        div { class: "band",
            div { class: "head",
                div { class: "title",
                    Icon { name: band_icon.to_owned(), size: 20 }
                    strong { "{band_title}" }
                }
                div { class: "summary",
                    Badge {
                        label: format!("{fail_count} failed"),
                        tone: if fail_count > 0 { StatusTone::Fail } else { StatusTone::Ok },
                    }
                    Badge {
                        label: format!("{warn_count} to look at"),
                        tone: if warn_count > 0 { StatusTone::Warn } else { StatusTone::Ok },
                    }
                    if !reported_str.is_empty() {
                        span { "{reported_str}" }
                    }
                    div { class: "seg",
                        button {
                            r#type: "button",
                            class: if is_machine { "on" } else { "" },
                            onclick: move |_| store.write().layout = ViewLayout::Machine,
                            "by machine"
                        }
                        button {
                            r#type: "button",
                            class: if !is_machine { "on" } else { "" },
                            onclick: move |_| store.write().layout = ViewLayout::Function,
                            "by function"
                        }
                    }
                }
            }
            nav { class: "tabs", aria_label: "Section tabs",
                for (key, label, icon_name) in &band_tabs {
                    {
                        let k = key.clone();
                        let cls = if active_sub == *key { "on" } else { "" };
                        rsx! {
                            button {
                                r#type: "button",
                                class: "{cls}",
                                onclick: move |_| subtab.set(k.clone()),
                                Icon { name: icon_name.clone(), size: 15 }
                                span { class: "label", "{label}" }
                            }
                        }
                    }
                }
            }
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty", "Loading status snapshot…" } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(snap) => {
                let hive = snap.hosts.get("hive").and_then(|h| h.as_ref());
                let nest = snap.hosts.get("nest").and_then(|h| h.as_ref());
                let hive_sizes = snap.sizes.get("hive").and_then(|s| s.as_ref());
                let nest_sizes = snap.sizes.get("nest").and_then(|s| s.as_ref());

                let hive_containers_up = hive
                    .map(|h| h.containers.iter().filter(|c| c.active.as_deref() == Some("active")).count())
                    .unwrap_or(0);
                let hive_containers_total = hive.map(|h| h.containers.len()).unwrap_or(0);
                let hive_sites_ok = hive
                    .map(|h| h.certs.iter().filter(|c| c.code.is_some_and(|code| (200..500).contains(&code))).count())
                    .unwrap_or(0);
                let hive_sites_total = hive.map(|h| h.certs.len()).unwrap_or(0);
                let hive_timers_total = hive.map(|h| h.timers.len() + h.inner_timers.len()).unwrap_or(0);
                let hive_timers_failed = hive
                    .map(|h| {
                        h.timers
                            .iter()
                            .chain(h.inner_timers.iter())
                            .filter(|t| {
                                t.service.as_ref().is_some_and(|s| {
                                    s.active_state.as_deref() == Some("failed")
                                        || s.result.as_deref().is_some_and(|r| !r.is_empty() && r != "success" && r != "ok")
                                })
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let cache_stored: u64 = hive
                    .and_then(|h| h.cache_stats.as_ref())
                    .map(|cs| cs.chunks.iter().filter(|c| c.state == "V").filter_map(|c| c.size).sum())
                    .unwrap_or(0);
                let hive_nix_size = hive.and_then(|h| h.nix_store.as_ref()).and_then(|n| n.size);
                let nest_nix_size = nest.and_then(|n| n.nix_store.as_ref()).and_then(|n| n.size);

                let scope_hosts: Vec<&str> = if is_machine {
                    match active_tab.as_str() {
                        "nest" => vec!["nest"],
                        "dump" => vec!["dump"],
                        _ => vec!["hive"],
                    }
                } else {
                    vec!["hive", "nest"]
                };

                match active_sub.as_str() {
                    "containers" => render_containers_view(hive, hive_sizes),
                    "timers" => render_timers_view(snap, &scope_hosts),
                    "sites" => render_sites_view(hive, snap.now),
                    "cache" => render_cache_view(hive, snap.now),
                    "nix" => render_nix_view(snap, &scope_hosts),
                    "disks" => render_disks_view(snap, &scope_hosts),
                    "shares" => render_shares_view(nest, nest_sizes),
                    "backups" => render_backups_view(nest),
                    sub if sub == "dump" || active_tab == "dump" => {
                        let target_filter = sub.strip_prefix("target:");
                        rsx! {
                            if let Some(tname) = target_filter {
                                if let Some(report) = snap.dumped.get(tname).and_then(|r| r.as_ref()) {
                                    {
                                        let mounted_str = match report.mounted {
                                            Some(true) => "yes",
                                            Some(false) => "no",
                                            None => "—",
                                        };
                                        rsx! {
                                            div { class: "grid",
                                                div { class: "tile",
                                                    h3 { "{tname}" }
                                                    dl {
                                                        dt { "report" } dd { "{format_relative_time(report.at, snap.now)}" }
                                                        dt { "mounted" } dd { "{mounted_str}" }
                                                        dt { "copies" } dd { "{report.copies.len()}" }
                                                        dt { "btrfs errors" } dd { "{report.btrfs_errors.unwrap_or(0)}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    div { class: "card empty mute", "No report yet for target '{tname}'." }
                                }
                            } else {
                                details { class: "reveal",
                                    summary {
                                        Icon { name: "plus".to_owned(), size: 16 }
                                        "Add dump target"
                                    }
                                    div { class: "panel",
                                        div { class: "fields",
                                            label { "name" }
                                            input { placeholder: "offsite-1", value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
                                            label { "kind" }
                                            select { value: "{new_kind}", onchange: move |e| new_kind.set(e.value()),
                                                option { value: "btrbk", "btrbk" }
                                                option { value: "restic", "restic" }
                                            }
                                            if new_kind() == "btrbk" {
                                                label { "host" }
                                                input { placeholder: "pc2.warp", value: "{new_host}", oninput: move |e| new_host.set(e.value()) }
                                                label { "user" }
                                                input { value: "{new_user}", oninput: move |e| new_user.set(e.value()) }
                                            } else {
                                                label { "repository" }
                                                input { placeholder: "s3:https://silo.bresilla.com/backups", value: "{new_repo}", oninput: move |e| new_repo.set(e.value()) }
                                            }
                                            label { "keep" }
                                            input { value: "{new_keep}", oninput: move |e| new_keep.set(e.value()) }
                                            span {}
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let req = DumpChangeRequest {
                                                                name: new_name(),
                                                                kind: Some(new_kind()),
                                                                host: Some(new_host()),
                                                                user: Some(new_user()),
                                                                repository: Some(new_repo()),
                                                                keep: Some(new_keep()),
                                                                ..Default::default()
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.submit_dump(&client, DumpAction::Add, req).await {
                                                                    Ok(res) => {
                                                                        new_name.set(String::new());
                                                                        on_flash.call(Flash::success(res.message));
                                                                    }
                                                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add target"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                section { class: "set",
                                    h3 { "Configured dump targets" }
                                    div {
                                        if snap.targets.is_empty() {
                                            div { class: "empty mute", "No dump targets configured." }
                                        } else {
                                            table {
                                                thead { tr { th { "target" } th { "kind" } th { "destination" } th { "state" } th { "" } } }
                                                tbody {
                                                    for (name, target) in &snap.targets {
                                                        {
                                                            let tname = name.clone();
                                                            let is_removed = target.state.as_deref() == Some("removed");
                                                            let dest = target.host.as_deref().or(target.repository.as_deref()).unwrap_or("—");
                                                            let c = transport.clone();
                                                            rsx! {
                                                                tr {
                                                                    td { b { "{name}" } }
                                                                    td { "{target.kind}" }
                                                                    td { code { "{dest}" } }
                                                                    td { Badge { label: target.state.clone().unwrap_or_else(|| "active".into()), tone: if is_removed { StatusTone::Warn } else { StatusTone::Ok } } }
                                                                    td { class: "num",
                                                                        ConfirmButton {
                                                                            label: if is_removed { "Forget".to_owned() } else { "Remove".to_owned() },
                                                                            on_confirm: move |_| {
                                                                                let client = c.clone();
                                                                                let act = if is_removed { DumpAction::Forget } else { DumpAction::Remove };
                                                                                let req = DumpChangeRequest { name: tname.clone(), ..Default::default() };
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.submit_dump(&client, act, req).await {
                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                                                                    }
                                                                                    store.set(st);
                                                                                });
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        let show_hive = !is_machine || active_tab != "nest";
                        let show_nest = !is_machine || active_tab == "nest";
                        let filtered_problems: Vec<&StatusProblem> = snap
                            .problems
                            .iter()
                            .filter(|p| {
                                (show_hive && p.host == "hive")
                                    || (show_nest && p.host == "nest")
                            })
                            .collect();
                        rsx! {
                            div { class: "grid",
                                if show_hive {
                                    {render_machine_tile("hive", hive, snap.now, host_tone(&snap.problems, "hive"))}
                                    div { class: "tile",
                                        h3 { "hive at a glance" }
                                        dl {
                                            dt { "containers" } dd { "{hive_containers_up} of {hive_containers_total} running" }
                                            dt { "sites" } dd { "{hive_sites_ok} of {hive_sites_total} answering" }
                                            dt { "timers" } dd { "{hive_timers_total}, {hive_timers_failed} failed" }
                                            dt { "cache" } dd { "{format_bytes(cache_stored)}" }
                                            dt { "Nix store" } dd { "{hive_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                        }
                                    }
                                }
                                if show_nest {
                                    {render_machine_tile("nest", nest, snap.now, host_tone(&snap.problems, "nest"))}
                                    div { class: "tile",
                                        h3 { "nest at a glance" }
                                        dl {
                                            dt { "disks" } dd { "{nest.map(|n| n.disks.len()).unwrap_or(0)} mounted" }
                                            dt { "dump targets" } dd { "{snap.targets.len()} configured" }
                                            dt { "Nix store" } dd { "{nest_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                        }
                                    }
                                }
                            }
                            {render_problems_set(&filtered_problems)}
                        }
                    }
                }
            }
        }
    }
}

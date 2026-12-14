//! Dioxus web plugin and views for the `info` (hive, nest & dump status) app.

use crate::protocol::{
    DumpAction, DumpChangeRequest, HostReport, SizesReport, StatusProblem, StatusSnapshot,
    ViewLayout,
};
use crate::state::{InfoStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_duration, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, StatusDot, UsageBar},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};
use std::collections::BTreeMap;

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
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            InfoView {
                transport: host.transport,
                active_tab: host.active_tab,
                is_admin,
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

fn usec_to_sec(v: Option<i64>) -> Option<i64> {
    v.filter(|&n| n > 0)
        .map(|n| if n > 10_000_000_000 { n / 1_000_000 } else { n })
}

fn unescape_unit(raw: &str) -> String {
    raw.replace("\\x2d", "-")
        .trim_end_matches(".service")
        .trim_end_matches(".timer")
        .to_owned()
}

fn fmt_abs_ts(ts: i64) -> String {
    if ts <= 0 {
        return "—".to_owned();
    }
    let days_since = ts.div_euclid(86400);
    let secs_of_day = ts.rem_euclid(86400);
    let h = secs_of_day / 3600;
    let m = (secs_of_day % 3600) / 60;
    // Civil date from Unix days (Howard Hinnant algorithm)
    let z = days_since + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

fn fmt_delta(cur: u64, prev: Option<u64>) -> String {
    let Some(p) = prev else {
        return "—".to_owned();
    };
    if cur >= p {
        format!("+{}", format_bytes(cur - p))
    } else {
        format!("-{}", format_bytes(p - cur))
    }
}

fn render_sparkline(vals: &[u64], width: u32, height: u32) -> Element {
    if vals.len() < 2 {
        return rsx! { span { class: "mute", "—" } };
    }
    let min = *vals.iter().min().unwrap_or(&0) as f64;
    let max = *vals.iter().max().unwrap_or(&1) as f64;
    let span = (max - min).max(1.0);
    let step = width as f64 / (vals.len() - 1) as f64;
    let pad = 2.0;
    let usable_h = (height as f64 - pad * 2.0).max(1.0);
    let pts: Vec<String> = vals
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = i as f64 * step;
            let y = pad + usable_h - ((v as f64 - min) / span) * usable_h;
            format!("{x:.1},{y:.1}")
        })
        .collect();
    let poly = pts.join(" ");
    rsx! {
        svg {
            class: "spark",
            width: "{width}",
            height: "{height}",
            view_box: "0 0 {width} {height}",
            polyline { points: "{poly}" }
        }
    }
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

fn topic_tone(problems: &[StatusProblem], topic: &str, host: Option<&str>) -> (usize, StatusTone) {
    let mut cnt = 0usize;
    let mut worst = StatusTone::Ok;
    for p in problems {
        if p.topic == topic && host.is_none_or(|h| p.host == h) {
            cnt += 1;
            if p.state == StatusTone::Fail {
                worst = StatusTone::Fail;
            } else if p.state == StatusTone::Warn && worst != StatusTone::Fail {
                worst = StatusTone::Warn;
            }
        }
    }
    (cnt, worst)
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
                        " "
                        span { class: "mute", "{format_bytes(mem_used)} of {format_bytes(mem_total)}" }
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

fn render_problems_set(
    problems: &[&StatusProblem],
    on_jump: EventHandler<(String, String)>,
) -> Element {
    let mut sorted: Vec<&StatusProblem> = problems.to_vec();
    sorted.sort_by_key(|p| match p.state {
        StatusTone::Fail => 0u8,
        StatusTone::Warn => 1,
        _ => 2,
    });
    let tone = if sorted.iter().any(|p| p.state == StatusTone::Fail) {
        StatusTone::Fail
    } else if sorted.iter().any(|p| p.state == StatusTone::Warn) {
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
                if sorted.is_empty() {
                    div { class: "empty mute", "nothing failed and nothing to look at" }
                } else {
                    ul { class: "problems",
                        for p in sorted {
                            {
                                let h = p.host.clone();
                                let t = p.topic.clone();
                                let lbl = format!("{} · {}", p.host, p.topic);
                                rsx! {
                                    li {
                                        StatusDot { tone: p.state }
                                        span { "{p.text}" }
                                        a {
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                on_jump.call((h.clone(), t.clone()));
                                            },
                                            "{lbl}"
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

fn render_machine_detail_view(
    host: &str,
    data: Option<&HostReport>,
    now: i64,
    tone: StatusTone,
) -> Element {
    rsx! {
        div { class: "grid",
            {render_machine_tile(host, data, now, tone)}
        }
        if let Some(h) = data {
            section { class: "set",
                h3 {
                    StatusDot { tone: if h.failed.is_empty() { StatusTone::Ok } else { StatusTone::Fail } }
                    "Failed units"
                    span { class: "note", "{h.failed.len()}" }
                }
                div {
                    if h.failed.is_empty() {
                        div { class: "empty mute", "no failed systemd units" }
                    } else {
                        table {
                            thead { tr { th { "unit" } th { "state" } th { "description" } } }
                            tbody {
                                for u in &h.failed {
                                    tr {
                                        td { code { "{u.unit.as_deref().unwrap_or(\"—\")}" } }
                                        td { Badge { label: u.sub.clone().unwrap_or_else(|| "failed".into()), tone: StatusTone::Fail } }
                                        td { class: "mute", "{u.description.as_deref().unwrap_or(\"—\")}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !h.units.is_empty() {
                section { class: "set",
                    h3 { "Storage units" span { class: "note", "{h.units.len()}" } }
                    div {
                        table {
                            thead { tr { th { "unit" } th { "state" } th { "description" } } }
                            tbody {
                                for u in &h.units {
                                    {
                                        let active = u.active_state.as_deref().unwrap_or("unknown");
                                        let st_tone = if active == "active" { StatusTone::Ok } else { StatusTone::Fail };
                                        rsx! {
                                            tr {
                                                td { StatusDot { tone: st_tone } code { "{u.id.as_deref().unwrap_or(\"—\")}" } }
                                                td { Badge { label: u.sub_state.clone().unwrap_or_else(|| active.to_owned()), tone: st_tone } }
                                                td { class: "mute", "{u.description.as_deref().unwrap_or(\"—\")}" }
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

fn render_containers_view(
    snap: &StatusSnapshot,
    hive: Option<&HostReport>,
    sizes: Option<&SizesReport>,
) -> Element {
    let Some(h) = hive else {
        return rsx! { div { class: "card empty mute", "No hive report available." } };
    };
    let (_, sec_tone) = topic_tone(&snap.problems, "containers", Some("hive"));
    rsx! {
        section { class: "set",
            h3 {
                StatusDot { tone: sec_tone }
                "Containers on hive"
                span { class: "note", "{h.containers.len()}" }
            }
            div {
                if h.containers.is_empty() {
                    div { class: "empty mute", "No containers reported." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "container" }
                                th { "state" }
                                th { "up" }
                                th { class: "num", "memory" }
                                th { class: "num", "peak" }
                                th { class: "num", "CPU time" }
                                th { class: "num", "tasks" }
                                th { class: "num", "restarts" }
                                th { class: "num", "disk" }
                                th { "disk, 30 days" }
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
                                    let sub = c.sub.as_deref().unwrap_or(active);
                                    let stat = h.container_stats.iter().find(|s| {
                                        s.unit.as_deref().is_some_and(|u| u == unit || u == name)
                                    });
                                    let restarts_n = stat.and_then(|s| val_u64(s.n_restarts.as_ref())).unwrap_or(0);
                                    let tone = if active != "active" {
                                        StatusTone::Fail
                                    } else if restarts_n > 3 {
                                        StatusTone::Warn
                                    } else {
                                        StatusTone::Ok
                                    };
                                    let up_str = stat
                                        .and_then(|s| val_u64(s.active_enter_timestamp.as_ref()))
                                        .and_then(|us| usec_to_sec(Some(us as i64)))
                                        .map(|ts| format_duration(snap.now.saturating_sub(ts).max(0) as u64))
                                        .unwrap_or_else(|| "—".to_owned());
                                    let cpu_str = stat
                                        .and_then(|s| val_u64(s.cpu_usage_nsec.as_ref()))
                                        .map(|ns| format_duration(ns / 1_000_000_000))
                                        .unwrap_or_else(|| "—".to_owned());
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
                                    let disk = sizes
                                        .and_then(|sz| sz.container_disk.iter().find(|d| d.name == name))
                                        .map(|d| format_bytes(d.size))
                                        .unwrap_or_else(|| "—".to_owned());
                                    let hist: Vec<u64> = snap
                                        .history
                                        .iter()
                                        .filter_map(|r| r.containers.get(name).copied())
                                        .collect();
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } b { "{name}" } }
                                            td { Badge { label: sub.to_owned(), tone } }
                                            td { class: "mute", "{up_str}" }
                                            td { class: "num", "{mem}" }
                                            td { class: "num mute", "{peak}" }
                                            td { class: "num mute", "{cpu_str}" }
                                            td { class: "num", "{tasks}" }
                                            td { class: "num", "{restarts_n}" }
                                            td { class: "num", "{disk}" }
                                            td { {render_sparkline(&hist, 88, 20)} }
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
    type TimerRow = (
        u8,
        String,
        String,
        Option<i64>,
        Option<i64>,
        StatusTone,
        String,
    );
    let mut rows: Vec<TimerRow> = Vec::new();
    for host in hosts {
        if let Some(Some(h)) = snap.hosts.get(*host) {
            for t in &h.timers {
                let name = unescape_unit(t.activates.as_deref().unwrap_or("—"));
                let last_s = usec_to_sec(t.last);
                let next_s = usec_to_sec(t.next);
                let res = t
                    .service
                    .as_ref()
                    .and_then(|s| s.result.as_deref())
                    .unwrap_or("");
                let active = t
                    .service
                    .as_ref()
                    .and_then(|s| s.active_state.as_deref())
                    .unwrap_or("");
                let (sev, tone, label) = if last_s.is_none() {
                    (2, StatusTone::None, "not run".to_owned())
                } else if active == "failed" || (!res.is_empty() && res != "success" && res != "ok")
                {
                    (
                        0,
                        StatusTone::Fail,
                        if res.is_empty() {
                            "failed".into()
                        } else {
                            res.to_owned()
                        },
                    )
                } else {
                    (3, StatusTone::Ok, "ok".to_owned())
                };
                rows.push((sev, (*host).to_owned(), name, last_s, next_s, tone, label));
            }
            for t in &h.inner_timers {
                let name = unescape_unit(t.activates.as_deref().unwrap_or("—"));
                let where_name = t.machine.as_deref().unwrap_or(host).to_owned();
                let last_s = usec_to_sec(t.last);
                let next_s = usec_to_sec(t.next);
                let res = t
                    .service
                    .as_ref()
                    .and_then(|s| s.result.as_deref())
                    .unwrap_or("");
                let active = t
                    .service
                    .as_ref()
                    .and_then(|s| s.active_state.as_deref())
                    .unwrap_or("");
                let (sev, tone, label) = if last_s.is_none() {
                    (2, StatusTone::None, "not run".to_owned())
                } else if active == "failed" || (!res.is_empty() && res != "success" && res != "ok")
                {
                    (
                        0,
                        StatusTone::Fail,
                        if res.is_empty() {
                            "failed".into()
                        } else {
                            res.to_owned()
                        },
                    )
                } else {
                    (3, StatusTone::Ok, "ok".to_owned())
                };
                rows.push((sev, where_name, name, last_s, next_s, tone, label));
            }
        }
    }
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let sec_tone = if rows.iter().any(|r| r.5 == StatusTone::Fail) {
        StatusTone::Fail
    } else {
        StatusTone::Ok
    };

    rsx! {
        section { class: "set",
            h3 {
                StatusDot { tone: sec_tone }
                "Scheduled jobs"
                span { class: "note", "{rows.len()} on {hosts.join(\", \")}" }
            }
            div {
                if rows.is_empty() {
                    div { class: "empty mute", "No timers reported." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "job" }
                                th { "runs on" }
                                th { "last run" }
                                th { "next run" }
                                th { "result" }
                            }
                        }
                        tbody {
                            for (_, where_name, name, last_s, next_s, tone, label) in rows {
                                {
                                    let last_txt = match last_s {
                                        Some(ts) => format_relative_time(Some(ts), snap.now),
                                        None => "never".to_owned(),
                                    };
                                    let next_txt = match next_s {
                                        Some(ts) if ts < snap.now => "due".to_owned(),
                                        Some(ts) => format_relative_time(Some(ts), snap.now),
                                        None => "—".to_owned(),
                                    };
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{name}" }
                                            td { class: "mute", "{where_name}" }
                                            td { class: "mute", "{last_txt}" }
                                            td { class: "mute", "{next_txt}" }
                                            td { Badge { label, tone } }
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

fn cert_status(cert: &crate::protocol::CertEntry, now: i64) -> (StatusTone, String) {
    let http_bad = cert.code.is_some_and(|c| !(200..500).contains(&c));
    let expired = cert.until.is_some_and(|u| u <= now);
    let expiring_soon = match (cert.from, cert.until) {
        (Some(f), Some(u)) if u > f => {
            let total = (u - f) as f64;
            let rem = (u - now) as f64;
            rem / total < 0.25
        }
        (_, Some(u)) => u - now < 14 * 86400,
        _ => false,
    };
    if http_bad {
        (StatusTone::Fail, format!("HTTP {}", cert.code.unwrap_or(0)))
    } else if expired {
        (StatusTone::Fail, "expired".to_owned())
    } else if expiring_soon {
        (StatusTone::Warn, "renewing soon".to_owned())
    } else {
        (StatusTone::Ok, "ok".to_owned())
    }
}

fn render_sites_view(hive: Option<&HostReport>, now: i64) -> Element {
    let Some(h) = hive else {
        return rsx! { div { class: "card empty mute", "No hive report available." } };
    };
    let mut sec_tone = StatusTone::Ok;
    for c in &h.certs {
        let (t, _) = cert_status(c, now);
        if t == StatusTone::Fail {
            sec_tone = StatusTone::Fail;
        } else if t == StatusTone::Warn && sec_tone != StatusTone::Fail {
            sec_tone = StatusTone::Warn;
        }
    }
    rsx! {
        section { class: "set",
            h3 {
                StatusDot { tone: sec_tone }
                "Sites & TLS certificates"
                span { class: "note", "{h.certs.len()} · as hive sees them" }
            }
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
                                th { "valid until" }
                                th { "status" }
                            }
                        }
                        tbody {
                            for cert in &h.certs {
                                {
                                    let (tone, status_lbl) = cert_status(cert, now);
                                    let took_str = cert
                                        .took
                                        .map(|ms| format!("{:.0} ms", ms * 1000.0))
                                        .unwrap_or_else(|| "—".to_owned());
                                    let issuer = cert
                                        .issuer
                                        .as_deref()
                                        .map(|s| s.strip_prefix("CN=").unwrap_or(s))
                                        .unwrap_or("—");
                                    let code_str = cert
                                        .code
                                        .map(|c| c.to_string())
                                        .unwrap_or_else(|| "cert only".to_owned());
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{cert.name}" }
                                            td { class: "mute", "{code_str}" }
                                            td { class: "num mute", "{took_str}" }
                                            td { class: "mute", "{issuer}" }
                                            td { class: "mute", "{format_relative_time(cert.until, now)}" }
                                            td { class: "mute", "{cert.until.map(fmt_abs_ts).unwrap_or_else(|| \"—\".into())}" }
                                            td { Badge { label: status_lbl, tone } }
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

fn render_cache_view(snap: &StatusSnapshot, hive: Option<&HostReport>) -> Element {
    let Some(h) = hive else {
        return rsx! { div { class: "card empty mute", "No hive report available." } };
    };
    let Some(cs) = h.cache_stats.as_ref() else {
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
    let total_hist: Vec<u64> = snap.history.iter().filter_map(|r| r.chunks).collect();
    let prev_7d = snap
        .history
        .iter()
        .find(|r| r.at.is_some_and(|at| snap.now - at <= 7 * 86400))
        .and_then(|r| r.chunks);
    let last_gc = cs.gc.last();
    let gc_failed = last_gc.is_some_and(|l| {
        let low = l.text.to_ascii_lowercase();
        low.contains("error") || low.contains("fail")
    });
    let gc_tone = if gc_failed {
        StatusTone::Fail
    } else {
        StatusTone::Ok
    };

    rsx! {
        div { class: "grid",
            div { class: "tile",
                h3 { "Stored" }
                span { class: "big", "{format_bytes(valid_bytes)}" }
                dl {
                    dt { "chunks" } dd { "{valid_chunks}" }
                    if let Some(nars) = &cs.nars {
                        dt { "packages" } dd { "{nars.count.unwrap_or(0)} · {format_bytes(nars.size.unwrap_or(0))} unpacked" }
                    }
                    dt { "30 days" } dd { {render_sparkline(&total_hist, 160, 26)} }
                }
            }
            if let Some(wk) = &cs.week {
                div { class: "tile",
                    h3 { "This week" }
                    span { class: "big", "{wk.objects.unwrap_or(0)} pushed" }
                    dl {
                        dt { "size" } dd { "{format_bytes(wk.size.unwrap_or(0))}" }
                        dt { "7d growth" } dd { "{fmt_delta(valid_bytes, prev_7d)}" }
                    }
                }
            }
            div { class: "tile",
                h3 { StatusDot { tone: gc_tone } "Cleanup" }
                dl {
                    dt { "pending delete" } dd { "{pending_chunks} chunks" }
                    if let Some(unheld) = cs.nars.as_ref().and_then(|n| n.unheld) {
                        dt { "unused packages" } dd { "{unheld}" }
                    }
                    dt { "last run" } dd { "{last_gc.map(|l| format_relative_time(Some(l.at), snap.now)).unwrap_or_else(|| \"never\".into())}" }
                }
            }
        }
        section { class: "set",
            h3 { "Caches" span { class: "note", "{cs.caches.len()}" } }
            div {
                table {
                    thead { tr { th { "cache" } th { class: "num", "objects" } th { class: "num", "pins" } th { class: "num", "size" } th { "newest" } th { "30 days" } } }
                    tbody {
                        for c in &cs.caches {
                            {
                                let pins_n = h.pins.get(&c.name).copied().unwrap_or(0);
                                let hist: Vec<u64> = snap.history.iter().filter_map(|r| r.cache.get(&c.name).copied()).collect();
                                rsx! {
                                    tr {
                                        td { b { "{c.name}" } }
                                        td { class: "num", "{c.objects.unwrap_or(0)}" }
                                        td { class: "num", "{pins_n}" }
                                        td { class: "num", "{format_bytes(c.size.unwrap_or(0))}" }
                                        td { class: "mute", "{c.newest.as_deref().unwrap_or(\"—\")}" }
                                        td { {render_sparkline(&hist, 88, 20)} }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !cs.gc.is_empty() {
            section { class: "set",
                h3 {
                    StatusDot { tone: gc_tone }
                    "Cleanup runs (bank-gc)"
                    span { class: "note", "last {cs.gc.len().min(15)}" }
                }
                div {
                    table {
                        thead { tr { th { "started" } th { "summary" } th { "result" } } }
                        tbody {
                            for line in cs.gc.iter().rev().take(15) {
                                {
                                    let low = line.text.to_ascii_lowercase();
                                    let bad = low.contains("error") || low.contains("fail");
                                    let tone = if bad { StatusTone::Fail } else { StatusTone::Ok };
                                    rsx! {
                                        tr {
                                            td { class: "mute", "{fmt_abs_ts(line.at)}" }
                                            td { code { "{line.text}" } }
                                            td { Badge { label: if bad { "failed" } else { "ok" }, tone } }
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

fn render_nix_view(snap: &StatusSnapshot, hosts: &[&str]) -> Element {
    let mut combined_gc: Vec<(i64, String, String)> = Vec::new();
    for host in hosts {
        if let Some(Some(h)) = snap.hosts.get(*host)
            && let Some(ns) = &h.nix_store
        {
            for line in &ns.gc {
                combined_gc.push((line.at, (*host).to_owned(), line.text.clone()));
            }
        }
    }
    combined_gc.sort_by_key(|a| std::cmp::Reverse(a.0));

    rsx! {
        div { class: "grid",
            for host in hosts {
                if let Some(Some(h)) = snap.hosts.get(*host)
                    && let Some(ns) = &h.nix_store
                {
                    {
                        let disk = h.disks.iter().find(|d| d.target == "/nix/store" || d.target == "/");
                        let ratio = disk.filter(|d| d.size > 0).map(|d| d.used as f64 / d.size as f64);
                        let hist: Vec<u64> = snap.history.iter().filter_map(|r| r.nix.get(*host).copied()).collect();
                        let prev_7d = snap
                            .history
                            .iter()
                            .find(|r| r.at.is_some_and(|at| snap.now - at <= 7 * 86400))
                            .and_then(|r| r.nix.get(*host).copied());
                        let gc_timer = h.timers.iter().find(|t| {
                            t.activates.as_deref().is_some_and(|a| a.contains("nix-gc"))
                        });
                        rsx! {
                            div { class: "tile",
                                h3 { StatusDot { tone: StatusTone::Ok } "{host} Nix store" }
                                span { class: "big", "{ns.size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                dl {
                                    dt { "paths" } dd { "{ns.paths.map(|p| p.to_string()).unwrap_or_else(|| \"—\".into())}" }
                                    if let (Some(d), Some(r)) = (disk, ratio) {
                                        dt { "its disk" } dd { UsageBar { ratio: r } " " span { class: "mute", "{d.target}" } }
                                    }
                                    dt { "7 days" } dd { "{ns.size.map(|s| fmt_delta(s, prev_7d)).unwrap_or_else(|| \"—\".into())}" }
                                    dt { "30 days" } dd { {render_sparkline(&hist, 140, 24)} }
                                    if let Some(gt) = gc_timer {
                                        dt { "nix-gc" }
                                        dd { class: "mute",
                                            "last {format_relative_time(usec_to_sec(gt.last), snap.now)}, next {format_relative_time(usec_to_sec(gt.next), snap.now)}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !combined_gc.is_empty() {
            section { class: "set",
                h3 { "What nix-gc freed" span { class: "note", "last 60 days" } }
                div {
                    table {
                        thead { tr { th { "when" } th { "host" } th { "output" } } }
                        tbody {
                            for (at, host, text) in combined_gc.into_iter().take(30) {
                                tr {
                                    td { class: "mute", "{fmt_abs_ts(at)}" }
                                    td { class: "mute", "{host}" }
                                    td { code { "{text}" } }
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
                                thead { tr { th { "mount" } th { "usage" } th { class: "num", "used / size" } th { class: "num", "free" } th { "30 days" } } }
                                tbody {
                                    for d in &h.disks {
                                        {
                                            let ratio = if d.size > 0 { d.used as f64 / d.size as f64 } else { 0.0 };
                                            let (_, tone) = halo_core::format::bar_state(ratio);
                                            let key = format!("{host}:{}", d.target);
                                            let hist: Vec<u64> = snap.history.iter().filter_map(|r| r.disks.get(&key).copied()).collect();
                                            rsx! {
                                                tr {
                                                    td { StatusDot { tone } code { "{d.target}" } }
                                                    td { UsageBar { ratio } }
                                                    td { class: "num", "{format_bytes(d.used)} / {format_bytes(d.size)}" }
                                                    td { class: "num mute", "{format_bytes(d.avail)}" }
                                                    td { {render_sparkline(&hist, 88, 20)} }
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
                                thead { tr { th { "array" } th { "level" } th { "state" } th { "degraded" } th { "sync" } th { "health" } } }
                                tbody {
                                    for r in &h.raid {
                                        {
                                            let deg = r.degraded.as_deref().unwrap_or("0");
                                            let tone = if deg != "0" && !deg.is_empty() {
                                                StatusTone::Fail
                                            } else if r.sync.as_deref().is_some_and(|s| s != "idle" && !s.is_empty()) {
                                                StatusTone::Warn
                                            } else {
                                                StatusTone::Ok
                                            };
                                            rsx! {
                                                tr {
                                                    td { StatusDot { tone } b { "{r.name}" } }
                                                    td { "{r.level.as_deref().unwrap_or(\"—\")}" }
                                                    td { "{r.state.as_deref().unwrap_or(\"—\")}" }
                                                    td { "{deg}" }
                                                    td { class: "mute", "{r.sync.as_deref().unwrap_or(\"idle\")}" }
                                                    td { Badge { label: if tone == StatusTone::Ok { "healthy" } else { "degraded" }, tone } }
                                                }
                                            }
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
                                thead { tr { th { "device" } th { "model" } th { "SMART" } th { class: "num", "temp" } th { class: "num", "worn" } th { class: "num", "media errors" } th { class: "num", "hours" } } }
                                tbody {
                                    for s in &h.smart {
                                        {
                                            let is_usb = s.usb == Some(true);
                                            let tone = if s.passed == Some(false) || s.media_errors.unwrap_or(0) > 0 {
                                                StatusTone::Fail
                                            } else if (!is_usb && s.passed.is_none()) || s.temp.is_some_and(|t| t > 70.0) || s.used.is_some_and(|u| u > 80.0) {
                                                StatusTone::Warn
                                            } else {
                                                StatusTone::Ok
                                            };
                                            let label = if is_usb && s.passed.is_none() {
                                                "not available over USB"
                                            } else {
                                                match s.passed {
                                                    Some(true) => "PASSED",
                                                    Some(false) => "FAILED",
                                                    None => "unknown",
                                                }
                                            };
                                            let temp_str = s.temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "—".into());
                                            let used_str = s.used.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "—".into());
                                            let errs_str = s.media_errors.map(|m| m.to_string()).unwrap_or_else(|| "0".into());
                                            let hrs_str = s.hours.map(|hr| hr.to_string()).unwrap_or_else(|| "—".into());
                                            rsx! {
                                                tr {
                                                    td { StatusDot { tone } code { "{s.dev}" } }
                                                    td { "{s.model.as_deref().unwrap_or(\"—\")}" }
                                                    td { Badge { label: label.to_owned(), tone } }
                                                    td { class: "num", "{temp_str}" }
                                                    td { class: "num mute", "{used_str}" }
                                                    td { class: "num mute", "{errs_str}" }
                                                    td { class: "num mute", "{hrs_str}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !h.btrfs_errors.is_empty() || !h.scrub.is_empty() {
                    section { class: "set",
                        h3 { "btrfs errors and checks on {host}" }
                        div {
                            table {
                                thead { tr { th { "mount" } th { "mounted" } th { class: "num", "errors" } th { "last scrub" } } }
                                tbody {
                                    for b in &h.btrfs_errors {
                                        {
                                            let errs = b.errors.unwrap_or(0);
                                            let tone = if b.mounted == Some(false) || errs > 0 { StatusTone::Fail } else { StatusTone::Ok };
                                            let scrub_txt = h.scrub.iter().find(|sc| sc.mount == b.mount).and_then(|sc| sc.text.as_deref()).unwrap_or("—");
                                            rsx! {
                                                tr {
                                                    td { StatusDot { tone } code { "{b.mount}" } }
                                                    td { if b.mounted == Some(true) { "yes" } else { "no" } }
                                                    td { class: "num", "{errs}" }
                                                    td { class: "mute", "{scrub_txt}" }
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

fn render_shares_view(
    snap: &StatusSnapshot,
    nest: Option<&HostReport>,
    sizes: Option<&SizesReport>,
) -> Element {
    let mut live_shares: Vec<_> = sizes
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.live.clone())
        .unwrap_or_default();
    live_shares.sort_by_key(|s| std::cmp::Reverse(s.total.unwrap_or(0)));
    let snap_shares = sizes
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.snapshots.as_slice())
        .unwrap_or(&[]);
    let backup_snaps = nest
        .and_then(|n| n.backups.as_ref())
        .map(|b| b.snapshots.as_slice())
        .unwrap_or(&[]);
    let measured = sizes
        .and_then(|s| s.at)
        .map(|at| format!("measured {}", format_relative_time(Some(at), snap.now)))
        .unwrap_or_default();

    rsx! {
        section { class: "set",
            h3 { "Shares" span { class: "note", "{live_shares.len()} · {measured}" } }
            div {
                if live_shares.is_empty() {
                    div { class: "empty mute", "No share usage reported." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "share" }
                                th { class: "num", "size" }
                                th { class: "num", "its own" }
                                th { class: "num", "snapshots" }
                                th { class: "num", "7 days" }
                                th { "7 days" }
                                th { "backups" }
                            }
                        }
                        tbody {
                            for sh in &live_shares {
                                {
                                    let sn = snap_shares.iter().find(|x| x.share == sh.share);
                                    let hist: Vec<u64> = snap.history.iter().filter_map(|r| r.shares.get(&sh.share).copied()).collect();
                                    let prev_7d = snap
                                        .history
                                        .iter()
                                        .find(|r| r.at.is_some_and(|at| snap.now - at <= 7 * 86400))
                                        .and_then(|r| r.shares.get(&sh.share).copied());
                                    let is_backed = backup_snaps.iter().any(|s| s.contains(&sh.share));
                                    rsx! {
                                        tr {
                                            td { b { "{sh.share}" } }
                                            td { class: "num", "{sh.total.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                            td { class: "num mute", "{sh.exclusive.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                            td { class: "num mute", "{sn.and_then(|x| x.count).unwrap_or(0)}" }
                                            td { class: "num mute", "{sh.total.map(|t| fmt_delta(t, prev_7d)).unwrap_or_else(|| \"—\".into())}" }
                                            td { {render_sparkline(&hist, 72, 18)} }
                                            td {
                                                Badge {
                                                    label: if is_backed { "backed up" } else { "not backed up" },
                                                    tone: if is_backed { StatusTone::Ok } else { StatusTone::None },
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

fn render_backups_view(snap: &StatusSnapshot, nest: Option<&HostReport>) -> Element {
    let Some(b) = nest.and_then(|n| n.backups.as_ref()) else {
        return rsx! { div { class: "card empty mute", "No backup snapshots reported." } };
    };
    let mut by_share: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in &b.snapshots {
        let share = s
            .split('.')
            .next()
            .unwrap_or(s)
            .rsplit('/')
            .next()
            .unwrap_or(s)
            .to_owned();
        by_share.entry(share).or_default().push(s.clone());
    }
    let active_btrbk: Vec<&String> = snap
        .targets
        .iter()
        .filter(|(_, t)| t.kind == "btrbk" && t.state.as_deref() != Some("removed"))
        .map(|(k, _)| k)
        .collect();
    let backup_timers: Vec<&crate::protocol::TimerEntry> = nest
        .map(|n| {
            n.timers
                .iter()
                .filter(|t| {
                    t.activates.as_deref().is_some_and(|a| {
                        a.contains("btrbk")
                            || a.contains("backup")
                            || a.contains("restic")
                            || a.contains("dump")
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        section { class: "set",
            h3 { "Snapshots on nest, and copies on each dump target" span { class: "note", "{b.snapshots.len()} snapshots" } }
            div {
                if by_share.is_empty() {
                    div { class: "empty mute", "No snapshots found." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "share" }
                                th { class: "num", "on nest" }
                                th { "latest snapshot" }
                                for t in &active_btrbk {
                                    th { "on {t}" }
                                }
                            }
                        }
                        tbody {
                            for (share, list) in &by_share {
                                {
                                    let latest = list.last().map(String::as_str).unwrap_or("—");
                                    rsx! {
                                        tr {
                                            td { b { "{share}" } }
                                            td { class: "num", "{list.len()}" }
                                            td { class: "mute", code { "{latest}" } }
                                            for t in &active_btrbk {
                                                {
                                                    let cnt = snap
                                                        .dumped
                                                        .get(*t)
                                                        .and_then(|r| r.as_ref())
                                                        .map(|r| r.copies.iter().filter(|c| c.contains(share.as_str())).count())
                                                        .unwrap_or(0);
                                                    rsx! {
                                                        td {
                                                            Badge {
                                                                label: format!("{cnt} copies"),
                                                                tone: if cnt > 0 { StatusTone::Ok } else { StatusTone::Warn },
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
        if !backup_timers.is_empty() {
            section { class: "set",
                h3 { "Backup jobs" span { class: "note", "{backup_timers.len()}" } }
                div {
                    table {
                        thead { tr { th { "job" } th { "last run" } th { "next run" } th { "result" } } }
                        tbody {
                            for t in backup_timers {
                                {
                                    let name = unescape_unit(t.activates.as_deref().unwrap_or("—"));
                                    let res = t.service.as_ref().and_then(|s| s.result.as_deref()).unwrap_or("ok");
                                    let bad = res != "success" && res != "ok" && !res.is_empty();
                                    let tone = if bad { StatusTone::Fail } else { StatusTone::Ok };
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{name}" }
                                            td { class: "mute", "{format_relative_time(usec_to_sec(t.last), snap.now)}" }
                                            td { class: "mute", "{format_relative_time(usec_to_sec(t.next), snap.now)}" }
                                            td { Badge { label: if bad { res.to_owned() } else { "ok".into() }, tone } }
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

#[component]
pub fn InfoView(
    transport: BrowserTransport,
    active_tab: String,
    is_admin: bool,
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
    let mut wipe_serial = use_signal(String::new);
    let mut disk_confirm = use_signal(String::new);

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

    let (band_title, band_icon) = match (is_machine, active_tab.as_str()) {
        (true, "nest") => ("nest", "drive"),
        (true, "dump") => ("dump", "drive"),
        (true, _) => ("hive", "server"),
        (false, "nest" | "dump") => ("Storage", "drive"),
        (false, _) => ("Servers", "server"),
    };

    let target_entries: Vec<(String, String)> = current
        .snapshot
        .data()
        .map(|s| {
            s.targets
                .iter()
                .map(|(k, t)| (k.clone(), t.kind.clone()))
                .collect()
        })
        .unwrap_or_default();

    let band_tabs: Vec<(String, String, String, Option<&str>)> =
        match (is_machine, active_tab.as_str()) {
            (true, "nest") => vec![
                (
                    "overview".into(),
                    "Overview".into(),
                    "overview".into(),
                    None,
                ),
                (
                    "shares".into(),
                    "Shares".into(),
                    "folder".into(),
                    Some("shares"),
                ),
                (
                    "backups".into(),
                    "Backups".into(),
                    "history".into(),
                    Some("backups"),
                ),
                ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
                ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
            ],
            (true, "dump") => {
                let mut v = vec![(
                    "overview".into(),
                    "Overview".into(),
                    "overview".into(),
                    None,
                )];
                for (name, kind) in &target_entries {
                    let ico = if kind == "restic" {
                        "database"
                    } else {
                        "drive"
                    };
                    v.push((format!("target:{name}"), name.clone(), ico.into(), None));
                }
                v
            }
            (true, _) => vec![
                (
                    "overview".into(),
                    "Overview".into(),
                    "overview".into(),
                    None,
                ),
                (
                    "containers".into(),
                    "Containers".into(),
                    "box".into(),
                    Some("containers"),
                ),
                (
                    "timers".into(),
                    "Timers".into(),
                    "clock".into(),
                    Some("timers"),
                ),
                (
                    "sites".into(),
                    "Sites".into(),
                    "globe".into(),
                    Some("sites"),
                ),
                (
                    "cache".into(),
                    "Cache".into(),
                    "database".into(),
                    Some("cache"),
                ),
                ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
                ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
            ],
            (false, "nest" | "dump") => vec![
                (
                    "shares".into(),
                    "Shares".into(),
                    "folder".into(),
                    Some("shares"),
                ),
                (
                    "backups".into(),
                    "Backups".into(),
                    "history".into(),
                    Some("backups"),
                ),
                ("dump".into(), "Dump".into(), "drive".into(), None),
                (
                    "cache".into(),
                    "Cache".into(),
                    "database".into(),
                    Some("cache"),
                ),
                ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
                ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
            ],
            (false, _) => vec![
                (
                    "overview".into(),
                    "Overview".into(),
                    "overview".into(),
                    None,
                ),
                (
                    "hive-host".into(),
                    "hive".into(),
                    "server".into(),
                    Some("host"),
                ),
                (
                    "nest-host".into(),
                    "nest".into(),
                    "drive".into(),
                    Some("host"),
                ),
                (
                    "containers".into(),
                    "Containers".into(),
                    "box".into(),
                    Some("containers"),
                ),
                (
                    "timers".into(),
                    "Timers".into(),
                    "clock".into(),
                    Some("timers"),
                ),
                (
                    "sites".into(),
                    "Sites".into(),
                    "globe".into(),
                    Some("sites"),
                ),
            ],
        };

    let active_sub = if band_tabs.iter().any(|(k, _, _, _)| k == &subtab()) {
        subtab()
    } else {
        band_tabs
            .first()
            .map(|(k, _, _, _)| k.clone())
            .unwrap_or_else(|| "overview".to_owned())
    };

    let host_scope: Option<&str> = if is_machine {
        match active_tab.as_str() {
            "hive" => Some("hive"),
            "nest" => Some("nest"),
            "dump" => Some("dump"),
            _ => None,
        }
    } else {
        None
    };

    let (fail_count, warn_count, reported_str) = if let Some(snap) = current.snapshot.data() {
        let fails = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Fail && host_scope.is_none_or(|h| p.host == h))
            .count();
        let warns = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Warn && host_scope.is_none_or(|h| p.host == h))
            .count();
        let mut reps = Vec::new();
        for hname in ["hive", "nest"] {
            if host_scope.is_none_or(|s| s == hname)
                && let Some(Some(h)) = snap.hosts.get(hname)
            {
                reps.push(format!("{hname} {}", format_relative_time(h.at, snap.now)));
            }
        }
        let rep = if reps.is_empty() {
            String::new()
        } else {
            format!("reported {}", reps.join(" · "))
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
                        span { class: "mute", "{reported_str}" }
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
            nav { class: "tabs", aria_label: "Page tabs",
                for (key, label, icon_name, topic_opt) in &band_tabs {
                    {
                        let k = key.clone();
                        let is_on = active_sub == *key;
                        let cls = if is_on { "on" } else { "" };
                        let (cnt, cnt_tone) = current
                            .snapshot
                            .data()
                            .and_then(|snap| {
                                if let Some(tn) = key.strip_prefix("target:") {
                                    Some(topic_tone(&snap.problems, tn, Some("dump")))
                                } else if key == "hive-host" {
                                    Some(topic_tone(&snap.problems, "host", Some("hive")))
                                } else if key == "nest-host" {
                                    Some(topic_tone(&snap.problems, "host", Some("nest")))
                                } else {
                                    topic_opt.map(|tp| topic_tone(&snap.problems, tp, host_scope))
                                }
                            })
                            .unwrap_or((0, StatusTone::Ok));
                        let cnt_cls = format!("count {}", cnt_tone.css_class());
                        rsx! {
                            button {
                                r#type: "button",
                                class: "{cls}",
                                aria_current: if is_on { "page" } else { "" },
                                onclick: move |_| subtab.set(k.clone()),
                                Icon { name: icon_name.clone(), size: 15 }
                                span { class: "label", "{label}" }
                                if cnt > 0 {
                                    span { class: "{cnt_cls}", "{cnt}" }
                                }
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
                    "hive-host" => render_machine_detail_view("hive", hive, snap.now, host_tone(&snap.problems, "hive")),
                    "nest-host" => render_machine_detail_view("nest", nest, snap.now, host_tone(&snap.problems, "nest")),
                    "containers" => render_containers_view(snap, hive, hive_sizes),
                    "timers" => render_timers_view(snap, &scope_hosts),
                    "sites" => render_sites_view(hive, snap.now),
                    "cache" => render_cache_view(snap, hive),
                    "nix" => render_nix_view(snap, &scope_hosts),
                    "disks" => render_disks_view(snap, &scope_hosts),
                    "shares" => render_shares_view(snap, nest, nest_sizes),
                    "backups" => render_backups_view(snap, nest),
                    sub if sub == "dump" || active_tab == "dump" => {
                        let target_filter = sub.strip_prefix("target:");
                        rsx! {
                            if let Some(tname) = target_filter {
                                {
                                    let target_cfg = snap.targets.get(tname);
                                    let mgr_state = snap.manager.targets.get(tname);
                                    let report = snap.dumped.get(tname).and_then(|r| r.as_ref());
                                    let is_removed = target_cfg.and_then(|t| t.state.as_deref()) == Some("removed");
                                    let tname_disk = tname.to_owned();
                                    let tname_rm = tname.to_owned();
                                    let tname_fg = tname.to_owned();
                                    rsx! {
                                        if let Some(detail) = mgr_state.and_then(|m| m.detail.as_deref()) {
                                            if !detail.is_empty() {
                                                div { class: "flash warn", span { "{detail}" } }
                                            }
                                        }

                                        if is_admin && mgr_state.and_then(|m| m.state.as_deref()) == Some("pick-disk") {
                                            section { class: "set",
                                                h3 { "Pick disk for {tname}" }
                                                div { class: "stack",
                                                    if let Some(m) = mgr_state {
                                                        for disk in &m.disks {
                                                            {
                                                                let did = disk.id.clone().or_else(|| disk.path.clone()).unwrap_or_default();
                                                                let dserial = disk.serial.clone().unwrap_or_default();
                                                                let c = transport.clone();
                                                                let tn = tname_disk.clone();
                                                                rsx! {
                                                                    div { class: "card",
                                                                        div { class: "row",
                                                                            b { "{disk.model.as_deref().unwrap_or(&did)}" }
                                                                            span { class: "mute", "{disk.size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                                                            code { "{dserial}" }
                                                                            if disk.blank == Some(true) {
                                                                                Badge { label: "blank", tone: StatusTone::Ok }
                                                                            }
                                                                            input {
                                                                                placeholder: "Confirm serial {dserial}",
                                                                                value: "{disk_confirm}",
                                                                                oninput: move |e| disk_confirm.set(e.value()),
                                                                            }
                                                                            button {
                                                                                r#type: "button",
                                                                                class: "small",
                                                                                onclick: move |_| {
                                                                                    let client = c.clone();
                                                                                    let req = DumpChangeRequest {
                                                                                        name: tn.clone(),
                                                                                        disk: Some(did.clone()),
                                                                                        confirm: Some(disk_confirm()),
                                                                                        ..Default::default()
                                                                                    };
                                                                                    spawn(async move {
                                                                                        let mut st = store.read().clone();
                                                                                        match st.submit_dump(&client, DumpAction::Disk, req).await {
                                                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                        }
                                                                                        store.set(st);
                                                                                    });
                                                                                },
                                                                                "Use this disk"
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

                                        if let Some(rep) = report {
                                            div { class: "grid",
                                                div { class: "tile",
                                                    h3 { "{tname}" }
                                                    dl {
                                                        dt { "report" } dd { "{format_relative_time(rep.at, snap.now)}" }
                                                        dt { "mounted" } dd { if rep.mounted == Some(true) { "yes" } else { "no" } }
                                                        if let Some(d) = &rep.disk && d.size > 0 {
                                                            dt { "disk" } dd { UsageBar { ratio: d.used as f64 / d.size as f64 } " " span { class: "mute", "{format_bytes(d.used)} / {format_bytes(d.size)}" } }
                                                        }
                                                        dt { "copies" } dd { "{rep.copies.len()}" }
                                                        dt { "btrfs errors" } dd { "{rep.btrfs_errors.unwrap_or(0)}" }
                                                    }
                                                }
                                            }
                                            if !rep.copies.is_empty() {
                                                section { class: "set",
                                                    h3 { "Copies on {tname}" span { class: "note", "{rep.copies.len()}" } }
                                                    div {
                                                        pre { "{rep.copies.join(\"\\n\")}" }
                                                    }
                                                }
                                            }
                                            if let Some(run) = rep.push.as_ref().or(rep.restic.as_ref()) {
                                                section { class: "set",
                                                    h3 {
                                                        StatusDot { tone: if run.ok == Some(true) { StatusTone::Ok } else { StatusTone::Fail } }
                                                        if rep.push.is_some() { "Last push" } else { "Last backup" }
                                                        span { class: "note", "{format_relative_time(run.at, snap.now)}" }
                                                    }
                                                    div {
                                                        pre { "{run.output.join(\"\\n\")}" }
                                                    }
                                                }
                                            }
                                        } else {
                                            div { class: "card empty mute", "No report yet for target '{tname}'." }
                                        }

                                        if is_admin {
                                            div { class: "actions",
                                                if !is_removed {
                                                    details { class: "reveal danger",
                                                        summary { "Remove target" }
                                                        div { class: "panel",
                                                            div { class: "fields",
                                                                label { "wipe disk serial (optional)" }
                                                                input { placeholder: "leave empty to keep disk", value: "{wipe_serial}", oninput: move |e| wipe_serial.set(e.value()) }
                                                                span {}
                                                                {
                                                                    let c = transport.clone();
                                                                    rsx! {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "danger small",
                                                                            onclick: move |_| {
                                                                                let client = c.clone();
                                                                                let w = wipe_serial().trim().to_owned();
                                                                                let req = DumpChangeRequest {
                                                                                    name: tname_rm.clone(),
                                                                                    wipe: (!w.is_empty()).then_some(w),
                                                                                    ..Default::default()
                                                                                };
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.submit_dump(&client, DumpAction::Remove, req).await {
                                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                    store.set(st);
                                                                                });
                                                                            },
                                                                            "Confirm remove"
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    {
                                                        let c = transport.clone();
                                                        rsx! {
                                                            ConfirmButton {
                                                                label: "Forget target".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c.clone();
                                                                    let req = DumpChangeRequest { name: tname_fg.clone(), ..Default::default() };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.submit_dump(&client, DumpAction::Forget, req).await {
                                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                div { class: "actions",
                                    if let Some(key) = &snap.manager.key {
                                        details { class: "reveal ghost",
                                            summary { Icon { name: "key".to_owned(), size: 15 } "Getting a machine ready" }
                                            div { class: "panel",
                                                div { class: "key-box",
                                                    pre { "{key}" }
                                                    CopyButton { text: key.clone(), title: "Copy manager SSH key".to_owned() }
                                                }
                                                ol { class: "steps",
                                                    li { "Create a `dump` user with this SSH public key authorized on the target machine." }
                                                    li { "Connect the machine to NetBird so `nest` can reach it over the overlay." }
                                                    li { "Add the target here and pick the blank btrfs disk when prompted." }
                                                }
                                            }
                                        }
                                    }
                                    if is_admin {
                                        details { class: "reveal",
                                            summary { Icon { name: "plus".to_owned(), size: 16 } "Add dump target" }
                                            div { class: "panel",
                                                div { class: "options",
                                                    label { class: "choice",
                                                        input { r#type: "radio", name: "kind", checked: new_kind() == "btrbk", onchange: move |_| new_kind.set("btrbk".to_owned()) }
                                                        b { "btrbk" }
                                                        span { "btrfs send/receive to a dedicated disk on another machine" }
                                                    }
                                                    label { class: "choice",
                                                        input { r#type: "radio", name: "kind", checked: new_kind() == "restic", onchange: move |_| new_kind.set("restic".to_owned()) }
                                                        b { "restic" }
                                                        span { "encrypted snapshots pushed to S3 or rclone remote" }
                                                    }
                                                }
                                                div { class: "fields",
                                                    label { "name" }
                                                    input { placeholder: "offsite-1", value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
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
                                    }
                                }

                                if snap.targets.is_empty() {
                                    div { class: "card empty mute", "No dump targets configured." }
                                } else {
                                    div { class: "grid",
                                        for (name, target) in &snap.targets {
                                            {
                                                let tname = name.clone();
                                                let rep = snap.dumped.get(name).and_then(|r| r.as_ref());
                                                let mgr = snap.manager.targets.get(name);
                                                let state_lbl = mgr
                                                    .and_then(|m| m.state.clone())
                                                    .or_else(|| target.state.clone())
                                                    .unwrap_or_else(|| "active".to_owned());
                                                let (_, tone) = topic_tone(&snap.problems, name, Some("dump"));
                                                let dest = target.host.as_deref().or(target.repository.as_deref()).unwrap_or("—");
                                                rsx! {
                                                    a {
                                                        class: "tile",
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            subtab.set(format!("target:{tname}"));
                                                        },
                                                        h3 {
                                                            StatusDot { tone }
                                                            "{name}"
                                                            Badge { label: state_lbl, tone }
                                                        }
                                                        dl {
                                                            dt { "kind" } dd { "{target.kind} · {dest}" }
                                                            if let Some(r) = rep {
                                                                if let Some(d) = &r.disk && d.size > 0 {
                                                                    dt { "disk" } dd { UsageBar { ratio: d.used as f64 / d.size as f64 } }
                                                                }
                                                                dt { "last push" } dd { "{format_relative_time(r.push.as_ref().or(r.restic.as_ref()).and_then(|x| x.at), snap.now)}" }
                                                            }
                                                            dt { "keeps" } dd { "{target.keep.as_deref().unwrap_or(\"—\")}" }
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
                        let hive_containers_up = hive.map(|h| h.containers.iter().filter(|c| c.active.as_deref() == Some("active")).count()).unwrap_or(0);
                        let hive_containers_total = hive.map(|h| h.containers.len()).unwrap_or(0);
                        let hive_sites_total = hive.map(|h| h.certs.iter().filter(|c| c.code.is_some()).count()).unwrap_or(0);
                        let hive_sites_ok = hive.map(|h| h.certs.iter().filter(|c| c.code.is_some_and(|code| (200..500).contains(&code))).count()).unwrap_or(0);
                        let hive_timers_total = hive.map(|h| h.timers.len() + h.inner_timers.len()).unwrap_or(0);
                        let hive_timers_failed = hive.map(|h| {
                            h.timers.iter().chain(h.inner_timers.iter()).filter(|t| {
                                t.last.unwrap_or(0) != 0 && t.service.as_ref().is_some_and(|s| {
                                    s.active_state.as_deref() == Some("failed") || s.result.as_deref().is_some_and(|r| !r.is_empty() && r != "success" && r != "ok")
                                })
                            }).count()
                        }).unwrap_or(0);
                        let cache_stored: u64 = hive.and_then(|h| h.cache_stats.as_ref()).map(|cs| cs.chunks.iter().filter(|c| c.state == "V").filter_map(|c| c.size).sum()).unwrap_or(0);
                        let hive_nix_size = hive.and_then(|h| h.nix_store.as_ref()).and_then(|n| n.size);
                        let nest_shares_cnt = nest_sizes.and_then(|s| s.shares_du.as_ref()).map(|d| d.live.len()).unwrap_or(0);
                        let nest_shares_bytes: u64 = nest_sizes.and_then(|s| s.shares_du.as_ref()).map(|d| d.live.iter().filter_map(|x| x.total).sum()).unwrap_or(0);
                        let nest_snaps_cnt = nest.and_then(|n| n.backups.as_ref()).map(|b| b.snapshots.len()).unwrap_or(0);
                        let nest_nix_size = nest.and_then(|n| n.nix_store.as_ref()).and_then(|n| n.size);

                        let filtered_problems: Vec<&StatusProblem> = snap
                            .problems
                            .iter()
                            .filter(|p| (show_hive && p.host == "hive") || (show_nest && p.host == "nest") || (!is_machine && p.host == "dump"))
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
                                            dt { "shares" } dd { "{nest_shares_cnt}, {format_bytes(nest_shares_bytes)}" }
                                            dt { "snapshots" } dd { "{nest_snaps_cnt} on nest" }
                                            dt { "dump targets" } dd { "{snap.targets.len()} configured" }
                                            dt { "Nix store" } dd { "{nest_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                        }
                                    }
                                }
                            }
                            {render_problems_set(
                                &filtered_problems,
                                EventHandler::new(move |(_host, topic): (String, String)| {
                                    let target = match topic.as_str() {
                                        "containers" | "timers" | "sites" | "cache" | "nix" | "disks" | "shares" | "backups" => topic,
                                        "host" => "overview".to_owned(),
                                        other => format!("target:{other}"),
                                    };
                                    subtab.set(target);
                                }),
                            )}
                        }
                    }
                }
            }
        }
    }
}

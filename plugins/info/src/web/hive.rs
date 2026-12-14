//! Hive views: Containers, Timers, Sites & Live Service Matrix, and Binary Cache / Pins / GC.

use super::helpers::{
    build_spark_points, cert_status, first_window_value, fmt_abs_ts, fmt_delta, latency_tone,
    segment_color, toggle_sort, topic_tone, unescape_unit, usec_to_sec,
};
use crate::protocol::{
    CertIssuerKind, HostReport, ServiceProbe, SizesReport, StatusSnapshot, TimeWindow,
    cert_elapsed_ratio, classify_cert_issuer, filter_history, group_bank_gc_runs, is_pki_ca_entry,
    parse_systemd_timestamp, parse_systemd_u64, timer_run_duration,
};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_count, format_duration, format_relative_time};
use halo_plugin::kit::{
    Badge, BarSegment, CopyButton, EmptyState, Icon, SegmentedBar, SortTh, Sparkline, StatusDot,
};
use halo_protocol::StatusTone;
use std::collections::BTreeMap;

#[component]
pub fn ContainersView(
    snap: StatusSnapshot,
    hive: Option<HostReport>,
    sizes: Option<SizesReport>,
    window: TimeWindow,
) -> Element {
    let mut sort_col = use_signal(|| "name".to_owned());
    let mut sort_desc = use_signal(|| false);

    let Some(h) = hive else {
        return rsx! { EmptyState { icon: "box".to_owned(), title: "No hive report available".to_owned() } };
    };

    let filtered_hist = filter_history(&snap.history, snap.now, window);
    let (_, sec_tone) = topic_tone(&snap.problems, "containers", Some("hive"));

    struct ContainerRow {
        name: String,
        sub: String,
        tone: StatusTone,
        uptime_secs: Option<u64>,
        mem_bytes: Option<u64>,
        peak_bytes: Option<u64>,
        cpu_secs: Option<u64>,
        tasks: Option<u64>,
        restarts: u64,
        disk_bytes: Option<u64>,
        disk_prev: Option<u64>,
        spark: Vec<halo_plugin::kit::SparkPoint>,
    }

    let mut rows: Vec<ContainerRow> = h
        .containers
        .iter()
        .map(|c| {
            let unit = c.unit.as_deref().unwrap_or("-");
            let name = unit
                .trim_start_matches("container@")
                .trim_end_matches(".service")
                .to_owned();
            let active = c.active.as_deref().unwrap_or("unknown");
            let sub = c.sub.as_deref().unwrap_or(active).to_owned();
            let stat = h.container_stats.iter().find(|s| {
                s.unit
                    .as_deref()
                    .is_some_and(|u| u == unit || u == name.as_str())
            });
            let restarts = stat
                .and_then(|s| parse_systemd_u64(s.n_restarts.as_ref()))
                .unwrap_or(0);
            let tone = if active != "active" {
                StatusTone::Fail
            } else if restarts > 3 {
                StatusTone::Warn
            } else {
                StatusTone::Ok
            };
            let uptime_secs = stat
                .and_then(|s| parse_systemd_timestamp(s.active_enter_timestamp.as_ref()))
                .map(|ts| snap.now.saturating_sub(ts).max(0) as u64);
            let mem_bytes = stat.and_then(|s| parse_systemd_u64(s.memory_current.as_ref()));
            let peak_bytes = stat.and_then(|s| parse_systemd_u64(s.memory_peak.as_ref()));
            let cpu_secs = stat
                .and_then(|s| parse_systemd_u64(s.cpu_usage_nsec.as_ref()))
                .map(|ns| ns / 1_000_000_000);
            let tasks = stat.and_then(|s| parse_systemd_u64(s.tasks_current.as_ref()));
            let disk_bytes = sizes
                .as_ref()
                .and_then(|sz| sz.container_disk.iter().find(|d| d.name == name))
                .map(|d| d.size);
            let spark = build_spark_points(&filtered_hist, |r| r.containers.get(&name).copied());
            let disk_prev =
                first_window_value(&filtered_hist, |r| r.containers.get(&name).copied());
            ContainerRow {
                name,
                sub,
                tone,
                uptime_secs,
                mem_bytes,
                peak_bytes,
                cpu_secs,
                tasks,
                restarts,
                disk_bytes,
                disk_prev,
                spark,
            }
        })
        .collect();

    // Build top memory & disk SegmentedBars before sorting table
    let mut mem_sorted: Vec<(&str, u64)> = rows
        .iter()
        .filter_map(|r| r.mem_bytes.filter(|&b| b > 0).map(|b| (r.name.as_str(), b)))
        .collect();
    mem_sorted.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let mem_segments = build_top_segments(&mem_sorted, 6);

    let mut disk_sorted: Vec<(&str, u64)> = rows
        .iter()
        .filter_map(|r| {
            r.disk_bytes
                .filter(|&b| b > 0)
                .map(|b| (r.name.as_str(), b))
        })
        .collect();
    disk_sorted.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let disk_segments = build_top_segments(&disk_sorted, 6);

    let col = sort_col();
    let desc = sort_desc();
    rows.sort_by(|a, b| {
        let ord = match col.as_str() {
            "memory" => a.mem_bytes.unwrap_or(0).cmp(&b.mem_bytes.unwrap_or(0)),
            "peak" => a.peak_bytes.unwrap_or(0).cmp(&b.peak_bytes.unwrap_or(0)),
            "cpu" => a.cpu_secs.unwrap_or(0).cmp(&b.cpu_secs.unwrap_or(0)),
            "tasks" => a.tasks.unwrap_or(0).cmp(&b.tasks.unwrap_or(0)),
            "restarts" => a.restarts.cmp(&b.restarts),
            "disk" => a.disk_bytes.unwrap_or(0).cmp(&b.disk_bytes.unwrap_or(0)),
            _ => a.name.cmp(&b.name),
        };
        let ord = if desc { ord.reverse() } else { ord };
        ord.then_with(|| a.name.cmp(&b.name))
    });

    let win_lbl = window.label();

    rsx! {
        if !mem_segments.is_empty() || !disk_segments.is_empty() {
            div { class: "grid two-col",
                if !mem_segments.is_empty() {
                    div { class: "tile",
                        h3 { "Memory by container" }
                        SegmentedBar { segments: mem_segments }
                    }
                }
                if !disk_segments.is_empty() {
                    div { class: "tile",
                        h3 { "Disk by container" }
                        SegmentedBar { segments: disk_segments }
                    }
                }
            }
        }
        section { class: "set",
            h3 {
                StatusDot { tone: sec_tone }
                "Containers on hive"
                span { class: "note", "{rows.len()} · window {win_lbl}" }
            }
            div {
                if rows.is_empty() {
                    EmptyState { icon: "box".to_owned(), title: "No containers reported".to_owned() }
                } else {
                    table {
                        thead {
                            tr {
                                SortTh {
                                    label: "container".to_owned(),
                                    column: "name".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                                th { "state" }
                                th { "up" }
                                SortTh {
                                    label: "memory".to_owned(),
                                    column: "memory".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "peak".to_owned(),
                                    column: "peak".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "CPU time".to_owned(),
                                    column: "cpu".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "tasks".to_owned(),
                                    column: "tasks".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "restarts".to_owned(),
                                    column: "restarts".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "disk".to_owned(),
                                    column: "disk".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                th { class: "num", "Δ {win_lbl}" }
                                th { "disk ({win_lbl})" }
                            }
                        }
                        tbody {
                            for r in rows {
                                {
                                    let up_str = r.uptime_secs.map(format_duration).unwrap_or_else(|| "—".to_owned());
                                    let mem_str = r.mem_bytes.map(format_bytes).unwrap_or_else(|| "—".to_owned());
                                    let peak_str = r.peak_bytes.map(format_bytes).unwrap_or_else(|| "—".to_owned());
                                    let cpu_str = r.cpu_secs.map(format_duration).unwrap_or_else(|| "—".to_owned());
                                    let tasks_str = r.tasks.map(|n| n.to_string()).unwrap_or_else(|| "—".to_owned());
                                    let disk_str = r.disk_bytes.map(format_bytes).unwrap_or_else(|| "—".to_owned());
                                    let delta_str = r.disk_bytes.map(|d| fmt_delta(d, r.disk_prev)).unwrap_or_else(|| "—".to_owned());
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone: r.tone } b { "{r.name}" } }
                                            td { Badge { label: r.sub, tone: r.tone } }
                                            td { class: "mute", "{up_str}" }
                                            td { class: "num", "{mem_str}" }
                                            td { class: "num mute", "{peak_str}" }
                                            td { class: "num mute", "{cpu_str}" }
                                            td { class: "num", "{tasks_str}" }
                                            td { class: "num", "{r.restarts}" }
                                            td { class: "num", "{disk_str}" }
                                            td { class: "num mute", "{delta_str}" }
                                            td { Sparkline { points: r.spark, width: 96, height: 22 } }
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
pub fn TimersView(snap: StatusSnapshot, hosts: Vec<String>) -> Element {
    let mut filter_mode = use_signal(|| "all".to_owned());
    let mut search_q = use_signal(String::new);
    let mut sort_col = use_signal(|| "severity".to_owned());
    let mut sort_desc = use_signal(|| false);

    struct TimerRow {
        sev: u8,
        where_name: String,
        is_container: bool,
        name: String,
        unit: String,
        description: String,
        last_s: Option<i64>,
        next_s: Option<i64>,
        duration: Option<u64>,
        exit_code: Option<u64>,
        tone: StatusTone,
        label: String,
    }

    let mut rows: Vec<TimerRow> = Vec::new();
    for host in &hosts {
        if let Some(Some(h)) = snap.hosts.get(host.as_str()) {
            let push_timer = |rows: &mut Vec<TimerRow>,
                              t: &crate::protocol::TimerEntry,
                              where_name: String,
                              is_container: bool| {
                let name = unescape_unit(t.activates.as_deref().unwrap_or("—"));
                let unit = t.unit.clone().unwrap_or_default();
                let svc = t.service.as_ref();
                let description = svc.and_then(|s| s.description.clone()).unwrap_or_default();
                let last_s = usec_to_sec(t.last);
                let next_s = usec_to_sec(t.next);
                let duration = svc.and_then(timer_run_duration);
                let exit_code = svc.and_then(|s| parse_systemd_u64(s.exec_main_status.as_ref()));
                let res = svc.and_then(|s| s.result.as_deref()).unwrap_or("");
                let active = svc.and_then(|s| s.active_state.as_deref()).unwrap_or("");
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
                rows.push(TimerRow {
                    sev,
                    where_name,
                    is_container,
                    name,
                    unit,
                    description,
                    last_s,
                    next_s,
                    duration,
                    exit_code,
                    tone,
                    label,
                });
            };
            for t in &h.timers {
                push_timer(&mut rows, t, host.clone(), false);
            }
            for t in &h.inner_timers {
                let where_name = t.machine.clone().unwrap_or_else(|| host.clone());
                push_timer(&mut rows, t, where_name, true);
            }
        }
    }

    let total_cnt = rows.len();
    let failed_cnt = rows.iter().filter(|r| r.tone == StatusTone::Fail).count();
    let host_cnt = rows.iter().filter(|r| !r.is_container).count();
    let container_cnt = rows.iter().filter(|r| r.is_container).count();

    let mode = filter_mode();
    let q = search_q().trim().to_ascii_lowercase();
    let mut shown: Vec<TimerRow> = rows
        .into_iter()
        .filter(|r| {
            let mode_ok = match mode.as_str() {
                "failed" => r.tone == StatusTone::Fail,
                "host" => !r.is_container,
                "container" => r.is_container,
                _ => true,
            };
            let q_ok = q.is_empty()
                || r.name.to_ascii_lowercase().contains(&q)
                || r.unit.to_ascii_lowercase().contains(&q)
                || r.where_name.to_ascii_lowercase().contains(&q)
                || r.description.to_ascii_lowercase().contains(&q);
            mode_ok && q_ok
        })
        .collect();

    let col = sort_col();
    let desc = sort_desc();
    shown.sort_by(|a, b| {
        let ord = match col.as_str() {
            "job" => a.name.cmp(&b.name),
            "where" => a.where_name.cmp(&b.where_name),
            "last" => a.last_s.unwrap_or(0).cmp(&b.last_s.unwrap_or(0)),
            "next" => a
                .next_s
                .unwrap_or(i64::MAX)
                .cmp(&b.next_s.unwrap_or(i64::MAX)),
            "duration" => a.duration.unwrap_or(0).cmp(&b.duration.unwrap_or(0)),
            "result" => a.sev.cmp(&b.sev).then_with(|| a.label.cmp(&b.label)),
            _ => a
                .sev
                .cmp(&b.sev)
                .then_with(|| a.where_name.cmp(&b.where_name))
                .then_with(|| a.name.cmp(&b.name)),
        };
        let ord = if desc { ord.reverse() } else { ord };
        ord.then_with(|| a.name.cmp(&b.name))
    });

    let sec_tone = if failed_cnt > 0 {
        StatusTone::Fail
    } else {
        StatusTone::Ok
    };

    rsx! {
        div { class: "tb",
            div { class: "fpills",
                for (id, lbl) in [
                    ("all", format!("All ({total_cnt})")),
                    ("failed", format!("Failed ({failed_cnt})")),
                    ("host", format!("Host ({host_cnt})")),
                    ("container", format!("Container ({container_cnt})")),
                ] {
                    {
                        let k = id.to_owned();
                        let on = mode == id;
                        rsx! {
                            button {
                                r#type: "button",
                                class: if on { "fpill on" } else { "fpill" },
                                onclick: move |_| filter_mode.set(k.clone()),
                                "{lbl}"
                            }
                        }
                    }
                }
            }
            span { class: "spacer" }
            input {
                r#type: "search",
                class: "timer-search",
                placeholder: "Filter timers, units, descriptions…",
                value: "{search_q}",
                oninput: move |e| search_q.set(e.value()),
            }
        }
        section { class: "set",
            h3 {
                StatusDot { tone: sec_tone }
                "Scheduled jobs"
                span { class: "note", "{shown.len()} of {total_cnt} on {hosts.join(\", \")}" }
            }
            div {
                if shown.is_empty() {
                    EmptyState {
                        icon: "clock".to_owned(),
                        title: "No matching timers".to_owned(),
                        hint: "Adjust the filter pills or search query.".to_owned(),
                    }
                } else {
                    table {
                        thead {
                            tr {
                                SortTh {
                                    label: "job".to_owned(),
                                    column: "job".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                                SortTh {
                                    label: "runs on".to_owned(),
                                    column: "where".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                                SortTh {
                                    label: "last run".to_owned(),
                                    column: "last".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "duration".to_owned(),
                                    column: "duration".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "next run".to_owned(),
                                    column: "next".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                                th { class: "num", "exit" }
                                SortTh {
                                    label: "result".to_owned(),
                                    column: "result".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                            }
                        }
                        tbody {
                            for r in shown {
                                {
                                    let last_txt = match r.last_s {
                                        Some(ts) => format_relative_time(Some(ts), snap.now),
                                        None => "never".to_owned(),
                                    };
                                    let next_txt = match r.next_s {
                                        Some(ts) if ts < snap.now => "due".to_owned(),
                                        Some(ts) => format_relative_time(Some(ts), snap.now),
                                        None => "—".to_owned(),
                                    };
                                    let dur_txt = r.duration.map(format_duration).unwrap_or_else(|| "—".to_owned());
                                    let exit_txt = r.exit_code.map(|e| e.to_string()).unwrap_or_else(|| "—".to_owned());
                                    let exit_cls = if r.exit_code.is_some_and(|e| e != 0) { "num exit-bad" } else { "num mute" };
                                    rsx! {
                                        tr {
                                            td {
                                                div { class: "timer-cell",
                                                    span {
                                                        StatusDot { tone: r.tone }
                                                        b { "{r.name}" }
                                                        if !r.unit.is_empty() {
                                                            span { class: "chip timer-unit-chip", "{r.unit}" }
                                                        }
                                                    }
                                                    if !r.description.is_empty() {
                                                        span { class: "mute timer-desc", "{r.description}" }
                                                    }
                                                }
                                            }
                                            td { class: "mute",
                                                "{r.where_name}"
                                                if r.is_container {
                                                    " "
                                                    span { class: "chip", "ctr" }
                                                }
                                            }
                                            td { class: "mute", "{last_txt}" }
                                            td { class: "num mute", "{dur_txt}" }
                                            td { class: "mute", "{next_txt}" }
                                            td { class: "{exit_cls}", "{exit_txt}" }
                                            td { Badge { label: r.label, tone: r.tone } }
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
pub fn SitesView(hive: Option<HostReport>, probes: Vec<ServiceProbe>, now: i64) -> Element {
    let probe_ok = probes.iter().filter(|p| p.ok).count();
    let probe_tone = if probes.is_empty() {
        StatusTone::None
    } else if probe_ok == probes.len() {
        StatusTone::Ok
    } else if probe_ok > 0 {
        StatusTone::Warn
    } else {
        StatusTone::Fail
    };

    let (site_certs, ca_certs): (Vec<_>, Vec<_>) = hive
        .as_ref()
        .map(|h| h.certs.iter().cloned().partition(|c| !is_pki_ca_entry(c)))
        .unwrap_or_default();

    let mut sec_tone = StatusTone::Ok;
    for c in &site_certs {
        let (t, _) = cert_status(c, now);
        if t == StatusTone::Fail {
            sec_tone = StatusTone::Fail;
        } else if t == StatusTone::Warn && sec_tone != StatusTone::Fail {
            sec_tone = StatusTone::Warn;
        }
    }

    let mut ca_tone = StatusTone::Ok;
    for c in &ca_certs {
        let (t, _) = cert_status(c, now);
        if t == StatusTone::Fail {
            ca_tone = StatusTone::Fail;
        } else if t == StatusTone::Warn && ca_tone != StatusTone::Fail {
            ca_tone = StatusTone::Warn;
        }
    }

    rsx! {
        section { class: "set",
            h3 {
                StatusDot { tone: probe_tone }
                "Live Services Health Matrix"
                span { class: "note",
                    if probes.is_empty() {
                        "probing /readyz…"
                    } else {
                        "{probe_ok} of {probes.len()} ready · /readyz (15s cache)"
                    }
                }
            }
            div {
                if probes.is_empty() {
                    div { class: "empty mute", "Live /readyz probes have not completed yet." }
                } else {
                    div { class: "probe-grid",
                        for pr in &probes {
                            {
                                let st_tone = if pr.ok { StatusTone::Ok } else if pr.status == "unreachable" { StatusTone::Warn } else { StatusTone::Fail };
                                let lat_tone = if pr.ok { latency_tone(pr.latency_ms) } else { StatusTone::None };
                                let open_url = pr.url.trim_end_matches("/readyz").to_owned();
                                rsx! {
                                    a {
                                        class: "probe-card",
                                        href: "{open_url}/",
                                        target: "_blank",
                                        rel: "noopener",
                                        div { class: "probe-top",
                                            span { class: "probe-name",
                                                StatusDot { tone: st_tone }
                                                b { "{pr.name}" }
                                            }
                                            Badge { label: pr.status.clone(), tone: st_tone }
                                        }
                                        div { class: "probe-meta",
                                            Badge { label: format!("{} ms", pr.latency_ms), tone: lat_tone }
                                            span { class: "mute", "{format_relative_time(Some(pr.checked_at), now)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if hive.is_none() {
            EmptyState { icon: "globe".to_owned(), title: "No hive report available".to_owned() }
        } else {
            section { class: "set",
                h3 {
                    StatusDot { tone: sec_tone }
                    "Sites & TLS certificates"
                    span { class: "note", "{site_certs.len()} · as hive sees them" }
                }
                div {
                    if site_certs.is_empty() {
                        EmptyState { icon: "globe".to_owned(), title: "No sites configured".to_owned() }
                    } else {
                        table {
                            thead {
                                tr {
                                    th { "site" }
                                    th { "HTTP" }
                                    th { "latency" }
                                    th { "issuer" }
                                    th { "cert lifetime" }
                                    th { "valid until" }
                                    th { "status" }
                                }
                            }
                            tbody {
                                for cert in &site_certs {
                                    {
                                        let (tone, status_lbl) = cert_status(cert, now);
                                        let took_ms = cert.took.map(|s| (s * 1000.0).round() as u64);
                                        let (iss_kind, iss_label) = classify_cert_issuer(cert.issuer.as_deref());
                                        let iss_tone = match iss_kind {
                                            CertIssuerKind::LetsEncrypt => StatusTone::Ok,
                                            CertIssuerKind::StepCa => StatusTone::None,
                                            CertIssuerKind::Other => StatusTone::Warn,
                                        };
                                        let code_str = cert
                                            .code
                                            .map(|c| c.to_string())
                                            .unwrap_or_else(|| "—".to_owned());
                                        let ratio = cert_elapsed_ratio(cert.from, cert.until, now);
                                        let bar_cls = match tone {
                                            StatusTone::Fail => "fail",
                                            StatusTone::Warn => "warn",
                                            _ => "",
                                        };
                                        let pct = ratio.map(|r| (r * 100.0).round() as u8);
                                        rsx! {
                                            tr {
                                                td { StatusDot { tone } b { "{cert.name}" } }
                                                td { class: "mute", "{code_str}" }
                                                td {
                                                    if let Some(ms) = took_ms {
                                                        Badge { label: format!("{ms} ms"), tone: latency_tone(ms) }
                                                    } else {
                                                        span { class: "mute", "—" }
                                                    }
                                                }
                                                td { Badge { label: iss_label, tone: iss_tone } }
                                                td {
                                                    div { class: "cert-life",
                                                        if let Some(p) = pct {
                                                            span { class: "bar cert-bar",
                                                                i { class: "{bar_cls}", style: "width: {p}%;" }
                                                            }
                                                        }
                                                        span { class: "mute", "{format_relative_time(cert.until, now)}" }
                                                    }
                                                }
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

            if !ca_certs.is_empty() {
                section { class: "set",
                    h3 {
                        StatusDot { tone: ca_tone }
                        "PKI Root & Intermediate CA"
                        span { class: "note", "{ca_certs.len()} on disk" }
                    }
                    div {
                        table {
                            thead {
                                tr {
                                    th { "authority" }
                                    th { "issuer" }
                                    th { "lifetime" }
                                    th { "valid from" }
                                    th { "valid until" }
                                    th { "status" }
                                }
                            }
                            tbody {
                                for cert in &ca_certs {
                                    {
                                        let (tone, status_lbl) = cert_status(cert, now);
                                        let (_, iss_label) = classify_cert_issuer(cert.issuer.as_deref());
                                        let ratio = cert_elapsed_ratio(cert.from, cert.until, now);
                                        let bar_cls = match tone {
                                            StatusTone::Fail => "fail",
                                            StatusTone::Warn => "warn",
                                            _ => "",
                                        };
                                        let pct = ratio.map(|r| (r * 100.0).round() as u8);
                                        rsx! {
                                            tr {
                                                td {
                                                    StatusDot { tone }
                                                    Icon { name: "shield".to_owned(), size: 14 }
                                                    " "
                                                    b { "{cert.name}" }
                                                }
                                                td { Badge { label: iss_label, tone: StatusTone::None } }
                                                td {
                                                    div { class: "cert-life",
                                                        if let Some(p) = pct {
                                                            span { class: "bar cert-bar",
                                                                i { class: "{bar_cls}", style: "width: {p}%;" }
                                                            }
                                                        }
                                                        span { class: "mute", "{format_relative_time(cert.until, now)}" }
                                                    }
                                                }
                                                td { class: "mute", "{cert.from.map(fmt_abs_ts).unwrap_or_else(|| \"—\".into())}" }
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
}

#[component]
pub fn CacheView(snap: StatusSnapshot, hive: Option<HostReport>, window: TimeWindow) -> Element {
    let Some(h) = hive else {
        return rsx! { EmptyState { icon: "database".to_owned(), title: "No hive report available".to_owned() } };
    };
    let Some(cs) = h.cache_stats.as_ref() else {
        return rsx! { EmptyState { icon: "database".to_owned(), title: "No cache statistics reported".to_owned() } };
    };

    let filtered_hist = filter_history(&snap.history, snap.now, window);
    let win_lbl = window.label();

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
    let pending_bytes: u64 = cs
        .chunks
        .iter()
        .filter(|c| c.state == "D")
        .filter_map(|c| c.size)
        .sum();

    let total_spark = build_spark_points(&filtered_hist, |r| r.chunks);
    let prev_total = first_window_value(&filtered_hist, |r| r.chunks);

    let gc_runs = group_bank_gc_runs(&cs.gc);
    let latest_run = gc_runs.first();
    let gc_tone = latest_run.map(|r| r.status).unwrap_or(StatusTone::Ok);

    // Proportional SegmentedBar by cache size
    let mut cache_sizes: Vec<(&str, u64)> = cs
        .caches
        .iter()
        .filter_map(|c| c.size.filter(|&b| b > 0).map(|b| (c.name.as_str(), b)))
        .collect();
    cache_sizes.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let cache_segments = build_top_segments(&cache_sizes, 6);

    // Per-cache pin summary counts
    let mut pins_per_cache: BTreeMap<String, usize> = BTreeMap::new();
    for pin in &h.pins {
        for cname in &pin.caches {
            *pins_per_cache.entry(cname.clone()).or_insert(0) += 1;
        }
    }

    rsx! {
        div { class: "grid",
            div { class: "tile",
                h3 { "Stored" }
                span { class: "big", "{format_bytes(valid_bytes)}" }
                dl {
                    dt { "chunks" } dd { "{format_count(valid_chunks)}" }
                    if let Some(nars) = &cs.nars {
                        dt { "packages" } dd { "{format_count(nars.count.unwrap_or(0))} · {format_bytes(nars.size.unwrap_or(0))} unpacked" }
                    }
                    dt { "growth ({win_lbl})" } dd { "{fmt_delta(valid_bytes, prev_total)}" }
                    dt { "trend ({win_lbl})" } dd { Sparkline { points: total_spark, width: 150, height: 26 } }
                }
            }
            if let Some(wk) = &cs.week {
                div { class: "tile",
                    h3 { "This week" }
                    span { class: "big", "{format_count(wk.objects.unwrap_or(0))} pushed" }
                    dl {
                        dt { "size" } dd { "{format_bytes(wk.size.unwrap_or(0))}" }
                        dt { "active pins" } dd { "{h.pins.len()}" }
                    }
                }
            }
            div { class: "tile",
                h3 { StatusDot { tone: gc_tone } "Cleanup" }
                dl {
                    dt { "pending delete" }
                    dd {
                        if pending_chunks > 0 {
                            Badge {
                                label: format!("{} chunks ({})", format_count(pending_chunks), format_bytes(pending_bytes)),
                                tone: StatusTone::Warn,
                            }
                        } else {
                            span { class: "mute", "0 chunks (0 B)" }
                        }
                    }
                    if let Some(unheld) = cs.nars.as_ref().and_then(|n| n.unheld) {
                        dt { "unused packages" } dd { "{format_count(unheld)}" }
                    }
                    dt { "last run" }
                    dd {
                        "{latest_run.map(|r| format_relative_time(Some(r.started_at), snap.now)).unwrap_or_else(|| \"never\".into())}"
                    }
                }
            }
        }

        if !cache_segments.is_empty() {
            div { class: "card",
                div { class: "top",
                    b { "Cache storage share" }
                    span { class: "mute", "{cs.caches.len()} caches" }
                }
                SegmentedBar { segments: cache_segments }
            }
        }

        section { class: "set",
            h3 { "Caches" span { class: "note", "{cs.caches.len()} · window {win_lbl}" } }
            div {
                table {
                    thead {
                        tr {
                            th { "cache" }
                            th { class: "num", "objects" }
                            th { class: "num", "pins" }
                            th { class: "num", "size" }
                            th { class: "num", "Δ {win_lbl}" }
                            th { "newest" }
                            th { "trend ({win_lbl})" }
                        }
                    }
                    tbody {
                        for c in &cs.caches {
                            {
                                let pins_n = h.pin_count_for_cache(&c.name);
                                let spark = build_spark_points(&filtered_hist, |r| r.cache.get(&c.name).copied());
                                let prev = first_window_value(&filtered_hist, |r| r.cache.get(&c.name).copied());
                                let cur_sz = c.size.unwrap_or(0);
                                rsx! {
                                    tr {
                                        td { b { "{c.name}" } }
                                        td { class: "num", "{format_count(c.objects.unwrap_or(0))}" }
                                        td { class: "num", "{pins_n}" }
                                        td { class: "num", "{format_bytes(cur_sz)}" }
                                        td { class: "num mute", "{fmt_delta(cur_sz, prev)}" }
                                        td { class: "mute", "{c.newest.as_deref().unwrap_or(\"—\")}" }
                                        td { Sparkline { points: spark, width: 96, height: 22 } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        section { class: "set",
            h3 { class: "set-head-flex",
                span {
                    Icon { name: "pin".to_owned(), size: 15 }
                    " Pinned store paths"
                    span { class: "note", "{h.pins.len()} pins" }
                }
                if !pins_per_cache.is_empty() {
                    div { class: "chips",
                        for (cname, cnt) in &pins_per_cache {
                            span { class: "chip", "{cname}: {cnt}" }
                        }
                    }
                }
            }
            div {
                if h.pins.is_empty() {
                    EmptyState {
                        icon: "pin".to_owned(),
                        title: "No pins reported".to_owned(),
                        hint: "Pins protect store paths from bank garbage collection.".to_owned(),
                    }
                } else {
                    table {
                        thead { tr { th { "pin" } th { "caches" } th { "store path" } } }
                        tbody {
                            for pin in &h.pins {
                                tr {
                                    td { b { "{pin.name}" } }
                                    td {
                                        div { class: "chips",
                                            for cname in &pin.caches {
                                                span { class: "chip", "{cname}" }
                                            }
                                        }
                                    }
                                    td {
                                        if pin.path.is_empty() {
                                            span { class: "mute", "—" }
                                        } else {
                                            span { class: "pin-path",
                                                code { "{pin.path}" }
                                                CopyButton { text: pin.path.clone(), title: "Copy store path".to_owned() }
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

        if !gc_runs.is_empty() {
            section { class: "set",
                h3 {
                    StatusDot { tone: gc_tone }
                    "Cleanup runs (bank-gc)"
                    span { class: "note", "{gc_runs.len()} runs" }
                }
                div {
                    table {
                        thead {
                            tr {
                                th { "started" }
                                th { class: "num", "duration" }
                                th { "summary & output" }
                                th { "status" }
                            }
                        }
                        tbody {
                            for run in gc_runs.iter().take(20) {
                                {
                                    let dur = run.duration_secs.map(format_duration).unwrap_or_else(|| "—".into());
                                    let raw_out: String = run
                                        .lines
                                        .iter()
                                        .map(|l| format!("{}  {}", fmt_abs_ts(l.at), l.text))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    rsx! {
                                        tr {
                                            td { class: "mute", "{fmt_abs_ts(run.started_at)}" }
                                            td { class: "num mute", "{dur}" }
                                            td {
                                                details { class: "gc-details",
                                                    summary {
                                                        code { "{run.summary}" }
                                                        span { class: "mute", " ({run.lines.len()} lines)" }
                                                    }
                                                    pre { "{raw_out}" }
                                                }
                                            }
                                            td { Badge { label: run.status_label.clone(), tone: run.status } }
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

pub fn build_top_segments(items: &[(&str, u64)], limit: usize) -> Vec<BarSegment> {
    let mut out = Vec::new();
    let mut other = 0u64;
    for (idx, &(label, bytes)) in items.iter().enumerate() {
        if bytes == 0 {
            continue;
        }
        if idx < limit {
            out.push(BarSegment {
                label: label.to_owned(),
                value: bytes as f64,
                display: format_bytes(bytes),
                color: segment_color(idx).to_owned(),
            });
        } else {
            other += bytes;
        }
    }
    if other > 0 {
        out.push(BarSegment {
            label: "other".to_owned(),
            value: other as f64,
            display: format_bytes(other),
            color: "var(--line-strong)".to_owned(),
        });
    }
    out
}

//! Storage views: Nix store, Disks / RAID / SMART / btrfs, Shares (btrfs du + snapshot history), and Backups.

use super::helpers::{
    build_spark_points, first_window_value, fmt_abs_ts, fmt_delta, segment_color, toggle_sort,
    unescape_unit, usec_to_sec,
};
use super::hive::build_top_segments;
use crate::protocol::{
    HostReport, SizesReport, StatusSnapshot, TimeWindow, filter_history, parse_systemd_u64,
    share_name_from_entry, timer_run_duration,
};
use dioxus::prelude::*;
use halo_core::format::{
    bar_state, format_bytes, format_count, format_duration, format_relative_time,
};
use halo_plugin::kit::{
    Badge, BarSegment, EmptyState, SegmentedBar, SortTh, SparkPoint, Sparkline, StatusDot, UsageBar,
};
use halo_protocol::StatusTone;
use std::collections::{BTreeMap, BTreeSet};

#[component]
pub fn NixView(snap: StatusSnapshot, hosts: Vec<String>, window: TimeWindow) -> Element {
    if !hosts.iter().any(|name| {
        snap.hosts
            .get(name)
            .is_some_and(|h| h.as_ref().is_some_and(|report| report.nix_store.is_some()))
    }) {
        return rsx! { EmptyState { icon: "database", title: "No Nix store reports available", hint: "Store size and garbage collection history will appear when a host reports them." } };
    }
    let filtered_hist = filter_history(&snap.history, snap.now, window);
    let win_lbl = window.label();

    let mut combined_gc: Vec<(i64, String, String)> = Vec::new();
    for host in &hosts {
        if let Some(Some(h)) = snap.hosts.get(host.as_str())
            && let Some(ns) = &h.nix_store
        {
            for line in &ns.gc {
                combined_gc.push((line.at, host.clone(), line.text.clone()));
            }
        }
    }
    combined_gc.sort_by_key(|a| std::cmp::Reverse(a.0));

    rsx! {
        div { class: "grid",
            for host in &hosts {
                if let Some(Some(h)) = snap.hosts.get(host.as_str())
                    && let Some(ns) = &h.nix_store
                {
                    {
                        let disk = h.disks.iter().find(|d| d.target == "/nix/store" || d.target == "/");
                        let ratio = disk.filter(|d| d.size > 0).map(|d| d.used as f64 / d.size as f64);
                        let spark = build_spark_points(&filtered_hist, |r| r.nix.get(host.as_str()).copied());
                        let prev = first_window_value(&filtered_hist, |r| r.nix.get(host.as_str()).copied());
                        let gc_timer = h.timers.iter().find(|t| {
                            t.activates.as_deref().is_some_and(|a| a.contains("nix-gc"))
                        });
                        rsx! {
                            div { class: "tile",
                                h3 { StatusDot { tone: StatusTone::Ok } "{host} Nix store" }
                                span { class: "big", "{ns.size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                dl {
                                    dt { "paths" } dd { "{ns.paths.map(format_count).unwrap_or_else(|| \"—\".into())}" }
                                    if let (Some(d), Some(r)) = (disk, ratio) {
                                        dt { "its disk" } dd { UsageBar { ratio: r } " " span { class: "mute", "{d.target}" } }
                                    }
                                    dt { "growth ({win_lbl})" } dd { "{ns.size.map(|s| fmt_delta(s, prev)).unwrap_or_else(|| \"—\".into())}" }
                                    dt { "trend ({win_lbl})" } dd { Sparkline { points: spark, width: 150, height: 24 } }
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

#[component]
pub fn DisksView(snap: StatusSnapshot, hosts: Vec<String>, window: TimeWindow) -> Element {
    if !hosts
        .iter()
        .any(|name| matches!(snap.hosts.get(name), Some(Some(_))))
    {
        return rsx! { EmptyState { icon: "drive", title: "No disk reports available", hint: "Filesystem usage will appear when a host reports its mounts." } };
    }
    let filtered_hist = filter_history(&snap.history, snap.now, window);
    let win_lbl = window.label();

    rsx! {
        for host in &hosts {
            if let Some(Some(h)) = snap.hosts.get(host.as_str()) {
                {
                    let total_avail: u64 = h.disks.iter().map(|d| d.avail).sum();
                    let mut fs_segments: Vec<BarSegment> = h
                        .disks
                        .iter()
                        .enumerate()
                        .filter(|(_, d)| d.used > 0)
                        .map(|(idx, d)| BarSegment {
                            label: d.target.clone(),
                            value: d.used as f64,
                            display: format_bytes(d.used),
                            color: segment_color(idx).to_owned(),
                        })
                        .collect();
                    if total_avail > 0 {
                        fs_segments.push(BarSegment {
                            label: "free".to_owned(),
                            value: total_avail as f64,
                            display: format_bytes(total_avail),
                            color: "var(--line-strong)".to_owned(),
                        });
                    }
                    rsx! {
                        if !fs_segments.is_empty() {
                            div { class: "card",
                                div { class: "top",
                                    b { "Filesystem allocation on {host}" }
                                    span { class: "mute", "{h.disks.len()} mounts" }
                                }
                                SegmentedBar { segments: fs_segments }
                            }
                        }
                        section { class: "set",
                            h3 { "Filesystems on {host}" span { class: "note", "{h.disks.len()} · window {win_lbl}" } }
                            div {
                                if h.disks.is_empty() {
                                    EmptyState { icon: "disk".to_owned(), title: "No filesystems reported".to_owned() }
                                } else {
                                    table {
                                        thead {
                                            tr {
                                                th { "mount" }
                                                th { "source" }
                                                th { "usage" }
                                                th { class: "num", "used / size" }
                                                th { class: "num", "free" }
                                                th { class: "num", "Δ {win_lbl}" }
                                                th { "trend ({win_lbl})" }
                                            }
                                        }
                                        tbody {
                                            for d in &h.disks {
                                                {
                                                    let ratio = if d.size > 0 { d.used as f64 / d.size as f64 } else { 0.0 };
                                                    let (_, tone) = bar_state(ratio);
                                                    let key = format!("{host}:{}", d.target);
                                                    let spark = build_spark_points(&filtered_hist, |r| r.disks.get(&key).copied());
                                                    let prev = first_window_value(&filtered_hist, |r| r.disks.get(&key).copied());
                                                    let src_str = if d.source.is_empty() { "—" } else { d.source.as_str() };
                                                    rsx! {
                                                        tr {
                                                            td { StatusDot { tone } code { "{d.target}" } }
                                                            td { class: "mute", code { "{src_str}" } }
                                                            td { UsageBar { ratio } }
                                                            td { class: "num", "{format_bytes(d.used)} / {format_bytes(d.size)}" }
                                                            td { class: "num mute", "{format_bytes(d.avail)}" }
                                                            td { class: "num mute", "{fmt_delta(d.used, prev)}" }
                                                            td { Sparkline { points: spark, width: 96, height: 22 } }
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
                if !h.raid.is_empty() {
                    section { class: "set",
                        h3 { "RAID on {host}" span { class: "note", "{h.raid.len()}" } }
                        div {
                            table {
                                thead {
                                    tr {
                                        th { "array" }
                                        th { "level" }
                                        th { class: "num", "disks" }
                                        th { "state" }
                                        th { "degraded" }
                                        th { "sync" }
                                        th { "health" }
                                    }
                                }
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
                                                    td { class: "num", "{r.disks.as_deref().unwrap_or(\"—\")}" }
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
                        h3 { "Drives on {host}" span { class: "note", "{h.smart.len()}" } }
                        div {
                            table {
                                thead {
                                    tr {
                                        th { "device" }
                                        th { "model" }
                                        th { "serial" }
                                        th { "SMART" }
                                        th { class: "num", "temp" }
                                        th { class: "num", "worn" }
                                        th { class: "num", "spare" }
                                        th { class: "num", "media errors" }
                                        th { class: "num", "hours" }
                                    }
                                }
                                tbody {
                                    for s in &h.smart {
                                        {
                                            let is_usb = s.usb == Some(true);
                                            let spare_fail = s.spare.is_some_and(|sp| sp < 10.0);
                                            let spare_warn = s.spare.is_some_and(|sp| sp < 20.0);
                                            let tone = if s.passed == Some(false) || s.media_errors.unwrap_or(0) > 0 || spare_fail {
                                                StatusTone::Fail
                                            } else if (!is_usb && s.passed.is_none()) || s.temp.is_some_and(|t| t > 70.0) || s.used.is_some_and(|u| u > 80.0) || spare_warn {
                                                StatusTone::Warn
                                            } else {
                                                StatusTone::Ok
                                            };
                                            let label = if is_usb && s.passed.is_none() {
                                                "USB"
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
                                            let hrs_str = s.hours.map(format_count).unwrap_or_else(|| "—".into());
                                            let spare_tone = if spare_fail {
                                                StatusTone::Fail
                                            } else if spare_warn {
                                                StatusTone::Warn
                                            } else {
                                                StatusTone::Ok
                                            };
                                            rsx! {
                                                tr {
                                                    td { StatusDot { tone } code { "{s.dev}" } }
                                                    td { "{s.model.as_deref().unwrap_or(\"—\")}" }
                                                    td { class: "mute", code { "{s.serial.as_deref().unwrap_or(\"—\")}" } }
                                                    td { Badge { label: label.to_owned(), tone } }
                                                    td { class: "num", "{temp_str}" }
                                                    td { class: "num mute", "{used_str}" }
                                                    td { class: "num",
                                                        if let Some(sp) = s.spare {
                                                            Badge { label: format!("{sp:.0}%"), tone: spare_tone }
                                                        } else {
                                                            span { class: "mute", "—" }
                                                        }
                                                    }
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

#[component]
pub fn SharesView(
    snap: StatusSnapshot,
    nest: Option<HostReport>,
    sizes: Option<SizesReport>,
    window: TimeWindow,
) -> Element {
    let mut sort_col = use_signal(|| "size".to_owned());
    let mut sort_desc = use_signal(|| true);

    let filtered_hist = filter_history(&snap.history, snap.now, window);
    let win_lbl = window.label();

    let live_shares = sizes
        .as_ref()
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.live.clone())
        .unwrap_or_default();
    let snap_shares = sizes
        .as_ref()
        .and_then(|s| s.shares_du.as_ref())
        .map(|d| d.snapshots.as_slice())
        .unwrap_or(&[]);

    let taken_set: BTreeSet<&str> = nest
        .as_ref()
        .and_then(|n| n.backups.as_ref())
        .map(|b| b.taken.iter().map(|s| share_name_from_entry(s)).collect())
        .unwrap_or_default();
    let backup_snap_shares: BTreeSet<&str> = nest
        .as_ref()
        .and_then(|n| n.backups.as_ref())
        .map(|b| {
            b.snapshots
                .iter()
                .map(|s| share_name_from_entry(s))
                .collect()
        })
        .unwrap_or_default();

    struct ShareRow {
        share: String,
        total: u64,
        exclusive: u64,
        shared: u64,
        snap_count: u64,
        snap_exclusive: u64,
        prev_total: Option<u64>,
        live_spark: Vec<SparkPoint>,
        snap_spark: Vec<SparkPoint>,
        backup_label: &'static str,
        backup_tone: StatusTone,
    }

    let mut rows: Vec<ShareRow> = live_shares
        .iter()
        .map(|sh| {
            let sn = snap_shares.iter().find(|x| x.share == sh.share);
            let live_spark =
                build_spark_points(&filtered_hist, |r| r.shares.get(&sh.share).copied());
            let snap_spark =
                build_spark_points(&filtered_hist, |r| r.snapshots.get(&sh.share).copied());
            let prev_total =
                first_window_value(&filtered_hist, |r| r.shares.get(&sh.share).copied());
            let norm = share_name_from_entry(&sh.share);
            let is_taken = taken_set.contains(norm);
            let has_snaps = backup_snap_shares.contains(norm);
            let (backup_label, backup_tone) = if is_taken && has_snaps {
                ("backed up", StatusTone::Ok)
            } else if is_taken && !has_snaps {
                ("0 snapshots", StatusTone::Warn)
            } else if has_snaps {
                ("snapshots only", StatusTone::None)
            } else {
                ("not backed up", StatusTone::None)
            };
            ShareRow {
                share: sh.share.clone(),
                total: sh.total.unwrap_or(0),
                exclusive: sh.exclusive.unwrap_or(0),
                shared: sh.shared.unwrap_or(0),
                snap_count: sn.and_then(|x| x.count).unwrap_or(0),
                snap_exclusive: sn.and_then(|x| x.exclusive).unwrap_or(0),
                prev_total,
                live_spark,
                snap_spark,
                backup_label,
                backup_tone,
            }
        })
        .collect();

    // Proportional SegmentedBars: Live vs Snapshot-exclusive AND Top shares
    let total_live: u64 = rows.iter().map(|r| r.total).sum();
    let total_snap_excl: u64 = rows.iter().map(|r| r.snap_exclusive).sum();
    let split_segments = vec![
        BarSegment {
            label: "Live shares".to_owned(),
            value: total_live as f64,
            display: format_bytes(total_live),
            color: "var(--accent)".to_owned(),
        },
        BarSegment {
            label: "Pinned by snapshots".to_owned(),
            value: total_snap_excl as f64,
            display: format_bytes(total_snap_excl),
            color: "var(--chart-3)".to_owned(),
        },
    ];

    let mut by_size: Vec<(&str, u64)> = rows.iter().map(|r| (r.share.as_str(), r.total)).collect();
    by_size.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let top_segments = build_top_segments(&by_size, 6);

    let col = sort_col();
    let desc = sort_desc();
    rows.sort_by(|a, b| {
        let ord = match col.as_str() {
            "share" => a.share.cmp(&b.share),
            "exclusive" => a.exclusive.cmp(&b.exclusive),
            "shared" => a.shared.cmp(&b.shared),
            "snaps" => a.snap_count.cmp(&b.snap_count),
            "snap_excl" => a.snap_exclusive.cmp(&b.snap_exclusive),
            _ => a.total.cmp(&b.total),
        };
        let ord = if desc { ord.reverse() } else { ord };
        ord.then_with(|| a.share.cmp(&b.share))
    });

    let measured = sizes
        .as_ref()
        .and_then(|s| s.at)
        .map(|at| format!("measured {}", format_relative_time(Some(at), snap.now)))
        .unwrap_or_default();

    rsx! {
        if !rows.is_empty() {
            div { class: "grid two-col",
                div { class: "tile",
                    h3 { "Live vs Snapshot-pinned" }
                    SegmentedBar { segments: split_segments }
                }
                div { class: "tile",
                    h3 { "Top shares by size" }
                    SegmentedBar { segments: top_segments }
                }
            }
        }
        section { class: "set",
            h3 { "Shares" span { class: "note", "{rows.len()} · {measured} · window {win_lbl}" } }
            div {
                if rows.is_empty() {
                    EmptyState { icon: "folder".to_owned(), title: "No share usage reported".to_owned() }
                } else {
                    table {
                        thead {
                            tr {
                                SortTh {
                                    label: "share".to_owned(),
                                    column: "share".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, false),
                                }
                                SortTh {
                                    label: "size".to_owned(),
                                    column: "size".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "exclusive".to_owned(),
                                    column: "exclusive".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "CoW shared".to_owned(),
                                    column: "shared".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "snaps".to_owned(),
                                    column: "snaps".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                SortTh {
                                    label: "snap pinned".to_owned(),
                                    column: "snap_excl".to_owned(),
                                    active_col: col.clone(),
                                    descending: desc,
                                    numeric: true,
                                    on_sort: move |c| toggle_sort(&mut sort_col, &mut sort_desc, c, true),
                                }
                                th { class: "num", "Δ {win_lbl}" }
                                th { "live ({win_lbl})" }
                                th { "snapshots ({win_lbl})" }
                                th { "backups" }
                            }
                        }
                        tbody {
                            for r in rows {
                                tr {
                                    td { b { "{r.share}" } }
                                    td { class: "num", "{format_bytes(r.total)}" }
                                    td { class: "num mute", "{format_bytes(r.exclusive)}" }
                                    td { class: "num mute", "{format_bytes(r.shared)}" }
                                    td { class: "num mute", "{r.snap_count}" }
                                    td { class: "num mute", "{format_bytes(r.snap_exclusive)}" }
                                    td { class: "num mute", "{fmt_delta(r.total, r.prev_total)}" }
                                    td { Sparkline { points: r.live_spark, width: 84, height: 20 } }
                                    td { Sparkline { points: r.snap_spark, width: 84, height: 20 } }
                                    td { Badge { label: r.backup_label.to_owned(), tone: r.backup_tone } }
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
pub fn BackupsView(snap: StatusSnapshot, nest: Option<HostReport>) -> Element {
    let Some(b) = nest.as_ref().and_then(|n| n.backups.as_ref()) else {
        return rsx! { EmptyState { icon: "history".to_owned(), title: "No backup snapshots reported".to_owned() } };
    };

    let mut by_share: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut configured_set: BTreeSet<String> = BTreeSet::new();
    for t in &b.taken {
        let share = share_name_from_entry(t).to_owned();
        configured_set.insert(share.clone());
        by_share.entry(share).or_default();
    }
    for s in &b.snapshots {
        let share = share_name_from_entry(s).to_owned();
        by_share.entry(share).or_default().push(s.clone());
    }

    let active_btrbk: Vec<&String> = snap
        .targets
        .iter()
        .filter(|(_, t)| t.kind == "btrbk" && t.state.as_deref() != Some("removed"))
        .map(|(k, _)| k)
        .collect();
    let backup_timers: Vec<&crate::protocol::TimerEntry> = nest
        .as_ref()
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
            h3 {
                "Snapshots on nest, and copies on each dump target"
                span { class: "note", "{b.snapshots.len()} snapshots · {configured_set.len()} configured" }
            }
            div {
                if by_share.is_empty() {
                    EmptyState { icon: "history".to_owned(), title: "No snapshots found".to_owned() }
                } else {
                    table {
                        thead {
                            tr {
                                th { "share" }
                                th { "btrbk" }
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
                                    let is_configured = configured_set.contains(share);
                                    let missing = is_configured && list.is_empty();
                                    let latest = list.last().map(String::as_str).unwrap_or("—");
                                    rsx! {
                                        tr {
                                            td {
                                                StatusDot { tone: if missing { StatusTone::Warn } else { StatusTone::Ok } }
                                                b { "{share}" }
                                            }
                                            td {
                                                Badge {
                                                    label: if missing { "0 snapshots" } else if is_configured { "configured" } else { "unlisted" },
                                                    tone: if missing { StatusTone::Warn } else if is_configured { StatusTone::Ok } else { StatusTone::None },
                                                }
                                            }
                                            td { class: "num", "{list.len()}" }
                                            td { class: "mute", code { "{latest}" } }
                                            for t in &active_btrbk {
                                                {
                                                    let cnt = snap
                                                        .dumped
                                                        .get(*t)
                                                        .and_then(|r| r.as_ref())
                                                        .map(|r| {
                                                            r.copies
                                                                .iter()
                                                                .filter(|c| share_name_from_entry(c) == share.as_str())
                                                                .count()
                                                        })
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
                        thead {
                            tr {
                                th { "job" }
                                th { "last run" }
                                th { class: "num", "duration" }
                                th { "next run" }
                                th { class: "num", "exit" }
                                th { "result" }
                            }
                        }
                        tbody {
                            for t in backup_timers {
                                {
                                    let name = unescape_unit(t.activates.as_deref().unwrap_or("—"));
                                    let svc = t.service.as_ref();
                                    let res = svc.and_then(|s| s.result.as_deref()).unwrap_or("ok");
                                    let bad = res != "success" && res != "ok" && !res.is_empty();
                                    let tone = if bad { StatusTone::Fail } else { StatusTone::Ok };
                                    let dur = svc.and_then(timer_run_duration).map(format_duration).unwrap_or_else(|| "—".into());
                                    let exit = svc.and_then(|s| parse_systemd_u64(s.exec_main_status.as_ref())).map(|e| e.to_string()).unwrap_or_else(|| "—".into());
                                    rsx! {
                                        tr {
                                            td { StatusDot { tone } "{name}" }
                                            td { class: "mute", "{format_relative_time(usec_to_sec(t.last), snap.now)}" }
                                            td { class: "num mute", "{dur}" }
                                            td { class: "mute", "{format_relative_time(usec_to_sec(t.next), snap.now)}" }
                                            td { class: "num mute", "{exit}" }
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

//! Overview tiles, host vitals (including NixOS system & swap), failed/storage units, and problem filter chips.

use crate::protocol::{HostReport, StatusProblem};
use crate::state::InfoStore;
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_duration, format_relative_time};
use halo_plugin::kit::{Badge, CopyButton, EmptyState, StatusDot, UsageBar};
use halo_protocol::StatusTone;

pub fn render_machine_tile(
    host: &str,
    data: Option<&HostReport>,
    now: i64,
    tone: StatusTone,
) -> Element {
    let Some(h) = data else {
        return rsx! {
            div { class: "tile missing-report",
                h3 {
                    StatusDot { tone: StatusTone::Fail }
                    "{host}"
                    Badge { label: "No report".to_owned(), tone: StatusTone::Fail }
                }
                span { class: "mute", "Host metrics are unavailable until a report arrives." }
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
    let swap_total = mem.and_then(|m| m.swap).unwrap_or(0);
    let swap_free = mem.and_then(|m| m.swap_free).unwrap_or(0);
    let swap_used = swap_total.saturating_sub(swap_free);
    let swap_ratio = if swap_total > 0 {
        swap_used as f64 / swap_total as f64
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
    let system_rev = v.and_then(|x| x.system.clone());

    let live_age = format_relative_time(h.at, now);
    let slow_age = h
        .slow_at
        .filter(|sa| Some(*sa) != h.at)
        .map(|sa| format_relative_time(Some(sa), now));

    rsx! {
        div { class: "tile",
            h3 {
                StatusDot { tone }
                "{host}"
                if !h.failed.is_empty() {
                    Badge { label: format!("{} failed", h.failed.len()), tone: StatusTone::Fail }
                }
            }
            dl {
                dt { "reports" }
                dd {
                    span { "live {live_age}" }
                    if let Some(sa) = slow_age {
                        span { class: "mute", " · slow {sa}" }
                    }
                }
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
                dt { "swap" }
                dd {
                    if swap_total > 0 {
                        UsageBar { ratio: swap_ratio }
                        " "
                        span { class: "mute", "{format_bytes(swap_used)} / {format_bytes(swap_total)} ({format_bytes(swap_free)} free)" }
                    } else {
                        span { class: "mute", "none" }
                    }
                }
                dt { "CPU" } dd { "{temp_str}" }
                dt { "failed units" }
                dd {
                    if h.failed.is_empty() {
                        span { class: "mute", "0" }
                    } else {
                        Badge { label: h.failed.len().to_string(), tone: StatusTone::Fail }
                    }
                }
                dt { "kernel" } dd { "{kernel_str}" }
                if let Some(sys) = system_rev {
                    dt { "NixOS" }
                    dd { class: "sys-rev",
                        code { title: "{sys}", "{sys}" }
                        CopyButton { text: sys.clone(), title: "Copy NixOS system revision".to_owned() }
                    }
                }
            }
        }
    }
}

pub fn render_failed_and_storage_units(host: &str, data: Option<&HostReport>) -> Element {
    let Some(h) = data else {
        return rsx! {};
    };
    let failed_cls = if h.failed.is_empty() {
        "set"
    } else {
        "set danger"
    };
    rsx! {
        section { class: "{failed_cls}",
            h3 {
                StatusDot { tone: if h.failed.is_empty() { StatusTone::Ok } else { StatusTone::Fail } }
                "Failed units on {host}"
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
            {
                let any_bad = h.units.iter().any(|u| u.active_state.as_deref() != Some("active"));
                rsx! {
                    section { class: if any_bad { "set danger" } else { "set" },
                        h3 {
                            StatusDot { tone: if any_bad { StatusTone::Fail } else { StatusTone::Ok } }
                            "Storage units on {host}"
                            span { class: "note", "{h.units.len()}" }
                        }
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
}

pub fn render_machine_detail_view(
    host: &str,
    data: Option<&HostReport>,
    now: i64,
    tone: StatusTone,
) -> Element {
    rsx! {
        div { class: "grid",
            {render_machine_tile(host, data, now, tone)}
        }
        {render_failed_and_storage_units(host, data)}
    }
}

#[component]
pub fn ProblemsSection(
    all_problems: Vec<StatusProblem>,
    store: Signal<InfoStore>,
    show_host_chips: bool,
    on_jump: EventHandler<(String, String)>,
) -> Element {
    let cur = store.read();
    let sev_filter = cur.problem_severity_filter;
    let host_filter = cur.problem_host_filter.clone();
    let topic_filter = cur.problem_topic_filter.clone();
    drop(cur);

    let fail_cnt = all_problems
        .iter()
        .filter(|p| p.state == StatusTone::Fail)
        .count();
    let warn_cnt = all_problems
        .iter()
        .filter(|p| p.state == StatusTone::Warn)
        .count();

    let mut filtered: Vec<&StatusProblem> = all_problems
        .iter()
        .filter(|p| {
            sev_filter.is_none_or(|s| p.state == s)
                && host_filter.as_deref().is_none_or(|h| p.host == h)
                && topic_filter.as_deref().is_none_or(|t| p.topic == t)
        })
        .collect();
    filtered.sort_by_key(|p| match p.state {
        StatusTone::Fail => 0u8,
        StatusTone::Warn => 1,
        _ => 2,
    });

    let tone = if fail_cnt > 0 {
        StatusTone::Fail
    } else if warn_cnt > 0 {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };

    let all_active = sev_filter.is_none() && host_filter.is_none() && topic_filter.is_none();

    rsx! {
        section { class: "set",
            h3 { class: "set-head-flex",
                span {
                    StatusDot { tone }
                    "Problems"
                    span { class: "note", "{filtered.len()} of {all_problems.len()}" }
                }
                div { class: "fpills",
                    button {
                        r#type: "button",
                        class: if all_active { "fpill on" } else { "fpill" },
                        onclick: move |_| {
                            let mut w = store.write();
                            w.problem_severity_filter = None;
                            w.problem_host_filter = None;
                            w.problem_topic_filter = None;
                        },
                        "All"
                    }
                    button {
                        r#type: "button",
                        class: if sev_filter == Some(StatusTone::Fail) { "fpill on" } else { "fpill" },
                        onclick: move |_| {
                            let mut w = store.write();
                            w.problem_severity_filter = if w.problem_severity_filter == Some(StatusTone::Fail) {
                                None
                            } else {
                                Some(StatusTone::Fail)
                            };
                        },
                        "Failed ({fail_cnt})"
                    }
                    button {
                        r#type: "button",
                        class: if sev_filter == Some(StatusTone::Warn) { "fpill on" } else { "fpill" },
                        onclick: move |_| {
                            let mut w = store.write();
                            w.problem_severity_filter = if w.problem_severity_filter == Some(StatusTone::Warn) {
                                None
                            } else {
                                Some(StatusTone::Warn)
                            };
                        },
                        "Warnings ({warn_cnt})"
                    }
                    if show_host_chips {
                        for h in ["hive", "nest", "dump"] {
                            {
                                let h_str = h.to_owned();
                                let is_on = host_filter.as_deref() == Some(h);
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if is_on { "fpill on" } else { "fpill" },
                                        onclick: move |_| {
                                            let mut w = store.write();
                                            w.problem_host_filter = if w.problem_host_filter.as_deref() == Some(h_str.as_str()) {
                                                None
                                            } else {
                                                Some(h_str.clone())
                                            };
                                        },
                                        "{h}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div {
                if filtered.is_empty() {
                    if all_problems.is_empty() {
                        EmptyState {
                            icon: "check".to_owned(),
                            title: "All clear".to_owned(),
                            hint: "Nothing failed and nothing needs attention.".to_owned(),
                        }
                    } else {
                        div { class: "empty mute", "No problems match the active filters." }
                    }
                } else {
                    ul { class: "problems",
                        for p in filtered {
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

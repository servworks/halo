//! Agile Reports (inline SVG charts) and Project Dashboard using native Halo KPIs and sections.

use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{EmptyState, SkeletonRows},
    web::BrowserTransport,
};
use serde_json::Value;

#[component]
pub fn ReportsView(transport: BrowserTransport, project: String) -> Element {
    let mut report_kind = use_signal(|| "burndown".to_owned());
    let mut data = use_signal(|| Option::<Value>::None);
    let mut err_msg = use_signal(|| Option::<String>::None);

    let tr = transport.clone();
    let proj_eff = project.clone();
    use_effect(move || {
        let proj = proj_eff.clone();
        let kind = report_kind();
        let tr = tr.clone();
        if proj.is_empty() {
            return;
        }
        spawn(async move {
            match tr
                .request_json(
                    "GET",
                    &format!("/bff/v1/desk/projects/{proj}/reports/{kind}"),
                    None,
                )
                .await
            {
                Ok(v) => {
                    err_msg.set(None);
                    data.set(Some(v));
                }
                Err(e) => {
                    data.set(None);
                    err_msg.set(Some(e.message));
                }
            }
        });
    });

    rsx! {
        section { class: "set",
            h3 { "Agile Reports" span { class: "note", "Project {project}" } }
            div {
                div { class: "tb",
                    div { class: "seg",
                        for (id, lbl) in [
                            ("burndown", "Burndown"),
                            ("burnup", "Burnup"),
                            ("velocity", "Velocity"),
                            ("cfd", "CFD"),
                            ("cycle-time", "Cycle Time"),
                            ("created-vs-resolved", "Created vs Resolved"),
                        ] {
                            button {
                                r#type: "button",
                                class: if report_kind() == id { "on" } else { "" },
                                onclick: move |_| report_kind.set(id.to_owned()),
                                "{lbl}"
                            }
                        }
                    }
                }
                if let Some(err) = err_msg() {
                    div { class: "flash fail", "{err}" }
                } else if let Some(v) = data() {
                    match report_kind().as_str() {
                        "burndown" => render_burndown_svg(&v),
                        "burnup" => render_burnup_svg(&v),
                        "velocity" => render_velocity_svg(&v),
                        "cfd" => render_cfd_svg(&v),
                        "cycle-time" => render_cycle_time(&v),
                        _ => render_created_resolved_svg(&v),
                    }
                } else {
                    SkeletonRows { count: 4 }
                }
            }
        }
    }
}

fn polyline_points(vals: &[f64], max_y: f64, width: f64, height: f64) -> String {
    if vals.is_empty() {
        return String::new();
    }
    let denom_x = (vals.len().saturating_sub(1)).max(1) as f64;
    let denom_y = max_y.max(1.0);
    vals.iter()
        .enumerate()
        .map(|(i, v)| {
            let x = 40.0 + (i as f64 / denom_x) * (width - 60.0);
            let y = (height - 24.0) - ((*v / denom_y) * (height - 44.0));
            format!("{x:.1},{y:.1}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn render_burndown_svg(v: &Value) -> Element {
    let pts = v["points"].as_array().cloned().unwrap_or_default();
    let actual: Vec<f64> = pts
        .iter()
        .map(|p| p["remaining_count"].as_f64().unwrap_or(0.0))
        .collect();
    let ideal: Vec<f64> = pts
        .iter()
        .map(|p| p["ideal_count"].as_f64().unwrap_or(0.0))
        .collect();
    let max_y = actual
        .iter()
        .chain(ideal.iter())
        .copied()
        .fold(1.0_f64, f64::max);
    let actual_poly = polyline_points(&actual, max_y, 640.0, 220.0);
    let ideal_poly = polyline_points(&ideal, max_y, 640.0, 220.0);
    let cycle_name = v["cycle"]["name"].as_str().unwrap_or("Active Cycle");

    rsx! {
        h4 { style: "margin: 0 0 var(--s2);", "Cycle Burndown — {cycle_name}" }
        svg { class: "desk-chart", view_box: "0 0 640 220",
            line { x1: "40", y1: "20", x2: "40", y2: "196", stroke: "var(--line-strong)" }
            line { x1: "40", y1: "196", x2: "620", y2: "196", stroke: "var(--line-strong)" }
            polyline { fill: "none", stroke: "var(--mute)", stroke_width: "1.5", stroke_dasharray: "5,4", points: "{ideal_poly}" }
            polyline { fill: "none", stroke: "var(--accent)", stroke_width: "2.5", points: "{actual_poly}" }
        }
        p { class: "mute", "Dashed = ideal remaining · Solid = actual remaining ({pts.len()} snapshots)" }
    }
}

fn render_burnup_svg(v: &Value) -> Element {
    let pts = v["points"].as_array().cloned().unwrap_or_default();
    let scope: Vec<f64> = pts
        .iter()
        .map(|p| p["scope_count"].as_f64().unwrap_or(0.0))
        .collect();
    let done: Vec<f64> = pts
        .iter()
        .map(|p| p["completed_count"].as_f64().unwrap_or(0.0))
        .collect();
    let max_y = scope.iter().copied().fold(1.0_f64, f64::max);
    let scope_poly = polyline_points(&scope, max_y, 640.0, 220.0);
    let done_poly = polyline_points(&done, max_y, 640.0, 220.0);

    rsx! {
        h4 { style: "margin: 0 0 var(--s2);", "Cycle Burnup" }
        svg { class: "desk-chart", view_box: "0 0 640 220",
            line { x1: "40", y1: "20", x2: "40", y2: "196", stroke: "var(--line-strong)" }
            line { x1: "40", y1: "196", x2: "620", y2: "196", stroke: "var(--line-strong)" }
            polyline { fill: "none", stroke: "var(--warn)", stroke_width: "2", points: "{scope_poly}" }
            polyline { fill: "none", stroke: "var(--ok)", stroke_width: "2.5", points: "{done_poly}" }
        }
        p { class: "mute", "Amber = total scope · Green = completed issues" }
    }
}

fn render_velocity_svg(v: &Value) -> Element {
    let cycles = v["cycles"].as_array().cloned().unwrap_or_default();
    let avg = v["average_points"].as_f64().unwrap_or(0.0);
    let max_val = cycles
        .iter()
        .map(|c| c["committed_count"].as_f64().unwrap_or(0.0))
        .fold(1.0_f64, f64::max);
    let bar_slot = if cycles.is_empty() {
        60.0
    } else {
        (560.0 / cycles.len() as f64).min(80.0)
    };

    rsx! {
        h4 { style: "margin: 0 0 var(--s2);", "Velocity Across Cycles (avg {avg:.1} pts)" }
        svg { class: "desk-chart", view_box: "0 0 640 220",
            line { x1: "40", y1: "20", x2: "40", y2: "196", stroke: "var(--line-strong)" }
            line { x1: "40", y1: "196", x2: "620", y2: "196", stroke: "var(--line-strong)" }
            for (i, c) in cycles.iter().enumerate() {
                {
                    let comm = c["committed_count"].as_f64().unwrap_or(0.0);
                    let comp = c["completed_count"].as_f64().unwrap_or(0.0);
                    let h_comm = (comm / max_val) * 165.0;
                    let h_comp = (comp / max_val) * 165.0;
                    let x = 50.0 + (i as f64) * bar_slot;
                    let bw = (bar_slot * 0.34).max(8.0);
                    let y1 = 196.0 - h_comm;
                    let y2 = 196.0 - h_comp;
                    let x2 = x + bw + 3.0;
                    let lbl = c["name"].as_str().unwrap_or("");
                    rsx! {
                        rect { x: "{x:.1}", y: "{y1:.1}", width: "{bw:.1}", height: "{h_comm:.1}", fill: "var(--line-strong)" }
                        rect { x: "{x2:.1}", y: "{y2:.1}", width: "{bw:.1}", height: "{h_comp:.1}", fill: "var(--ok)" }
                        text { x: "{x:.1}", y: "212", font_size: "10", fill: "var(--mute)", "{lbl}" }
                    }
                }
            }
        }
    }
}

fn render_cfd_svg(v: &Value) -> Element {
    let series = v["series"].as_array().cloned().unwrap_or_default();
    let done: Vec<f64> = series
        .iter()
        .map(|s| s["completed"].as_f64().unwrap_or(0.0))
        .collect();
    let started: Vec<f64> = series
        .iter()
        .map(|s| s["completed"].as_f64().unwrap_or(0.0) + s["started"].as_f64().unwrap_or(0.0))
        .collect();
    let total: Vec<f64> = series
        .iter()
        .map(|s| {
            s["completed"].as_f64().unwrap_or(0.0)
                + s["started"].as_f64().unwrap_or(0.0)
                + s["unstarted"].as_f64().unwrap_or(0.0)
                + s["backlog"].as_f64().unwrap_or(0.0)
        })
        .collect();
    let max_y = total.iter().copied().fold(1.0_f64, f64::max);
    let p_done = polyline_points(&done, max_y, 640.0, 220.0);
    let p_started = polyline_points(&started, max_y, 640.0, 220.0);
    let p_total = polyline_points(&total, max_y, 640.0, 220.0);

    rsx! {
        h4 { style: "margin: 0 0 var(--s2);", "Cumulative Flow Diagram ({series.len()} days)" }
        svg { class: "desk-chart", view_box: "0 0 640 220",
            line { x1: "40", y1: "20", x2: "40", y2: "196", stroke: "var(--line-strong)" }
            line { x1: "40", y1: "196", x2: "620", y2: "196", stroke: "var(--line-strong)" }
            polyline { fill: "none", stroke: "var(--mute)", stroke_width: "1.8", points: "{p_total}" }
            polyline { fill: "none", stroke: "var(--warn)", stroke_width: "2", points: "{p_started}" }
            polyline { fill: "none", stroke: "var(--ok)", stroke_width: "2.5", points: "{p_done}" }
        }
        p { class: "mute", "Green = completed · Amber = started + completed · Muted = total scope" }
    }
}

fn render_cycle_time(v: &Value) -> Element {
    let lead50 = v["lead_p50_hours"].as_f64().unwrap_or(0.0);
    let lead85 = v["lead_p85_hours"].as_f64().unwrap_or(0.0);
    let cyc50 = v["cycle_p50_hours"].as_f64().unwrap_or(0.0);
    let cyc85 = v["cycle_p85_hours"].as_f64().unwrap_or(0.0);
    let count = v["count"].as_i64().unwrap_or(0);
    let samples = v["samples"].as_array().cloned().unwrap_or_default();

    rsx! {
        div { class: "kpis",
            div { class: "kpi",
                div { class: "label", "Completed" }
                div { class: "val", "{count}" }
            }
            div { class: "kpi",
                div { class: "label", "Cycle Time p50 / p85" }
                div { class: "val", "{cyc50:.1}h / {cyc85:.1}h" }
            }
            div { class: "kpi",
                div { class: "label", "Lead Time p50 / p85" }
                div { class: "val", "{lead50:.1}h / {lead85:.1}h" }
            }
        }
        if !samples.is_empty() {
            table { class: "record-table",
                thead { tr { th { "Ticket" } th { "Title" } th { class: "num", "Cycle (h)" } th { class: "num", "Lead (h)" } } }
                tbody {
                    for s in samples {
                        tr {
                            td { "data-label": "Ticket", code { "{s[\"key\"].as_str().unwrap_or(\"\")}" } }
                            td { "data-label": "Title", "{s[\"title\"].as_str().unwrap_or(\"\")}" }
                            td { "data-label": "Cycle (h)", class: "num", "{s[\"cycle_hours\"].as_f64().unwrap_or(0.0):.1}" }
                            td { "data-label": "Lead (h)", class: "num", "{s[\"lead_hours\"].as_f64().unwrap_or(0.0):.1}" }
                        }
                    }
                }
            }
        }
    }
}

fn render_created_resolved_svg(v: &Value) -> Element {
    let series = v["series"].as_array().cloned().unwrap_or_default();
    let created: Vec<f64> = series
        .iter()
        .map(|s| s["created"].as_f64().unwrap_or(0.0))
        .collect();
    let resolved: Vec<f64> = series
        .iter()
        .map(|s| s["resolved"].as_f64().unwrap_or(0.0))
        .collect();
    let max_y = created
        .iter()
        .chain(resolved.iter())
        .copied()
        .fold(1.0_f64, f64::max);
    let p_cr = polyline_points(&created, max_y, 640.0, 220.0);
    let p_res = polyline_points(&resolved, max_y, 640.0, 220.0);

    rsx! {
        h4 { style: "margin: 0 0 var(--s2);", "Created vs Resolved ({series.len()} days)" }
        svg { class: "desk-chart", view_box: "0 0 640 220",
            line { x1: "40", y1: "20", x2: "40", y2: "196", stroke: "var(--line-strong)" }
            line { x1: "40", y1: "196", x2: "620", y2: "196", stroke: "var(--line-strong)" }
            polyline { fill: "none", stroke: "var(--bad)", stroke_width: "2", points: "{p_cr}" }
            polyline { fill: "none", stroke: "var(--ok)", stroke_width: "2.5", points: "{p_res}" }
        }
        p { class: "mute", "Red = created · Green = resolved" }
    }
}

#[component]
pub fn DashboardView(transport: BrowserTransport, project: String) -> Element {
    let mut summary = use_signal(|| Option::<Value>::None);

    let tr = transport.clone();
    let proj_eff = project.clone();
    use_effect(move || {
        let proj = proj_eff.clone();
        let tr = tr.clone();
        if proj.is_empty() {
            return;
        }
        spawn(async move {
            if let Ok(v) = tr
                .request_json(
                    "GET",
                    &format!("/bff/v1/desk/projects/{proj}/dashboard"),
                    None,
                )
                .await
            {
                summary.set(Some(v));
            }
        });
    });

    let Some(s) = summary() else {
        return rsx! {
            section { class: "set",
                h3 { "Project Overview" }
                div { SkeletonRows { count: 4 } }
            }
        };
    };
    let cats = s["by_category"].as_array().cloned().unwrap_or_default();
    let prios = s["by_priority"].as_array().cloned().unwrap_or_default();
    let assignees = s["by_assignee"].as_array().cloned().unwrap_or_default();
    let breached = s["sla_breached"].as_i64().unwrap_or(0);
    let total: i64 = cats.iter().filter_map(|r| r[1].as_i64()).sum();

    rsx! {
        div { class: "kpis",
            div { class: "kpi",
                div { class: "label", "Total Active Issues" }
                div { class: "val", "{total}" }
            }
            div { class: "kpi",
                div { class: "label", "SLA Breaches" }
                div { class: "val", style: if breached > 0 { "color: var(--bad);" } else { "" }, "{breached}" }
            }
            div { class: "kpi",
                div { class: "label", "Active Assignees" }
                div { class: "val", "{assignees.len()}" }
            }
        }
        div { class: "desk-dash-grid",
            section { class: "set",
                h3 { "By Workflow Category" }
                div {
                    if cats.is_empty() {
                        EmptyState { icon: "overview".to_owned(), title: "No issues yet".to_owned() }
                    }
                    for r in cats {
                        {
                            let name = r[0].as_str().unwrap_or("");
                            let count = r[1].as_i64().unwrap_or(0);
                            let pct = if total > 0 { (count * 100) / total } else { 0 };
                            rsx! {
                                div { class: "desk-progress-row", style: "margin-bottom: 8px;",
                                    span { style: "width: 96px; color: var(--fg);", "{name}" }
                                    div { class: "bar", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                    strong { style: "width: 32px; text-align: right; color: var(--fg);", "{count}" }
                                }
                            }
                        }
                    }
                }
            }
            section { class: "set",
                h3 { "By Priority" }
                div {
                    for r in prios {
                        {
                            let name = r[0].as_str().unwrap_or("");
                            let count = r[1].as_i64().unwrap_or(0);
                            let pct = if total > 0 { (count * 100) / total } else { 0 };
                            rsx! {
                                div { class: "desk-progress-row", style: "margin-bottom: 8px;",
                                    span { class: "desk-prio desk-prio-{name}", style: "width: 72px; justify-content: center;", "{name}" }
                                    div { class: "bar", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                    strong { style: "width: 32px; text-align: right; color: var(--fg);", "{count}" }
                                }
                            }
                        }
                    }
                }
            }
            section { class: "set",
                h3 { "Workload by Assignee" }
                div {
                    if assignees.is_empty() {
                        p { class: "mute", "No assigned issues yet." }
                    }
                    for r in assignees {
                        {
                            let name = r[0].as_str().unwrap_or("unassigned");
                            let count = r[1].as_i64().unwrap_or(0);
                            rsx! {
                                div { class: "desk-progress-row", style: "justify-content: space-between; margin-bottom: 6px;",
                                    span { style: "color: var(--fg);", "@{name}" }
                                    span { class: "pill none", "{count}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

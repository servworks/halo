//! Jira Project Summary (KPI strip, SVG status donut, priority bars, team workload) and Agile Reports.

use crate::{
    protocol::{Project, TicketSummary},
    web::jira::{IssueTypeIcon, PriorityIcon, ProjectAvatar, UserAvatar},
};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{EmptyState, Icon, SkeletonRows},
    web::BrowserTransport,
};
use serde_json::Value;
use std::collections::BTreeMap;

#[component]
pub fn ReportsView(transport: BrowserTransport, project: String) -> Element {
    let mut report_kind = use_signal(|| "burndown".to_owned());
    let mut data = use_signal(|| Option::<Value>::None);
    let mut err_msg = use_signal(|| Option::<String>::None);

    let tr = transport.clone();
    use_effect(use_reactive((&project,), move |(proj,)| {
        let kind = report_kind();
        let tr = tr.clone();
        if proj.is_empty() {
            data.set(None);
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
    }));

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
pub fn DashboardView(
    transport: BrowserTransport,
    project: String,
    #[props(default)] project_info: Option<Project>,
    #[props(default)] tickets: Vec<TicketSummary>,
    on_open: EventHandler<String>,
) -> Element {
    let mut summary = use_signal(|| Option::<Value>::None);

    let tr = transport.clone();
    use_effect(use_reactive((&project,), move |(proj,)| {
        let tr = tr.clone();
        if proj.is_empty() {
            summary.set(None);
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
    }));

    let Some(s) = summary() else {
        return rsx! {
            section { class: "set",
                h3 { "Project Summary" }
                div { SkeletonRows { count: 4 } }
            }
        };
    };
    let cats = s["by_category"].as_array().cloned().unwrap_or_default();
    let prios = s["by_priority"].as_array().cloned().unwrap_or_default();
    let assignees = s["by_assignee"].as_array().cloned().unwrap_or_default();
    let breached = s["sla_breached"].as_i64().unwrap_or(0);

    let mut done_n = 0i64;
    let mut prog_n = 0i64;
    let mut todo_n = 0i64;
    let mut other_n = 0i64;
    for r in &cats {
        let k = r[0].as_str().unwrap_or("");
        let c = r[1].as_i64().unwrap_or(0);
        match k {
            "completed" => done_n += c,
            "started" => prog_n += c,
            "backlog" | "unstarted" => todo_n += c,
            _ => other_n += c,
        }
    }
    let total = (done_n + prog_n + todo_n + other_n).max(0);
    let circum = 2.0 * std::f64::consts::PI * 54.0;
    let segs = [
        ("Done", done_n, "var(--ok)"),
        ("In Progress", prog_n, "var(--accent)"),
        ("To Do", todo_n, "var(--mute)"),
        ("Other", other_n, "var(--warn)"),
    ];
    let mut offset = 0.0_f64;
    let mut donut_arcs: Vec<(&str, i64, &str, f64, f64)> = Vec::new();
    for (lbl, cnt, col) in segs {
        if cnt > 0 && total > 0 {
            let len = (cnt as f64 / total as f64) * circum;
            donut_arcs.push((lbl, cnt, col, len, offset));
            offset += len;
        }
    }

    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    for t in &tickets {
        *by_type.entry(t.kind.clone()).or_default() += 1;
    }
    let type_total = tickets.len().max(1);
    let recent_items: Vec<TicketSummary> = tickets.iter().take(6).cloned().collect();

    rsx! {
        if let Some(ref p) = project_info {
            div { class: "jira-sum-proj-banner", style: "display: flex; align-items: center; gap: 10px; margin-bottom: var(--s3);",
                ProjectAvatar { project_key: p.key.clone(), size: 28 }
                div {
                    strong { style: "font-size: 15px;", "{p.name}" }
                    span { class: "mute", style: "margin-left: 8px;",
                        "{p.key}"
                        if let Some(ref rb) = p.repo_binding {
                            " · {rb}"
                        }
                    }
                }
            }
        }
        // Jira Summary Top 4 Metric Cards
        div { class: "jira-sum-kpis",
            div { class: "jira-sum-kpi",
                span { class: "jira-sum-ico done", Icon { name: "check".to_owned(), size: 18 } }
                div {
                    strong { "{done_n} completed" }
                    span { class: "mute", "Issues in Done states" }
                }
            }
            div { class: "jira-sum-kpi",
                span { class: "jira-sum-ico prog", Icon { name: "builds".to_owned(), size: 18 } }
                div {
                    strong { "{prog_n} in progress" }
                    span { class: "mute", "Active work underway" }
                }
            }
            div { class: "jira-sum-kpi",
                span { class: "jira-sum-ico todo", Icon { name: "kanban".to_owned(), size: 18 } }
                div {
                    strong { "{todo_n} to do" }
                    span { class: "mute", "Backlog & queued items" }
                }
            }
            div { class: "jira-sum-kpi",
                span { class: if breached > 0 { "jira-sum-ico bad" } else { "jira-sum-ico" }, Icon { name: "clock".to_owned(), size: 18 } }
                div {
                    strong { "{breached} SLA breached" }
                    span { class: "mute", "{assignees.len()} active assignees" }
                }
            }
        }

        // Jira Summary 2x2 Grid
        div { class: "jira-sum-grid",
            // 1. Status Overview Donut
            div { class: "jira-sum-card",
                div { class: "jira-sum-card-head",
                    h3 { "Status overview" }
                    span { class: "mute", "Snapshot of issue statuses across this project" }
                }
                if total == 0 {
                    EmptyState { icon: "overview".to_owned(), title: "No issues yet".to_owned() }
                } else {
                    div { class: "jira-donut-wrap",
                        svg { class: "jira-donut-svg", view_box: "0 0 140 140",
                            circle {
                                cx: "70", cy: "70", r: "54",
                                fill: "none",
                                stroke: "var(--line)",
                                stroke_width: "16",
                            }
                            for (_lbl, _cnt, col, len, off) in &donut_arcs {
                                circle {
                                    cx: "70", cy: "70", r: "54",
                                    fill: "none",
                                    stroke: "{col}",
                                    stroke_width: "16",
                                    stroke_dasharray: "{len:.2} {circum:.2}",
                                    stroke_dashoffset: "{-off:.2}",
                                    transform: "rotate(-90 70 70)",
                                }
                            }
                            text { x: "70", y: "67", text_anchor: "middle", font_size: "22", font_weight: "700", fill: "var(--fg)", "{total}" }
                            text { x: "70", y: "84", text_anchor: "middle", font_size: "11", fill: "var(--mute)", "Total issues" }
                        }
                        div { class: "jira-donut-legend",
                            for (lbl, cnt, col) in segs {
                                if cnt > 0 || lbl != "Other" {
                                    div { class: "jira-legend-row",
                                        span { class: "jira-legend-swatch", style: "background: {col};" }
                                        span { style: "flex: 1;", "{lbl}" }
                                        strong { "{cnt}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Priority Breakdown
            div { class: "jira-sum-card",
                div { class: "jira-sum-card-head",
                    h3 { "Priority breakdown" }
                    span { class: "mute", "Distribution of work by urgency" }
                }
                if prios.is_empty() {
                    EmptyState { icon: "filter".to_owned(), title: "No prioritized issues".to_owned() }
                } else {
                    div { class: "jira-bar-list",
                        for r in prios {
                            {
                                let name = r[0].as_str().unwrap_or("none");
                                let count = r[1].as_i64().unwrap_or(0);
                                let pct = if total > 0 { (count * 100) / total } else { 0 };
                                rsx! {
                                    div { class: "jira-bar-row",
                                        span { class: "jira-bar-lbl",
                                            PriorityIcon { priority: name.to_owned(), size: 15 }
                                            span { style: "text-transform: capitalize;", "{name}" }
                                        }
                                        div { class: "meter", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                        strong { class: "jira-bar-num", "{count}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 3. Team Workload
            div { class: "jira-sum-card",
                div { class: "jira-sum-card-head",
                    h3 { "Team workload" }
                    span { class: "mute", "Monitor the capacity of your team" }
                }
                if assignees.is_empty() {
                    EmptyState { icon: "user".to_owned(), title: "No assigned issues".to_owned() }
                } else {
                    div { class: "jira-bar-list",
                        for r in assignees {
                            {
                                let name = r[0].as_str().unwrap_or("unassigned");
                                let count = r[1].as_i64().unwrap_or(0);
                                let pct = if total > 0 { (count * 100) / total } else { 0 };
                                rsx! {
                                    div { class: "jira-bar-row",
                                        span { class: "jira-bar-lbl",
                                            UserAvatar { name: name.to_owned(), size: 22 }
                                            span { "{name}" }
                                        }
                                        div { class: "meter", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                        strong { class: "jira-bar-num", "{pct}% ({count})" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. Types of Work + Recent Issues
            div { class: "jira-sum-card",
                div { class: "jira-sum-card-head",
                    h3 { "Types of work" }
                    span { class: "mute", "Breakdown by issue type" }
                }
                if by_type.is_empty() {
                    EmptyState { icon: "kanban".to_owned(), title: "No issues yet".to_owned() }
                } else {
                    div { class: "jira-bar-list",
                        for (kind, cnt) in by_type {
                            {
                                let pct = (cnt * 100) / type_total;
                                rsx! {
                                    div { class: "jira-bar-row",
                                        span { class: "jira-bar-lbl",
                                            IssueTypeIcon { kind: kind.clone(), size: 15 }
                                            span { style: "text-transform: capitalize;", "{kind}" }
                                        }
                                        div { class: "meter", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                        strong { class: "jira-bar-num", "{pct}% ({cnt})" }
                                    }
                                }
                            }
                        }
                    }
                }
                if !recent_items.is_empty() {
                    div { class: "jira-recent-list",
                        div { class: "jira-recent-head", "Recent issues" }
                        for t in recent_items {
                            {
                                let k = t.key_text.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "jira-recent-row",
                                        onclick: move |_| on_open.call(k.clone()),
                                        IssueTypeIcon { kind: t.kind.clone(), size: 14 }
                                        span { class: "jira-row-key", "{t.key_text}" }
                                        span { class: "jira-row-title", "{t.title}" }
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

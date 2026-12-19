//! Scrum Backlog split view, Cycles, Gantt Timeline Roadmap, and Calendar schedule.

use crate::protocol::{CycleWithMetrics, MilestoneWithMetrics, TicketSummary};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{Badge, ConfirmButton, EmptyState},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[component]
pub fn BacklogView(
    transport: BrowserTransport,
    project: String,
    cycles: Vec<CycleWithMetrics>,
    tickets: Vec<TicketSummary>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut dragging_key = use_signal(|| Option::<String>::None);
    let mut quick_title = use_signal(String::new);

    let tr_assign = transport.clone();
    let assign_cycle = move |ticket_key: String, cycle_id: Option<String>| {
        let tr = tr_assign.clone();
        spawn(async move {
            match tr
                .request_json(
                    "PATCH",
                    &format!("/bff/v1/desk/tickets/{ticket_key}"),
                    Some(json!({ "cycle_id": cycle_id })),
                )
                .await
            {
                Ok(_) => on_refresh.call(()),
                Err(e) => on_flash.call(Flash::error(e.message)),
            }
        });
    };

    let active_and_upcoming: Vec<CycleWithMetrics> = cycles
        .into_iter()
        .filter(|c| c.cycle.status != "completed")
        .collect();
    let backlog_tickets: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| t.cycle_id.is_none())
        .cloned()
        .collect();

    rsx! {
        div { class: "desk-stack",
            for c in active_and_upcoming {
                {
                    let cid = c.cycle.id.clone();
                    let cid_drop = c.cycle.id.clone();
                    let c_tickets: Vec<TicketSummary> = tickets
                        .iter()
                        .filter(|t| t.cycle_id.as_deref() == Some(cid.as_str()))
                        .cloned()
                        .collect();
                    let assign_drop = assign_cycle.clone();
                    let assign_rm = assign_cycle.clone();
                    let tone = if c.cycle.status == "active" { StatusTone::Ok } else { StatusTone::None };
                    rsx! {
                        section {
                            class: "set",
                            ondragover: move |e| e.prevent_default(),
                            ondrop: move |_| {
                                let dk = dragging_key.peek().clone();
                                if let Some(dk) = dk {
                                    dragging_key.set(None);
                                    assign_drop(dk, Some(cid_drop.clone()));
                                }
                            },
                            h3 {
                                "#{c.cycle.number} {c.cycle.name}"
                                span { class: "note", "{c.cycle.starts_at} → {c.cycle.ends_at} · {c_tickets.len()} issues · {c.total_points:.1} pts" }
                                span { style: "margin-left: 8px;", Badge { label: c.cycle.status.clone(), tone } }
                            }
                            if c_tickets.is_empty() {
                                div { class: "empty", "Drag issues here to plan this cycle." }
                            } else {
                                div { style: "padding: 0;",
                                    for t in c_tickets {
                                        {
                                            let kd = t.key_text.clone();
                                            let ko = t.key_text.clone();
                                            let kr = t.key_text.clone();
                                            let rm = assign_rm.clone();
                                            rsx! {
                                                div {
                                                    class: "desk-backlog-row",
                                                    draggable: true,
                                                    ondragstart: move |_| dragging_key.set(Some(kd.clone())),
                                                    button { r#type: "button", class: "btn ghost sm", onclick: move |_| on_open.call(ko.clone()), "{t.key_text}" }
                                                    span { style: "flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{t.title}" }
                                                    span { class: "chip", "{t.state_name}" }
                                                    if t.priority != "none" {
                                                        span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                                    }
                                                    if let Some(pts) = t.estimate_points { span { class: "chip", "{pts}pt" } }
                                                    button {
                                                        r#type: "button",
                                                        class: "btn ghost sm",
                                                        onclick: move |_| rm(kr.clone(), None),
                                                        "→ Backlog"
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

            section {
                class: "set",
                ondragover: move |e| e.prevent_default(),
                ondrop: move |_| {
                    let dk = dragging_key.peek().clone();
                    if let Some(dk) = dk {
                        dragging_key.set(None);
                        assign_cycle(dk, None);
                    }
                },
                h3 {
                    "Unscheduled Backlog"
                    span { class: "note", "{backlog_tickets.len()} issues" }
                }
                if backlog_tickets.is_empty() {
                    div { class: "empty", "Backlog is empty." }
                } else {
                    div { style: "padding: 0;",
                        for t in backlog_tickets {
                            {
                                let kd = t.key_text.clone();
                                let ko = t.key_text.clone();
                                rsx! {
                                    div {
                                        class: "desk-backlog-row",
                                        draggable: true,
                                        ondragstart: move |_| dragging_key.set(Some(kd.clone())),
                                        button { r#type: "button", class: "btn ghost sm", onclick: move |_| on_open.call(ko.clone()), "{t.key_text}" }
                                        span { style: "flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{t.title}" }
                                        span { class: "chip", "{t.state_name}" }
                                        if t.priority != "none" {
                                            span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                        }
                                        if let Some(pts) = t.estimate_points { span { class: "chip", "{pts}pt" } }
                                    }
                                }
                            }
                        }
                    }
                }
                div {
                    div { class: "tb", style: "margin: 0;",
                        input {
                            style: "flex: 1 1 240px;",
                            placeholder: "Quick-add issue to backlog…",
                            value: "{quick_title}",
                            oninput: move |e| quick_title.set(e.value()),
                        }
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            onclick: {
                                let tr = transport.clone();
                                let proj = project.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let proj = proj.clone();
                                    let title = quick_title();
                                    if title.trim().is_empty() { return; }
                                    spawn(async move {
                                        match tr.request_json("POST", "/bff/v1/desk/tickets", Some(json!({ "project": proj, "title": title, "state": "backlog" }))).await {
                                            Ok(_) => {
                                                quick_title.set(String::new());
                                                on_refresh.call(());
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            "Add Issue"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn CyclesView(
    transport: BrowserTransport,
    project: String,
    cycles: Vec<CycleWithMetrics>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut name = use_signal(String::new);
    let mut starts = use_signal(|| "2026-12-20".to_owned());
    let mut ends = use_signal(|| "2027-01-03".to_owned());
    let mut goal = use_signal(String::new);

    rsx! {
        div { class: "desk-stack",
            section { class: "set",
                h3 { "Create Cycle" span { class: "note", "Project {project}" } }
                div {
                    div { class: "tb", style: "margin: 0;",
                        input { placeholder: "Cycle name (e.g. Sprint 12)", value: "{name}", oninput: move |e| name.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "Start YYYY-MM-DD", value: "{starts}", oninput: move |e| starts.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "End YYYY-MM-DD", value: "{ends}", oninput: move |e| ends.set(e.value()) }
                        input { style: "flex: 1 1 200px;", placeholder: "Cycle goal", value: "{goal}", oninput: move |e| goal.set(e.value()) }
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            disabled: name().trim().is_empty(),
                            onclick: {
                                let tr = transport.clone();
                                let proj = project.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let proj = proj.clone();
                                    let n = name();
                                    let s = starts();
                                    let en = ends();
                                    let g = goal();
                                    spawn(async move {
                                        match tr.request_json(
                                            "POST",
                                            &format!("/bff/v1/desk/projects/{proj}/cycles"),
                                            Some(json!({ "name": n, "starts_at": s, "ends_at": en, "goal": g, "status": "active" })),
                                        ).await {
                                            Ok(_) => {
                                                name.set(String::new());
                                                goal.set(String::new());
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Cycle created"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            "Create Cycle"
                        }
                    }
                }
            }

            if cycles.is_empty() {
                section { class: "set",
                    div {
                        EmptyState {
                            icon: "clock".to_owned(),
                            title: "No cycles yet".to_owned(),
                            hint: "Create a time-boxed cycle above to track velocity and sprint progress.".to_owned(),
                        }
                    }
                }
            } else {
                for c in cycles {
                    {
                        let pct = if c.total_count > 0 { (c.done_count * 100) / c.total_count } else { 0 };
                        let cid = c.cycle.id.clone();
                        let proj = project.clone();
                        let tr = transport.clone();
                        let tone = match c.cycle.status.as_str() {
                            "active" => StatusTone::Ok,
                            "completed" => StatusTone::None,
                            _ => StatusTone::Warn,
                        };
                        rsx! {
                            section { class: "set",
                                h3 {
                                    "#{c.cycle.number} {c.cycle.name}"
                                    span { class: "note", "{c.cycle.starts_at} → {c.cycle.ends_at}" }
                                    span { style: "margin-left: 8px;", Badge { label: c.cycle.status.clone(), tone } }
                                }
                                div {
                                    if !c.cycle.goal.is_empty() {
                                        p { class: "mute", "{c.cycle.goal}" }
                                    }
                                    div { class: "desk-progress-row",
                                        div { class: "bar", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                        span { "{c.done_count}/{c.total_count} issues ({pct}%) · {c.done_points:.1}/{c.total_points:.1} pts" }
                                        if c.cycle.status != "completed" {
                                            ConfirmButton {
                                                label: "Close & Rollover".to_owned(),
                                                class: "ghost small".to_owned(),
                                                on_confirm: move |_| {
                                                    let tr = tr.clone();
                                                    let proj = proj.clone();
                                                    let cid = cid.clone();
                                                    spawn(async move {
                                                        match tr.request_json(
                                                            "POST",
                                                            &format!("/bff/v1/desk/projects/{proj}/cycles/{cid}/rollover"),
                                                            Some(json!({})),
                                                        ).await {
                                                            Ok(_) => {
                                                                on_refresh.call(());
                                                                on_flash.call(Flash::success("Cycle closed and unfinished issues rolled over"));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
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
            }
        }
    }
}

fn day_ordinal(iso_opt: Option<&str>) -> Option<i64> {
    let raw = iso_opt?.trim();
    let date_part = raw.get(..10)?;
    let mut parts = date_part.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    Some(y * 365 + m * 30 + d)
}

#[component]
pub fn RoadmapView(
    transport: BrowserTransport,
    project: String,
    milestones: Vec<MilestoneWithMetrics>,
    tickets: Vec<TicketSummary>,
    on_open: EventHandler<String>,
    on_changelog: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut name = use_signal(String::new);
    let mut start_date = use_signal(String::new);
    let mut target_date = use_signal(String::new);
    let mut bank_cache = use_signal(|| "bresilla".to_owned());
    let mut bank_version = use_signal(String::new);
    let mut zoom = use_signal(|| "quarter".to_owned());

    let epics: Vec<TicketSummary> = tickets
        .into_iter()
        .filter(|t| t.kind == "epic" || t.start_date.is_some() || t.due_at.is_some())
        .collect();

    let mut all_ords: Vec<i64> = Vec::new();
    for m in &milestones {
        if let Some(o) = day_ordinal(m.milestone.start_date.as_deref()) {
            all_ords.push(o);
        }
        if let Some(o) = day_ordinal(m.milestone.target_date.as_deref()) {
            all_ords.push(o);
        }
    }
    for e in &epics {
        if let Some(o) = day_ordinal(e.start_date.as_deref()) {
            all_ords.push(o);
        }
        if let Some(o) = day_ordinal(e.due_at.as_deref()) {
            all_ords.push(o);
        }
    }
    let min_ord = all_ords.iter().copied().min().unwrap_or(2026 * 365 + 360);
    let span_days = match zoom().as_str() {
        "week" => 14,
        "month" => 45,
        _ => 120,
    };
    let max_ord = all_ords
        .iter()
        .copied()
        .max()
        .unwrap_or(min_ord + span_days)
        .max(min_ord + span_days);
    let total_span = (max_ord - min_ord).max(1) as f64;

    rsx! {
        div { class: "desk-stack",
            section { class: "set",
                h3 {
                    "Roadmap Timeline"
                    span { class: "note", "{milestones.len()} milestones · {epics.len()} scheduled epics/issues" }
                }
                div {
                    div { class: "tb",
                        div { class: "seg",
                            for (z, lbl) in [("week", "Week"), ("month", "Month"), ("quarter", "Quarter")] {
                                button {
                                    r#type: "button",
                                    class: if zoom() == z { "on" } else { "" },
                                    onclick: move |_| zoom.set(z.to_owned()),
                                    "{lbl}"
                                }
                            }
                        }
                    }
                    if milestones.is_empty() && epics.is_empty() {
                        EmptyState {
                            icon: "milestone".to_owned(),
                            title: "Nothing scheduled yet".to_owned(),
                            hint: "Create a milestone below or set start/due dates on epics to populate the timeline.".to_owned(),
                        }
                    } else {
                        div { class: "desk-gantt",
                            for m in &milestones {
                                {
                                    let s = day_ordinal(m.milestone.start_date.as_deref())
                                        .or_else(|| day_ordinal(m.milestone.target_date.as_deref()).map(|d| d - 14))
                                        .unwrap_or(min_ord);
                                    let e = day_ordinal(m.milestone.target_date.as_deref())
                                        .unwrap_or(s + 14)
                                        .max(s + 3);
                                    let left_pct = (((s - min_ord) as f64 / total_span) * 100.0).clamp(0.0, 92.0);
                                    let width_pct = (((e - s) as f64 / total_span) * 100.0).clamp(8.0, 100.0 - left_pct);
                                    let pct = if m.total_tickets > 0 { (m.done_tickets * 100) / m.total_tickets } else { 0 };
                                    let mid = m.milestone.id.clone();
                                    let proj = project.clone();
                                    let tr = transport.clone();
                                    rsx! {
                                        div { class: "desk-gantt-row",
                                            div { class: "desk-gantt-label",
                                                strong { "{m.milestone.name}" }
                                                if let Some(ref bv) = m.milestone.bank_version {
                                                    span { class: "desk-dev-pill desk-dev-ok", "bank:{bv}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "btn ghost sm",
                                                    style: "margin-left: auto;",
                                                    onclick: move |_| {
                                                        let tr = tr.clone();
                                                        let proj = proj.clone();
                                                        let mid = mid.clone();
                                                        spawn(async move {
                                                            match tr.request_json(
                                                                "GET",
                                                                &format!("/bff/v1/desk/projects/{proj}/milestones/{mid}/changelog"),
                                                                None,
                                                            ).await {
                                                                Ok(v) => on_changelog.call(v["markdown"].as_str().unwrap_or("").to_owned()),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                        });
                                                    },
                                                    "Notes"
                                                }
                                            }
                                            div { class: "desk-gantt-track",
                                                div {
                                                    class: "desk-gantt-bar",
                                                    style: "left: {left_pct:.1}%; width: {width_pct:.1}%;",
                                                    span { "{m.milestone.start_date.clone().unwrap_or_default()} → {m.milestone.target_date.clone().unwrap_or_default()} ({pct}%)" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            for ep in epics {
                                {
                                    let s = day_ordinal(ep.start_date.as_deref())
                                        .or_else(|| day_ordinal(ep.due_at.as_deref()).map(|d| d - 7))
                                        .unwrap_or(min_ord);
                                    let e = day_ordinal(ep.due_at.as_deref())
                                        .unwrap_or(s + 7)
                                        .max(s + 2);
                                    let left_pct = (((s - min_ord) as f64 / total_span) * 100.0).clamp(0.0, 92.0);
                                    let width_pct = (((e - s) as f64 / total_span) * 100.0).clamp(6.0, 100.0 - left_pct);
                                    let ek = ep.key_text.clone();
                                    rsx! {
                                        div { class: "desk-gantt-row",
                                            div { class: "desk-gantt-label",
                                                button { r#type: "button", class: "btn ghost sm", onclick: move |_| on_open.call(ek.clone()), "{ep.key_text}" }
                                                span { "{ep.title}" }
                                            }
                                            div { class: "desk-gantt-track",
                                                div {
                                                    class: "desk-gantt-bar desk-gantt-epic",
                                                    style: "left: {left_pct:.1}%; width: {width_pct:.1}%;",
                                                    span { "{ep.state_name}" }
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

            section { class: "set",
                h3 { "New Milestone / Bank Release" }
                div {
                    div { class: "tb", style: "margin: 0;",
                        input { placeholder: "Milestone (e.g. v0.3.0)", value: "{name}", oninput: move |e| name.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "Start YYYY-MM-DD", value: "{start_date}", oninput: move |e| start_date.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "Target YYYY-MM-DD", value: "{target_date}", oninput: move |e| target_date.set(e.value()) }
                        input { style: "width: 120px;", placeholder: "Bank cache", value: "{bank_cache}", oninput: move |e| bank_cache.set(e.value()) }
                        input { style: "width: 120px;", placeholder: "Bank version", value: "{bank_version}", oninput: move |e| bank_version.set(e.value()) }
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            disabled: name().trim().is_empty(),
                            onclick: {
                                let tr = transport.clone();
                                let proj = project.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let proj = proj.clone();
                                    let n = name();
                                    let sd = start_date();
                                    let td = target_date();
                                    let bc = bank_cache();
                                    let bv = bank_version();
                                    spawn(async move {
                                        match tr.request_json(
                                            "POST",
                                            &format!("/bff/v1/desk/projects/{proj}/milestones"),
                                            Some(json!({
                                                "name": n,
                                                "start_date": if sd.is_empty() { Value::Null } else { json!(sd) },
                                                "target_date": if td.is_empty() { Value::Null } else { json!(td) },
                                                "bank_cache": if bc.is_empty() { Value::Null } else { json!(bc) },
                                                "bank_version": if bv.is_empty() { Value::Null } else { json!(bv) },
                                            })),
                                        ).await {
                                            Ok(_) => {
                                                name.set(String::new());
                                                bank_version.set(String::new());
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Milestone created"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            "Create Milestone"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn CalendarView(
    tickets: Vec<TicketSummary>,
    milestones: Vec<MilestoneWithMetrics>,
    on_open: EventHandler<String>,
) -> Element {
    let mut by_date: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();
    for m in milestones {
        if let Some(td) = m.milestone.target_date {
            let day = td.chars().take(10).collect::<String>();
            by_date.entry(day).or_default().push((
                format!("Milestone: {}", m.milestone.name),
                String::new(),
                true,
            ));
        }
    }
    for t in tickets {
        if let Some(dd) = t.due_at {
            let day = dd.chars().take(10).collect::<String>();
            by_date.entry(day).or_default().push((
                format!("{} — {}", t.key_text, t.title),
                t.key_text,
                false,
            ));
        }
    }

    rsx! {
        section { class: "set",
            h3 { "Due-Date & Milestone Schedule" span { class: "note", "{by_date.len()} dates" } }
            div {
                if by_date.is_empty() {
                    EmptyState {
                        icon: "clock".to_owned(),
                        title: "No scheduled dates".to_owned(),
                        hint: "Assign due dates to tickets or target dates to milestones to populate the calendar.".to_owned(),
                    }
                } else {
                    div { class: "desk-cal-grid",
                        for (date, items) in by_date {
                            div { class: "desk-cal-day",
                                div { class: "desk-cal-date", "{date}" }
                                for (label, key, is_ms) in items {
                                    if is_ms {
                                        span { class: "pill ok", "{label}" }
                                    } else {
                                        button {
                                            r#type: "button",
                                            class: "btn ghost sm",
                                            style: "justify-content: flex-start; text-align: left;",
                                            onclick: move |_| on_open.call(key.clone()),
                                            "{label}"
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

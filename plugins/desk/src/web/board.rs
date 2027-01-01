//! Jira Software Kanban & Active Sprint Board with avatar quick filters, epic lozenges, drag-and-drop, and inline column create.

use crate::{
    protocol::{CycleWithMetrics, TicketSummary, WorkflowState},
    web::jira::{
        EpicPill, IssueTypeIcon, PriorityIcon, UserAvatar, dev_link_class, is_lease_active,
    },
};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{kit::Icon, web::BrowserTransport};
use halo_protocol::Flash;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn swimlane_groups(
    tickets: &[TicketSummary],
    all_tickets: &[TicketSummary],
    mode: &str,
) -> Vec<(String, Vec<TicketSummary>)> {
    if mode == "none" {
        return vec![("All Issues".to_owned(), tickets.to_vec())];
    }
    let mut map: BTreeMap<String, Vec<TicketSummary>> = BTreeMap::new();
    for t in tickets {
        let key = match mode {
            "priority" => match t.priority.as_str() {
                "urgent" => "0: Highest".to_owned(),
                "high" => "1: High".to_owned(),
                "medium" => "2: Medium".to_owned(),
                "low" => "3: Low".to_owned(),
                _ => "4: No Priority".to_owned(),
            },
            "assignee" => t
                .assignee
                .clone()
                .map(|a| format!("@{a}"))
                .unwrap_or_else(|| "Unassigned".to_owned()),
            "epic" => t
                .parent_id
                .clone()
                .map(|p| {
                    all_tickets
                        .iter()
                        .find(|x| x.id == p)
                        .map(|e| format!("{} — {}", e.key_text, e.title))
                        .unwrap_or(p)
                })
                .unwrap_or_else(|| "Issues without Epic".to_owned()),
            _ => "All".to_owned(),
        };
        map.entry(key).or_default().push(t.clone());
    }
    map.into_iter()
        .map(|(k, v)| {
            let label = k
                .split_once(": ")
                .map(|(_, rest)| rest.to_owned())
                .unwrap_or(k);
            (label, v)
        })
        .collect()
}

fn epic_label_for(ticket: &TicketSummary, all: &[TicketSummary]) -> Option<String> {
    let pid = ticket.parent_id.as_deref()?;
    all.iter()
        .find(|x| x.id == pid)
        .map(|e| e.title.clone())
        .or_else(|| Some(pid.to_owned()))
}

#[component]
pub fn BoardView(
    transport: BrowserTransport,
    active_project: String,
    states: Vec<WorkflowState>,
    tickets: Vec<TicketSummary>,
    cycles: Vec<CycleWithMetrics>,
    user: String,
    mut swimlane: Signal<String>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut search = use_signal(String::new);
    let mut filter_assignee = use_signal(|| Option::<String>::None);
    let mut filter_kind = use_signal(String::new);
    let mut filter_epic = use_signal(String::new);
    let mut filter_wave = use_signal(String::new);
    let mut only_mine = use_signal(|| false);
    let mut only_active_sprint = use_signal(|| false);
    let mut dragging_key = use_signal(|| Option::<String>::None);
    let mut drag_over_col = use_signal(|| Option::<String>::None);
    let mut quick_add_col = use_signal(|| Option::<String>::None);
    let mut quick_add_title = use_signal(String::new);
    let mut quick_add_kind = use_signal(|| "task".to_owned());

    let active_sprint = cycles.iter().find(|c| c.cycle.status == "active").cloned();
    let active_sprint_id = active_sprint.as_ref().map(|c| c.cycle.id.clone());

    let assignees: Vec<String> = {
        let mut set = BTreeSet::new();
        for t in &tickets {
            if let Some(ref a) = t.assignee
                && !a.trim().is_empty()
            {
                set.insert(a.clone());
            }
        }
        set.into_iter().collect()
    };

    let epics: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| t.kind == "epic")
        .cloned()
        .collect();

    let waves: Vec<i64> = {
        let mut set = BTreeSet::new();
        for t in &tickets {
            if let Some(w) = t.wave_index {
                set.insert(w);
            }
        }
        set.into_iter().collect()
    };

    let q_lc = search().trim().to_ascii_lowercase();
    let filtered: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| {
            if !q_lc.is_empty()
                && !t.title.to_ascii_lowercase().contains(&q_lc)
                && !t.key_text.to_ascii_lowercase().contains(&q_lc)
                && !t
                    .labels
                    .iter()
                    .any(|l| l.name.to_ascii_lowercase().contains(&q_lc))
            {
                return false;
            }
            if only_mine() && t.assignee.as_deref() != Some(user.as_str()) {
                return false;
            }
            if let Some(ref fa) = filter_assignee() {
                if fa == "__unassigned__" {
                    if t.assignee.is_some() {
                        return false;
                    }
                } else if t.assignee.as_deref() != Some(fa.as_str()) {
                    return false;
                }
            }
            if !filter_kind().is_empty() && t.kind != filter_kind() {
                return false;
            }
            if !filter_epic().is_empty() && t.parent_id.as_deref() != Some(filter_epic().as_str()) {
                return false;
            }
            if !filter_wave().is_empty()
                && t.wave_index.map(|w| w.to_string()).as_deref() != Some(filter_wave().as_str())
            {
                return false;
            }
            if only_active_sprint()
                && let Some(ref sid) = active_sprint_id
                && t.cycle_id.as_deref() != Some(sid.as_str())
            {
                return false;
            }
            true
        })
        .cloned()
        .collect();

    let has_filters = !search().trim().is_empty()
        || filter_assignee().is_some()
        || !filter_kind().is_empty()
        || !filter_epic().is_empty()
        || !filter_wave().is_empty()
        || only_mine()
        || only_active_sprint();

    let tr_move = transport.clone();
    let do_move = move |ticket_key: String, target_slug: String, before_key: Option<String>| {
        let tr = tr_move.clone();
        spawn(async move {
            let mut body = serde_json::Map::new();
            body.insert("state".into(), json!(target_slug));
            if let Some(bk) = before_key
                && bk != ticket_key
            {
                body.insert("before_ticket".into(), json!(bk));
            }
            match tr
                .request_json(
                    "POST",
                    &format!("/bff/v1/desk/tickets/{ticket_key}/move"),
                    Some(serde_json::Value::Object(body)),
                )
                .await
            {
                Ok(_) => on_refresh.call(()),
                Err(e) => on_flash.call(Flash::error(e.message)),
            }
        });
    };

    let lanes = swimlane_groups(&filtered, &tickets, &swimlane());

    rsx! {
        // Active sprint strip when a sprint is active
        if let Some(ref sp) = active_sprint {
            div { class: "jira-sprint-strip",
                div { class: "jira-sprint-strip-left",
                    span { class: "jira-st jira-st-progress", "ACTIVE SPRINT" }
                    strong { "{sp.cycle.name}" }
                    span { class: "mute", "{sp.cycle.starts_at} → {sp.cycle.ends_at}" }
                    if !sp.cycle.goal.trim().is_empty() {
                        span { class: "mute", "· {sp.cycle.goal}" }
                    }
                }
                div { class: "jira-sprint-strip-right",
                    span { class: "jira-pts-badge", "{sp.done_count}/{sp.total_count} done · {sp.done_points:.0}/{sp.total_points:.0} pts" }
                    button {
                        r#type: "button",
                        class: if only_active_sprint() { "fpill on" } else { "fpill" },
                        onclick: move |_| only_active_sprint.set(!only_active_sprint()),
                        "Sprint issues only"
                    }
                }
            }
        }

        // Jira Board Filter Bar
        div { class: "jira-filter-bar",
            label { class: "jira-search-box",
                Icon { name: "search".to_owned(), size: 14 }
                input {
                    r#type: "search",
                    placeholder: "Search this board",
                    value: "{search}",
                    oninput: move |e| search.set(e.value()),
                }
            }

            // Overlapping Jira Assignee Avatar Filter Stack
            div { class: "jira-avatar-stack",
                for a in assignees.iter().take(7) {
                    {
                        let a_click = a.clone();
                        let active = filter_assignee().as_deref() == Some(a.as_str());
                        rsx! {
                            button {
                                r#type: "button",
                                class: if active { "jira-av-btn on" } else { "jira-av-btn" },
                                title: "Filter by @{a}",
                                onclick: move |_| {
                                    if filter_assignee().as_deref() == Some(a_click.as_str()) {
                                        filter_assignee.set(None);
                                    } else {
                                        filter_assignee.set(Some(a_click.clone()));
                                    }
                                },
                                UserAvatar { name: a.clone(), size: 28, active }
                            }
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: if filter_assignee().as_deref() == Some("__unassigned__") { "jira-av-btn jira-av-unassigned on" } else { "jira-av-btn jira-av-unassigned" },
                    title: "Filter unassigned issues",
                    onclick: move |_| {
                        if filter_assignee().as_deref() == Some("__unassigned__") {
                            filter_assignee.set(None);
                        } else {
                            filter_assignee.set(Some("__unassigned__".to_owned()));
                        }
                    },
                    Icon { name: "user".to_owned(), size: 14 }
                }
            }

            if !user.is_empty() {
                button {
                    r#type: "button",
                    class: if only_mine() { "jira-qfilter on" } else { "jira-qfilter" },
                    onclick: move |_| only_mine.set(!only_mine()),
                    "Only My Issues"
                }
            }

            select {
                class: "jira-filter-sel",
                aria_label: "Filter by type",
                value: "{filter_kind}",
                onchange: move |e| filter_kind.set(e.value()),
                option { value: "", selected: filter_kind().is_empty(), "Type" }
                for (k, lbl) in [
                    ("epic", "Epic"),
                    ("story", "Story"),
                    ("task", "Task"),
                    ("todo", "Todo"),
                    ("gap", "Gap"),
                    ("bug", "Bug"),
                    ("incident", "Incident"),
                    ("chore", "Chore"),
                ] {
                    option { value: "{k}", selected: k == filter_kind(), "{lbl}" }
                }
            }

            if !epics.is_empty() {
                select {
                    class: "jira-filter-sel",
                    aria_label: "Filter by epic",
                    value: "{filter_epic}",
                    onchange: move |e| filter_epic.set(e.value()),
                    option { value: "", selected: filter_epic().is_empty(), "Epic" }
                    for ep in &epics {
                        option { value: "{ep.id}", selected: ep.id == filter_epic(), "{ep.key_text} — {ep.title}" }
                    }
                }
            }

            if !waves.is_empty() {
                select {
                    class: "jira-filter-sel",
                    aria_label: "Filter by wave",
                    value: "{filter_wave}",
                    onchange: move |e| filter_wave.set(e.value()),
                    option { value: "", selected: filter_wave().is_empty(), "Wave" }
                    for w in &waves {
                        {
                            let ws = w.to_string();
                            rsx! {
                                option { value: "{ws}", selected: ws == filter_wave(), "Wave {w}" }
                            }
                        }
                    }
                }
            }

            if has_filters {
                button {
                    r#type: "button",
                    class: "jira-clear-btn",
                    onclick: move |_| {
                        search.set(String::new());
                        filter_assignee.set(None);
                        filter_kind.set(String::new());
                        filter_epic.set(String::new());
                        filter_wave.set(String::new());
                        only_mine.set(false);
                        only_active_sprint.set(false);
                    },
                    "Clear filters"
                }
            }

            div { class: "jira-filter-end",
                span { class: "jira-filter-lbl", "GROUP BY" }
                select {
                    class: "jira-filter-sel",
                    aria_label: "Group board by",
                    value: "{swimlane}",
                    onchange: move |e| swimlane.set(e.value()),
                    option { value: "none", selected: swimlane() == "none", "None" }
                    option { value: "epic", selected: swimlane() == "epic", "Epic" }
                    option { value: "assignee", selected: swimlane() == "assignee", "Assignee" }
                    option { value: "priority", selected: swimlane() == "priority", "Priority" }
                }
            }
        }

        // Swimlanes + Columns
        for (lane_label, lane_tickets) in lanes {
            div { class: "jira-lane",
                if swimlane() != "none" {
                    div { class: "jira-lane-head",
                        span { class: "jira-lane-title", "{lane_label}" }
                        span { class: "jira-col-count", "{lane_tickets.len()}" }
                    }
                }
                div { class: "jira-board",
                    for ws in states.iter() {
                        {
                            let ws_id = ws.id.clone();
                            let ws_slug = ws.slug.clone();
                            let ws_slug_over = ws.slug.clone();
                            let ws_slug_drop = ws.slug.clone();
                            let ws_slug_add = ws.slug.clone();
                            let ws_slug_submit = ws.slug.clone();
                            let ws_is_done = ws.category == "completed";
                            let col_tickets: Vec<TicketSummary> = lane_tickets
                                .iter()
                                .filter(|t| t.state_id == ws_id)
                                .cloned()
                                .collect();
                            let wip_over = ws.wip_limit.is_some_and(|w| col_tickets.len() as i64 > w);
                            let is_over = drag_over_col().as_deref() == Some(ws.slug.as_str());
                            let is_adding = quick_add_col().as_deref() == Some(ws.slug.as_str());
                            let mv_col = do_move.clone();
                            let mv_card = do_move.clone();
                            let tr_q = transport.clone();
                            let proj_q = active_project.clone();
                            let active_sp_q = active_sprint_id.clone();
                            let only_sp_now = only_active_sprint();
                            let col_cls = match (is_over, wip_over) {
                                (true, _) => "jira-col drag-over",
                                (false, true) => "jira-col wip-over",
                                _ => "jira-col",
                            };
                            rsx! {
                                div {
                                    class: "{col_cls}",
                                    ondragover: move |e| {
                                        e.prevent_default();
                                        drag_over_col.set(Some(ws_slug_over.clone()));
                                    },
                                    ondragleave: move |_| drag_over_col.set(None),
                                    ondrop: move |_| {
                                        drag_over_col.set(None);
                                        let dk = dragging_key.peek().clone();
                                        if let Some(dk) = dk {
                                            dragging_key.set(None);
                                            mv_col(dk, ws_slug_drop.clone(), None);
                                        }
                                    },

                                    // Jira Uppercase Column Header
                                    div { class: "jira-col-head",
                                        span { class: "jira-col-title", "{ws.name}" }
                                        span { class: if wip_over { "jira-col-count over" } else { "jira-col-count" },
                                            if let Some(wip) = ws.wip_limit {
                                                "{col_tickets.len()} / MAX {wip}"
                                            } else {
                                                "{col_tickets.len()}"
                                            }
                                        }
                                        if ws_is_done {
                                            span { class: "jira-col-check", title: "Done column",
                                                Icon { name: "check".to_owned(), size: 13 }
                                            }
                                        }
                                    }

                                    // Cards
                                    div { class: "jira-col-cards",
                                        for t in col_tickets {
                                            {
                                                let key_click = t.key_text.clone();
                                                let key_drag = t.key_text.clone();
                                                let key_drop_before = t.key_text.clone();
                                                let slug_here = ws_slug.clone();
                                                let mv_b = mv_card.clone();
                                                let epic_lbl = epic_label_for(&t, &tickets);
                                                let is_done = t.state_category == "completed";
                                                let active_claim = is_lease_active(t.claim_expires_at.as_deref());
                                                let claim_actor = t
                                                    .claim_agent_id
                                                    .as_deref()
                                                    .filter(|s| !s.trim().is_empty())
                                                    .or(t.claimed_by.as_deref())
                                                    .unwrap_or("agent")
                                                    .to_owned();
                                                rsx! {
                                                    div {
                                                        class: "jira-card",
                                                        draggable: true,
                                                        ondragstart: move |_| dragging_key.set(Some(key_drag.clone())),
                                                        ondragover: move |e| e.prevent_default(),
                                                        ondrop: move |ev| {
                                                            ev.stop_propagation();
                                                            drag_over_col.set(None);
                                                            let dk = dragging_key.peek().clone();
                                                            if let Some(dk) = dk {
                                                                dragging_key.set(None);
                                                                mv_b(dk, slug_here.clone(), Some(key_drop_before.clone()));
                                                            }
                                                        },
                                                        onclick: move |_| on_open.call(key_click.clone()),

                                                        // Line 1: Summary (Jira puts title first!)
                                                        div { class: "jira-card-title", "{t.title}" }

                                                        // Line 2: Epic lozenge + wave + active claim + labels + dev status
                                                        if epic_lbl.is_some()
                                                            || t.wave_index.is_some()
                                                            || active_claim
                                                            || !t.labels.is_empty()
                                                            || !t.dev_links.is_empty()
                                                        {
                                                            div { class: "jira-card-mid",
                                                                if let Some(ep) = epic_lbl {
                                                                    EpicPill { label: ep }
                                                                }
                                                                if let Some(w) = t.wave_index {
                                                                    span { class: "desk-wave-badge", title: "Execution Wave {w}", "W{w}" }
                                                                }
                                                                if active_claim {
                                                                    span {
                                                                        class: "desk-lease-pill compact",
                                                                        title: "Claimed by {claim_actor}",
                                                                        span { class: "desk-lease-dot" }
                                                                        "{claim_actor}"
                                                                    }
                                                                }
                                                                for lbl in t.labels.iter().take(2) {
                                                                    span {
                                                                        class: "jira-label-chip",
                                                                        style: "border-color: {lbl.color};",
                                                                        "{lbl.name}"
                                                                    }
                                                                }
                                                                for dl in t.dev_links.iter().take(1) {
                                                                    span { class: dev_link_class(&dl.status), "{dl.provider}:{dl.status}" }
                                                                }
                                                            }
                                                        }

                                                        // Line 3: Type icon + Key left; Subtasks + Priority + Points + Avatar right
                                                        div { class: "jira-card-foot",
                                                            div { class: "jira-card-foot-left",
                                                                IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                                                                span {
                                                                    class: if is_done { "jira-card-key done" } else { "jira-card-key" },
                                                                    "{t.key_text}"
                                                                }
                                                            }
                                                            div { class: "jira-card-foot-right",
                                                                if t.subtask_total > 0 {
                                                                    span { class: "jira-sub-count", title: "Child issues",
                                                                        "{t.subtask_done}/{t.subtask_total}"
                                                                    }
                                                                }
                                                                if let Some(pts) = t.estimate_points {
                                                                    span { class: "jira-pts-pill", title: "Story points", "{pts}" }
                                                                }
                                                                PriorityIcon { priority: t.priority.clone(), size: 15 }
                                                                if let Some(ref a) = t.assignee {
                                                                    UserAvatar { name: a.clone(), size: 22 }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Jira inline "+ Create issue" at bottom of column
                                        if is_adding {
                                            div { class: "jira-inline-card",
                                                textarea {
                                                    rows: 2,
                                                    autofocus: true,
                                                    placeholder: "What needs to be done?",
                                                    value: "{quick_add_title}",
                                                    oninput: move |e| quick_add_title.set(e.value()),
                                                    onkeydown: {
                                                        let tr = tr_q.clone();
                                                        let proj = proj_q.clone();
                                                        let slug = ws_slug_submit.clone();
                                                        let sp_id = if only_sp_now { active_sp_q.clone() } else { None };
                                                        move |ev| {
                                                            if ev.key() == Key::Escape {
                                                                quick_add_col.set(None);
                                                            } else if ev.key() == Key::Enter && !ev.modifiers().shift() {
                                                                ev.prevent_default();
                                                                let title = quick_add_title().trim().to_owned();
                                                                if title.is_empty() {
                                                                    return;
                                                                }
                                                                let tr = tr.clone();
                                                                let proj = proj.clone();
                                                                let slug = slug.clone();
                                                                let kind = quick_add_kind();
                                                                let sp_id = sp_id.clone();
                                                                spawn(async move {
                                                                    let mut body = serde_json::Map::new();
                                                                    body.insert("project".into(), json!(proj));
                                                                    body.insert("title".into(), json!(title));
                                                                    body.insert("state".into(), json!(slug));
                                                                    body.insert("kind".into(), json!(kind));
                                                                    if let Some(cid) = sp_id {
                                                                        body.insert("cycle_id".into(), json!(cid));
                                                                    }
                                                                    match tr
                                                                        .request_json("POST", "/bff/v1/desk/tickets", Some(serde_json::Value::Object(body)))
                                                                        .await
                                                                    {
                                                                        Ok(_) => {
                                                                            quick_add_title.set(String::new());
                                                                            quick_add_col.set(None);
                                                                            on_refresh.call(());
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            }
                                                        }
                                                    },
                                                }
                                                div { class: "jira-inline-card-foot",
                                                    div { class: "jira-inline-field",
                                                        IssueTypeIcon { kind: quick_add_kind(), size: 15 }
                                                        select {
                                                            value: "{quick_add_kind}",
                                                            onchange: move |e| quick_add_kind.set(e.value()),
                                                            option { value: "task", "Task" }
                                                            option { value: "todo", "Todo" }
                                                            option { value: "gap", "Gap" }
                                                            option { value: "story", "Story" }
                                                            option { value: "bug", "Bug" }
                                                            option { value: "epic", "Epic" }
                                                        }
                                                    }
                                                    div { style: "display: inline-flex; gap: 4px;",
                                                        button {
                                                            r#type: "button",
                                                            class: "btn ghost sm",
                                                            onclick: move |_| quick_add_col.set(None),
                                                            "Cancel"
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "btn primary sm",
                                                            onclick: {
                                                                let tr = tr_q.clone();
                                                                let proj = proj_q.clone();
                                                                let slug = ws_slug_submit.clone();
                                                                let sp_id = if only_sp_now { active_sp_q.clone() } else { None };
                                                                move |_| {
                                                                    let title = quick_add_title().trim().to_owned();
                                                                    if title.is_empty() {
                                                                        return;
                                                                    }
                                                                    let tr = tr.clone();
                                                                    let proj = proj.clone();
                                                                    let slug = slug.clone();
                                                                    let kind = quick_add_kind();
                                                                    let sp_id = sp_id.clone();
                                                                    spawn(async move {
                                                                        let mut body = serde_json::Map::new();
                                                                        body.insert("project".into(), json!(proj));
                                                                        body.insert("title".into(), json!(title));
                                                                        body.insert("state".into(), json!(slug));
                                                                        body.insert("kind".into(), json!(kind));
                                                                        if let Some(cid) = sp_id {
                                                                            body.insert("cycle_id".into(), json!(cid));
                                                                        }
                                                                        match tr
                                                                            .request_json("POST", "/bff/v1/desk/tickets", Some(serde_json::Value::Object(body)))
                                                                            .await
                                                                        {
                                                                            Ok(_) => {
                                                                                quick_add_title.set(String::new());
                                                                                quick_add_col.set(None);
                                                                                on_refresh.call(());
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    });
                                                                }
                                                            },
                                                            "Create"
                                                        }
                                                    }
                                                }
                                            }
                                        } else {
                                            button {
                                                r#type: "button",
                                                class: "jira-col-create-btn",
                                                onclick: move |_| {
                                                    quick_add_col.set(Some(ws_slug_add.clone()));
                                                    quick_add_title.set(String::new());
                                                },
                                                Icon { name: "plus".to_owned(), size: 14 }
                                                span { "Create issue" }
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

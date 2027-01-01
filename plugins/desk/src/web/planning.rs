//! Jira Software Backlog (Epics panel + Sprint accordions + inline create), Timeline, Releases, Code, and Calendar views.

use crate::{
    protocol::{CycleWithMetrics, MilestoneWithMetrics, Project, TicketSummary, WorkflowState},
    web::jira::{
        EpicPill, IssueTypeIcon, PriorityIcon, StatusDropdown, StatusLozenge, UserAvatar,
        dev_link_class,
    },
};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{Badge, ConfirmButton, EmptyState, Icon},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn sprint_counts(tickets: &[TicketSummary]) -> (usize, usize, usize) {
    let mut todo = 0;
    let mut prog = 0;
    let mut done = 0;
    for t in tickets {
        match t.state_category.as_str() {
            "completed" => done += 1,
            "started" => prog += 1,
            _ => todo += 1,
        }
    }
    (todo, prog, done)
}

fn epic_label_for(ticket: &TicketSummary, all: &[TicketSummary]) -> Option<String> {
    let pid = ticket.parent_id.as_deref()?;
    all.iter()
        .find(|x| x.id == pid)
        .map(|e| e.title.clone())
        .or_else(|| Some(pid.to_owned()))
}

#[component]
pub fn BacklogView(
    transport: BrowserTransport,
    project: String,
    states: Vec<WorkflowState>,
    cycles: Vec<CycleWithMetrics>,
    tickets: Vec<TicketSummary>,
    selected_key: Option<String>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut search = use_signal(String::new);
    let mut show_epics = use_signal(|| false);
    let mut filter_epic = use_signal(|| Option::<String>::None);
    let mut filter_assignee = use_signal(|| Option::<String>::None);
    let mut collapsed_sprints = use_signal(BTreeSet::<String>::new);
    let mut dragging_key = use_signal(|| Option::<String>::None);
    let mut quick_target = use_signal(|| Option::<String>::None);
    let mut quick_title = use_signal(String::new);
    let mut quick_kind = use_signal(|| "task".to_owned());

    // Inline Create Sprint form inside Backlog header
    let mut show_create_sprint = use_signal(|| false);
    let mut sp_name = use_signal(String::new);
    let mut sp_start = use_signal(|| "2026-12-20".to_owned());
    let mut sp_end = use_signal(|| "2027-01-03".to_owned());
    let mut sp_goal = use_signal(String::new);

    let assignees: Vec<String> = {
        let mut s = BTreeSet::new();
        for t in &tickets {
            if let Some(ref a) = t.assignee
                && !a.trim().is_empty()
            {
                s.insert(a.clone());
            }
        }
        s.into_iter().collect()
    };

    let epics: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| t.kind == "epic")
        .cloned()
        .collect();

    let q_lc = search().trim().to_ascii_lowercase();
    let visible_tickets: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| {
            if !q_lc.is_empty()
                && !t.title.to_ascii_lowercase().contains(&q_lc)
                && !t.key_text.to_ascii_lowercase().contains(&q_lc)
            {
                return false;
            }
            if let Some(ref ep) = filter_epic()
                && t.parent_id.as_deref() != Some(ep.as_str())
                && t.id != *ep
            {
                return false;
            }
            if let Some(ref a) = filter_assignee()
                && t.assignee.as_deref() != Some(a.as_str())
            {
                return false;
            }
            true
        })
        .cloned()
        .collect();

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
    let backlog_tickets: Vec<TicketSummary> = visible_tickets
        .iter()
        .filter(|t| t.cycle_id.is_none())
        .cloned()
        .collect();
    let (bl_todo, bl_prog, bl_done) = sprint_counts(&backlog_tickets);

    rsx! {
        // Jira Backlog Filter Bar
        div { class: "jira-filter-bar",
            label { class: "jira-search-box",
                Icon { name: "search".to_owned(), size: 14 }
                input {
                    r#type: "search",
                    placeholder: "Search backlog",
                    value: "{search}",
                    oninput: move |e| search.set(e.value()),
                }
            }
            div { class: "jira-avatar-stack",
                for a in assignees.iter().take(6) {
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
            }
            button {
                r#type: "button",
                class: if show_epics() { "jira-qfilter on" } else { "jira-qfilter" },
                onclick: move |_| show_epics.set(!show_epics()),
                IssueTypeIcon { kind: "epic".to_owned(), size: 14 }
                span { "Epic ({epics.len()})" }
            }
            if filter_epic().is_some() || filter_assignee().is_some() || !search().is_empty() {
                button {
                    r#type: "button",
                    class: "jira-clear-btn",
                    onclick: move |_| {
                        search.set(String::new());
                        filter_epic.set(None);
                        filter_assignee.set(None);
                    },
                    "Clear filters"
                }
            }
        }

        div { class: if show_epics() { "jira-backlog-wrap with-epics" } else { "jira-backlog-wrap" },
            // Optional Jira Left Epics Panel
            if show_epics() {
                aside { class: "jira-epics-panel",
                    div { class: "jira-epics-head",
                        strong { "Epic" }
                        button {
                            r#type: "button",
                            class: "iconbtn",
                            title: "Close Epics panel",
                            onclick: move |_| show_epics.set(false),
                            "×"
                        }
                    }
                    button {
                        r#type: "button",
                        class: if filter_epic().is_none() { "jira-epic-item on" } else { "jira-epic-item" },
                        onclick: move |_| filter_epic.set(None),
                        span { "All issues" }
                        span { class: "jira-col-count", "{tickets.len()}" }
                    }
                    if epics.is_empty() {
                        p { class: "mute", style: "padding: 12px; font-size: var(--site-font-tiny);",
                            "No Epics yet. Create an issue with Type = Epic."
                        }
                    } else {
                        for ep in &epics {
                            {
                                let eid = ep.id.clone();
                                let active = filter_epic().as_deref() == Some(ep.id.as_str());
                                let kids: Vec<&TicketSummary> = tickets
                                    .iter()
                                    .filter(|x| x.parent_id.as_deref() == Some(ep.id.as_str()))
                                    .collect();
                                let done_k = kids.iter().filter(|x| x.state_category == "completed").count();
                                let pct = (done_k * 100).checked_div(kids.len()).unwrap_or(0);
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if active { "jira-epic-item on" } else { "jira-epic-item" },
                                        onclick: move |_| {
                                            if filter_epic().as_deref() == Some(eid.as_str()) {
                                                filter_epic.set(None);
                                            } else {
                                                filter_epic.set(Some(eid.clone()));
                                            }
                                        },
                                        div { class: "jira-epic-item-top",
                                            IssueTypeIcon { kind: "epic".to_owned(), size: 14 }
                                            span { class: "jira-epic-item-name", "{ep.title}" }
                                        }
                                        div { class: "jira-epic-item-bar",
                                            div { class: "meter", style: "flex: 1;", i { style: "width: {pct}%;" } }
                                            span { class: "mute", "{done_k}/{kids.len()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Main Sprints + Backlog Stack
            div { class: "jira-backlog-main",
                for c in active_and_upcoming {
                    {
                        let cid = c.cycle.id.clone();
                        let cid_toggle = c.cycle.id.clone();
                        let cid_drop = c.cycle.id.clone();
                        let cid_add = c.cycle.id.clone();
                        let cid_submit = c.cycle.id.clone();
                        let cid_roll = c.cycle.id.clone();
                        let is_collapsed = collapsed_sprints().contains(&cid);
                        let c_tickets: Vec<TicketSummary> = visible_tickets
                            .iter()
                            .filter(|t| t.cycle_id.as_deref() == Some(cid.as_str()))
                            .cloned()
                            .collect();
                        let (todo_n, prog_n, done_n) = sprint_counts(&c_tickets);
                        let assign_drop = assign_cycle.clone();
                        let assign_rm = assign_cycle.clone();
                        let is_adding = quick_target().as_deref() == Some(cid.as_str());
                        let tr_add = transport.clone();
                        let tr_roll = transport.clone();
                        let proj_add = project.clone();
                        let proj_roll = project.clone();
                        rsx! {
                            div {
                                class: "jira-sprint-box",
                                ondragover: move |e| e.prevent_default(),
                                ondrop: move |_| {
                                    let dk = dragging_key.peek().clone();
                                    if let Some(dk) = dk {
                                        dragging_key.set(None);
                                        assign_drop(dk, Some(cid_drop.clone()));
                                    }
                                },
                                div { class: "jira-sprint-head",
                                    button {
                                        r#type: "button",
                                        class: "jira-sprint-toggle",
                                        onclick: move |_| {
                                            let mut set = collapsed_sprints();
                                            if set.contains(&cid_toggle) {
                                                set.remove(&cid_toggle);
                                            } else {
                                                set.insert(cid_toggle.clone());
                                            }
                                            collapsed_sprints.set(set);
                                        },
                                        span { class: if is_collapsed { "jira-chev" } else { "jira-chev open" }, "▸" }
                                        strong { "{c.cycle.name}" }
                                        span { class: "jira-sprint-dates", "{c.cycle.starts_at} – {c.cycle.ends_at}" }
                                        span { class: "jira-sprint-count", "({c_tickets.len()} issues)" }
                                    }
                                    div { class: "jira-sprint-right",
                                        span { class: "jira-cnt-pill todo", title: "To Do", "{todo_n}" }
                                        span { class: "jira-cnt-pill prog", title: "In Progress", "{prog_n}" }
                                        span { class: "jira-cnt-pill done", title: "Done", "{done_n}" }
                                        ConfirmButton {
                                            label: if c.cycle.status == "active" { "Complete sprint".to_owned() } else { "Close sprint".to_owned() },
                                            class: "ghost small".to_owned(),
                                            on_confirm: move |_| {
                                                let tr = tr_roll.clone();
                                                let proj = proj_roll.clone();
                                                let cid = cid_roll.clone();
                                                spawn(async move {
                                                    match tr
                                                        .request_json(
                                                            "POST",
                                                            &format!("/bff/v1/desk/projects/{proj}/cycles/{cid}/rollover"),
                                                            Some(json!({})),
                                                        )
                                                        .await
                                                    {
                                                        Ok(_) => {
                                                            on_refresh.call(());
                                                            on_flash.call(Flash::success("Sprint completed and unfinished issues rolled over"));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            },
                                        }
                                    }
                                }

                                if !is_collapsed {
                                    div { class: "jira-sprint-rows",
                                        if c_tickets.is_empty() {
                                            div { class: "jira-sprint-empty",
                                                "Plan a sprint by dragging issues here from the backlog."
                                            }
                                        } else {
                                            for t in c_tickets {
                                                {
                                                    let kd = t.key_text.clone();
                                                    let ko = t.key_text.clone();
                                                    let kr = t.key_text.clone();
                                                    let rm = assign_rm.clone();
                                                    let ep_lbl = epic_label_for(&t, &tickets);
                                                    let is_sel = selected_key.as_deref() == Some(t.key_text.as_str());
                                                    let is_done = t.state_category == "completed";
                                                    rsx! {
                                                        div {
                                                            class: if is_sel { "jira-backlog-row on" } else { "jira-backlog-row" },
                                                            draggable: true,
                                                            ondragstart: move |_| dragging_key.set(Some(kd.clone())),
                                                            onclick: move |_| on_open.call(ko.clone()),
                                                            IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                                                            span { class: if is_done { "jira-row-key done" } else { "jira-row-key" }, "{t.key_text}" }
                                                            span { class: "jira-row-title", "{t.title}" }
                                                            if let Some(ep) = ep_lbl {
                                                                EpicPill { label: ep }
                                                            }
                                                            StatusDropdown {
                                                                transport: transport.clone(),
                                                                ticket_key: t.key_text.clone(),
                                                                state_slug: t.state_slug.clone(),
                                                                state_category: t.state_category.clone(),
                                                                states: states.clone(),
                                                                on_refresh,
                                                                on_flash,
                                                            }
                                                            if let Some(pts) = t.estimate_points {
                                                                span { class: "jira-pts-pill", "{pts}" }
                                                            }
                                                            PriorityIcon { priority: t.priority.clone(), size: 15 }
                                                            if let Some(ref a) = t.assignee {
                                                                UserAvatar { name: a.clone(), size: 22 }
                                                            }
                                                            button {
                                                                r#type: "button",
                                                                class: "jira-row-move-btn",
                                                                title: "Move to Backlog",
                                                                onclick: move |ev| {
                                                                    ev.stop_propagation();
                                                                    rm(kr.clone(), None);
                                                                },
                                                                "↓"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Inline "+ Create issue" inside Sprint
                                    if is_adding {
                                        div { class: "jira-backlog-create-form",
                                            IssueTypeIcon { kind: quick_kind(), size: 16 }
                                            select {
                                                value: "{quick_kind}",
                                                onchange: move |e| quick_kind.set(e.value()),
                                                option { value: "task", "Task" }
                                                option { value: "todo", "Todo" }
                                                option { value: "gap", "Gap" }
                                                option { value: "story", "Story" }
                                                option { value: "bug", "Bug" }
                                            }
                                            input {
                                                autofocus: true,
                                                placeholder: "What needs to be done?",
                                                value: "{quick_title}",
                                                oninput: move |e| quick_title.set(e.value()),
                                            }
                                            button {
                                                r#type: "button",
                                                class: "btn primary sm",
                                                onclick: move |_| {
                                                    let title = quick_title().trim().to_owned();
                                                    if title.is_empty() { return; }
                                                    let tr = tr_add.clone();
                                                    let proj = proj_add.clone();
                                                    let cid = cid_submit.clone();
                                                    let kd = quick_kind();
                                                    spawn(async move {
                                                        match tr.request_json(
                                                            "POST",
                                                            "/bff/v1/desk/tickets",
                                                            Some(json!({ "project": proj, "title": title, "kind": kd, "cycle_id": cid })),
                                                        ).await {
                                                            Ok(_) => {
                                                                quick_title.set(String::new());
                                                                quick_target.set(None);
                                                                on_refresh.call(());
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                },
                                                "Create"
                                            }
                                            button {
                                                r#type: "button",
                                                class: "btn ghost sm",
                                                onclick: move |_| quick_target.set(None),
                                                "Cancel"
                                            }
                                        }
                                    } else {
                                        button {
                                            r#type: "button",
                                            class: "jira-sprint-create-btn",
                                            onclick: move |_| {
                                                quick_target.set(Some(cid_add.clone()));
                                                quick_title.set(String::new());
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

                // Backlog Section
                div {
                    class: "jira-sprint-box jira-backlog-box",
                    ondragover: move |e| e.prevent_default(),
                    ondrop: move |_| {
                        let dk = dragging_key.peek().clone();
                        if let Some(dk) = dk {
                            dragging_key.set(None);
                            assign_cycle(dk, None);
                        }
                    },
                    div { class: "jira-sprint-head",
                        div { class: "jira-sprint-toggle",
                            strong { "Backlog" }
                            span { class: "jira-sprint-count", "({backlog_tickets.len()} issues)" }
                        }
                        div { class: "jira-sprint-right",
                            span { class: "jira-cnt-pill todo", title: "To Do", "{bl_todo}" }
                            span { class: "jira-cnt-pill prog", title: "In Progress", "{bl_prog}" }
                            span { class: "jira-cnt-pill done", title: "Done", "{bl_done}" }
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                onclick: move |_| show_create_sprint.set(!show_create_sprint()),
                                "Create sprint"
                            }
                        }
                    }

                    if show_create_sprint() {
                        div { class: "jira-create-sprint-bar",
                            input {
                                placeholder: "Sprint name (e.g. Sprint 14)",
                                value: "{sp_name}",
                                oninput: move |e| sp_name.set(e.value()),
                            }
                            input {
                                style: "width: 132px;",
                                placeholder: "Start YYYY-MM-DD",
                                value: "{sp_start}",
                                oninput: move |e| sp_start.set(e.value()),
                            }
                            input {
                                style: "width: 132px;",
                                placeholder: "End YYYY-MM-DD",
                                value: "{sp_end}",
                                oninput: move |e| sp_end.set(e.value()),
                            }
                            input {
                                style: "flex: 1 1 160px;",
                                placeholder: "Sprint goal",
                                value: "{sp_goal}",
                                oninput: move |e| sp_goal.set(e.value()),
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                disabled: sp_name().trim().is_empty(),
                                onclick: {
                                    let tr = transport.clone();
                                    let proj = project.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let proj = proj.clone();
                                        let n = sp_name();
                                        let s = sp_start();
                                        let en = sp_end();
                                        let g = sp_goal();
                                        spawn(async move {
                                            match tr.request_json(
                                                "POST",
                                                &format!("/bff/v1/desk/projects/{proj}/cycles"),
                                                Some(json!({ "name": n, "starts_at": s, "ends_at": en, "goal": g, "status": "active" })),
                                            ).await {
                                                Ok(_) => {
                                                    sp_name.set(String::new());
                                                    sp_goal.set(String::new());
                                                    show_create_sprint.set(false);
                                                    on_refresh.call(());
                                                    on_flash.call(Flash::success("Sprint created"));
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

                    div { class: "jira-sprint-rows",
                        if backlog_tickets.is_empty() {
                            div { class: "jira-sprint-empty", "Your backlog is empty." }
                        } else {
                            for t in backlog_tickets {
                                {
                                    let kd = t.key_text.clone();
                                    let ko = t.key_text.clone();
                                    let ep_lbl = epic_label_for(&t, &tickets);
                                    let is_sel = selected_key.as_deref() == Some(t.key_text.as_str());
                                    let is_done = t.state_category == "completed";
                                    rsx! {
                                        div {
                                            class: if is_sel { "jira-backlog-row on" } else { "jira-backlog-row" },
                                            draggable: true,
                                            ondragstart: move |_| dragging_key.set(Some(kd.clone())),
                                            onclick: move |_| on_open.call(ko.clone()),
                                            IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                                            span { class: if is_done { "jira-row-key done" } else { "jira-row-key" }, "{t.key_text}" }
                                            span { class: "jira-row-title", "{t.title}" }
                                            if let Some(ep) = ep_lbl {
                                                EpicPill { label: ep }
                                            }
                                            StatusDropdown {
                                                transport: transport.clone(),
                                                ticket_key: t.key_text.clone(),
                                                state_slug: t.state_slug.clone(),
                                                state_category: t.state_category.clone(),
                                                states: states.clone(),
                                                on_refresh,
                                                on_flash,
                                            }
                                            if let Some(pts) = t.estimate_points {
                                                span { class: "jira-pts-pill", "{pts}" }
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

                    // Inline "+ Create issue" inside Backlog
                    if quick_target().as_deref() == Some("__backlog__") {
                        div { class: "jira-backlog-create-form",
                            IssueTypeIcon { kind: quick_kind(), size: 16 }
                            select {
                                value: "{quick_kind}",
                                onchange: move |e| quick_kind.set(e.value()),
                                option { value: "task", "Task" }
                                option { value: "todo", "Todo" }
                                option { value: "gap", "Gap" }
                                option { value: "story", "Story" }
                                option { value: "bug", "Bug" }
                                option { value: "epic", "Epic" }
                            }
                            input {
                                autofocus: true,
                                placeholder: "What needs to be done?",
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
                                        let title = quick_title().trim().to_owned();
                                        if title.is_empty() { return; }
                                        let tr = tr.clone();
                                        let proj = proj.clone();
                                        let kd = quick_kind();
                                        spawn(async move {
                                            match tr.request_json(
                                                "POST",
                                                "/bff/v1/desk/tickets",
                                                Some(json!({ "project": proj, "title": title, "kind": kd, "state": "backlog" })),
                                            ).await {
                                                Ok(_) => {
                                                    quick_title.set(String::new());
                                                    quick_target.set(None);
                                                    on_refresh.call(());
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Create"
                            }
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                onclick: move |_| quick_target.set(None),
                                "Cancel"
                            }
                        }
                    } else {
                        button {
                            r#type: "button",
                            class: "jira-sprint-create-btn",
                            onclick: move |_| {
                                quick_target.set(Some("__backlog__".to_owned()));
                                quick_title.set(String::new());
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
    let mut zoom = use_signal(|| "quarter".to_owned());
    let mut expanded_epics = use_signal(BTreeSet::<String>::new);
    let mut new_epic_title = use_signal(String::new);

    let epics: Vec<TicketSummary> = tickets
        .iter()
        .filter(|t| t.kind == "epic" || t.start_date.is_some() || t.due_at.is_some())
        .cloned()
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
    let min_ord = all_ords.iter().copied().min().unwrap_or(2026 * 365 + 350);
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
        div { class: "jira-filter-bar",
            span { class: "mute", style: "font-size: var(--site-font-small);", "{epics.len()} timeline items · {milestones.len()} releases" }
            div { class: "jira-filter-end",
                div { class: "seg",
                    for (z, lbl) in [("week", "Weeks"), ("month", "Months"), ("quarter", "Quarters")] {
                        button {
                            r#type: "button",
                            class: if zoom() == z { "on" } else { "" },
                            onclick: move |_| zoom.set(z.to_owned()),
                            "{lbl}"
                        }
                    }
                }
            }
        }

        div { class: "jira-timeline-box",
            div { class: "jira-timeline-head",
                div { class: "jira-timeline-col-left", "Epics & Releases" }
                div { class: "jira-timeline-col-right",
                    span { "Start" }
                    span { "Midpoint" }
                    span { "Horizon" }
                }
            }

            if milestones.is_empty() && epics.is_empty() {
                div { style: "padding: var(--s5);",
                    EmptyState {
                        icon: "milestone".to_owned(),
                        title: "Nothing on the timeline yet".to_owned(),
                        hint: "Create an Epic below or add start/due dates to issues and releases.".to_owned(),
                    }
                }
            } else {
                for m in &milestones {
                    {
                        let s = day_ordinal(m.milestone.start_date.as_deref())
                            .or_else(|| day_ordinal(m.milestone.target_date.as_deref()).map(|d| d - 14))
                            .unwrap_or(min_ord);
                        let e = day_ordinal(m.milestone.target_date.as_deref())
                            .unwrap_or(s + 14)
                            .max(s + 3);
                        let left_pct = (((s - min_ord) as f64 / total_span) * 100.0).clamp(0.0, 90.0);
                        let width_pct = (((e - s) as f64 / total_span) * 100.0).clamp(8.0, 100.0 - left_pct);
                        let pct = if m.total_tickets > 0 { (m.done_tickets * 100) / m.total_tickets } else { 0 };
                        let mid = m.milestone.id.clone();
                        let proj = project.clone();
                        let tr = transport.clone();
                        rsx! {
                            div { class: "jira-timeline-row",
                                div { class: "jira-timeline-label",
                                    Icon { name: "tag".to_owned(), size: 14 }
                                    strong { "{m.milestone.name}" }
                                    if let Some(ref bv) = m.milestone.bank_version {
                                        span { class: "jira-dev-pill jira-dev-ok", "bank:{bv}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "jira-row-move-btn",
                                        style: "margin-left: auto;",
                                        title: "Release notes",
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
                                div { class: "jira-timeline-track",
                                    div {
                                        class: "jira-timeline-bar release",
                                        style: "left: {left_pct:.1}%; width: {width_pct:.1}%;",
                                        span { "{m.milestone.name} ({pct}%)" }
                                    }
                                }
                            }
                        }
                    }
                }

                for ep in &epics {
                    {
                        let eid = ep.id.clone();
                        let eid_btn = ep.id.clone();
                        let ek = ep.key_text.clone();
                        let children: Vec<TicketSummary> = tickets
                            .iter()
                            .filter(|c| c.parent_id.as_deref() == Some(ep.id.as_str()))
                            .cloned()
                            .collect();
                        let is_exp = expanded_epics().contains(&eid);
                        let s = day_ordinal(ep.start_date.as_deref())
                            .or_else(|| day_ordinal(ep.due_at.as_deref()).map(|d| d - 7))
                            .unwrap_or(min_ord);
                        let e = day_ordinal(ep.due_at.as_deref())
                            .unwrap_or(s + 10)
                            .max(s + 3);
                        let left_pct = (((s - min_ord) as f64 / total_span) * 100.0).clamp(0.0, 90.0);
                        let width_pct = (((e - s) as f64 / total_span) * 100.0).clamp(7.0, 100.0 - left_pct);
                        rsx! {
                            div { class: "jira-timeline-row",
                                div { class: "jira-timeline-label",
                                    if !children.is_empty() {
                                        button {
                                            r#type: "button",
                                            class: "jira-row-move-btn",
                                            onclick: move |_| {
                                                let mut set = expanded_epics();
                                                if set.contains(&eid_btn) { set.remove(&eid_btn); } else { set.insert(eid_btn.clone()); }
                                                expanded_epics.set(set);
                                            },
                                            if is_exp { "▾" } else { "▸" }
                                        }
                                    }
                                    IssueTypeIcon { kind: ep.kind.clone(), size: 15 }
                                    button {
                                        r#type: "button",
                                        class: "jira-link-btn",
                                        onclick: move |_| on_open.call(ek.clone()),
                                        "{ep.key_text}"
                                    }
                                    span { class: "jira-timeline-name", "{ep.title}" }
                                }
                                div { class: "jira-timeline-track",
                                    div {
                                        class: if ep.kind == "epic" { "jira-timeline-bar epic" } else { "jira-timeline-bar" },
                                        style: "left: {left_pct:.1}%; width: {width_pct:.1}%;",
                                        onclick: {
                                            let k2 = ep.key_text.clone();
                                            move |_| on_open.call(k2.clone())
                                        },
                                        span { "{ep.state_name}" }
                                    }
                                }
                            }
                            if is_exp {
                                for ch in children {
                                    {
                                        let ck = ch.key_text.clone();
                                        let cs = day_ordinal(ch.start_date.as_deref())
                                            .or_else(|| day_ordinal(ch.due_at.as_deref()).map(|d| d - 4))
                                            .unwrap_or(s);
                                        let ce = day_ordinal(ch.due_at.as_deref()).unwrap_or(cs + 5).max(cs + 2);
                                        let cl = (((cs - min_ord) as f64 / total_span) * 100.0).clamp(0.0, 92.0);
                                        let cw = (((ce - cs) as f64 / total_span) * 100.0).clamp(5.0, 100.0 - cl);
                                        rsx! {
                                            div { class: "jira-timeline-row child",
                                                div { class: "jira-timeline-label",
                                                    IssueTypeIcon { kind: ch.kind.clone(), size: 14 }
                                                    button {
                                                        r#type: "button",
                                                        class: "jira-link-btn",
                                                        onclick: move |_| on_open.call(ck.clone()),
                                                        "{ch.key_text}"
                                                    }
                                                    span { class: "jira-timeline-name", "{ch.title}" }
                                                }
                                                div { class: "jira-timeline-track",
                                                    div {
                                                        class: "jira-timeline-bar",
                                                        style: "left: {cl:.1}%; width: {cw:.1}%;",
                                                        span { "{ch.state_name}" }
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

            // Inline "+ Create Epic" footer
            div { class: "jira-backlog-create-form",
                IssueTypeIcon { kind: "epic".to_owned(), size: 16 }
                input {
                    placeholder: "+ Create Epic on timeline…",
                    value: "{new_epic_title}",
                    oninput: move |e| new_epic_title.set(e.value()),
                }
                button {
                    r#type: "button",
                    class: "btn primary sm",
                    disabled: new_epic_title().trim().is_empty(),
                    onclick: {
                        let tr = transport.clone();
                        let proj = project.clone();
                        move |_| {
                            let title = new_epic_title().trim().to_owned();
                            if title.is_empty() { return; }
                            let tr = tr.clone();
                            let proj = proj.clone();
                            spawn(async move {
                                match tr.request_json(
                                    "POST",
                                    "/bff/v1/desk/tickets",
                                    Some(json!({ "project": proj, "title": title, "kind": "epic" })),
                                ).await {
                                    Ok(_) => {
                                        new_epic_title.set(String::new());
                                        on_refresh.call(());
                                    }
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                            });
                        }
                    },
                    "Create Epic"
                }
            }
        }
    }
}

#[component]
pub fn ReleasesView(
    transport: BrowserTransport,
    project: String,
    milestones: Vec<MilestoneWithMetrics>,
    on_changelog: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut name = use_signal(String::new);
    let mut start_date = use_signal(String::new);
    let mut target_date = use_signal(String::new);
    let mut bank_cache = use_signal(|| "bresilla".to_owned());
    let mut bank_version = use_signal(String::new);
    let mut show_form = use_signal(|| false);

    rsx! {
        div { class: "jira-filter-bar",
            span { class: "mute", "{milestones.len()} versions" }
            div { class: "jira-filter-end",
                button {
                    r#type: "button",
                    class: "btn primary sm",
                    onclick: move |_| show_form.set(!show_form()),
                    Icon { name: "plus".to_owned(), size: 13 }
                    "Create version"
                }
            }
        }

        if show_form() {
            section { class: "set",
                h3 { "Create Release Version" }
                div {
                    div { class: "tb", style: "margin: 0;",
                        input { placeholder: "Version (e.g. v0.9.0)", value: "{name}", oninput: move |e| name.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "Start YYYY-MM-DD", value: "{start_date}", oninput: move |e| start_date.set(e.value()) }
                        input { style: "width: 140px;", placeholder: "Release YYYY-MM-DD", value: "{target_date}", oninput: move |e| target_date.set(e.value()) }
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
                                                show_form.set(false);
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Release version created"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            "Save"
                        }
                    }
                }
            }
        }

        section { class: "set",
            if milestones.is_empty() {
                div {
                    EmptyState {
                        icon: "tag".to_owned(),
                        title: "No releases yet".to_owned(),
                        hint: "Create a version to group issues, track completion progress, and generate release notes.".to_owned(),
                    }
                }
            } else {
                div { style: "padding: 0; overflow-x: auto;",
                    table { class: "record-table",
                        thead {
                            tr {
                                th { "Version" }
                                th { "Status" }
                                th { "Progress" }
                                th { "Start date" }
                                th { "Release date" }
                                th { "Bank package" }
                                th { "" }
                            }
                        }
                        tbody {
                            for m in milestones {
                                {
                                    let pct = if m.total_tickets > 0 { (m.done_tickets * 100) / m.total_tickets } else { 0 };
                                    let st_cat = if pct == 100 && m.total_tickets > 0 { "completed" } else { "started" };
                                    let st_lbl = if st_cat == "completed" { "RELEASED" } else { "UNRELEASED" };
                                    let mid = m.milestone.id.clone();
                                    let proj = project.clone();
                                    let tr = transport.clone();
                                    rsx! {
                                        tr {
                                            td { "data-label": "Version", strong { "{m.milestone.name}" } }
                                            td { "data-label": "Status", StatusLozenge { name: st_lbl.to_owned(), category: st_cat.to_owned() } }
                                            td { "data-label": "Progress",
                                                div { class: "jira-rel-prog",
                                                    div { class: "meter", style: "width: 110px;", i { style: "width: {pct}%;" } }
                                                    span { class: "mute", "{m.done_tickets}/{m.total_tickets} ({pct}%)" }
                                                }
                                            }
                                            td { "data-label": "Start date", span { class: "mute", "{m.milestone.start_date.clone().unwrap_or_else(|| \"—\".into())}" } }
                                            td { "data-label": "Release date", span { class: "mute", "{m.milestone.target_date.clone().unwrap_or_else(|| \"—\".into())}" } }
                                            td { "data-label": "Bank",
                                                if let Some(ref bv) = m.milestone.bank_version {
                                                    span { class: "jira-dev-pill jira-dev-ok", "{m.milestone.bank_cache.clone().unwrap_or_else(|| \"bresilla\".into())}:{bv}" }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td { "data-label": "",
                                                button {
                                                    r#type: "button",
                                                    class: "btn ghost sm",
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
                                                    "Release notes"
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
pub fn CodeView(
    transport: BrowserTransport,
    project: Option<Project>,
    tickets: Vec<TicketSummary>,
    on_open: EventHandler<String>,
    on_settings: EventHandler<()>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut git_state = use_signal(|| Option::<crate::protocol::GitStateSummary>::None);
    let mut syncing = use_signal(|| false);

    let proj_key_eff = project.as_ref().map(|p| p.key.clone()).unwrap_or_default();
    let is_git_eff = project
        .as_ref()
        .is_some_and(|p| p.effective_storage_mode() == "git");
    let sync_sha_eff = project
        .as_ref()
        .and_then(|p| p.last_git_sync_sha.clone())
        .unwrap_or_default();
    let tr_gs = transport.clone();
    use_effect(use_reactive(
        (&proj_key_eff, &is_git_eff, &sync_sha_eff),
        move |(pk, is_git, _sha)| {
            let tr = tr_gs.clone();
            spawn(async move {
                if pk.is_empty() || !is_git {
                    git_state.set(None);
                    return;
                }
                if let Ok(v) = tr
                    .request_json(
                        "GET",
                        &format!("/bff/v1/desk/projects/{pk}/git-state"),
                        None,
                    )
                    .await
                    && let Ok(gs) = serde_json::from_value::<crate::protocol::GitStateSummary>(v)
                {
                    git_state.set(Some(gs));
                }
            });
        },
    ));

    let linked: Vec<(TicketSummary, crate::protocol::DevLink)> = tickets
        .into_iter()
        .flat_map(|t| {
            let dls = t.dev_links.clone();
            dls.into_iter().map(move |dl| (t.clone(), dl))
        })
        .collect();

    rsx! {
        div { class: "desk-stack",
            if let Some(p) = project {
                {
                    let gs = git_state();
                    let sync_err = p
                        .last_git_sync_error
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            gs.as_ref()
                                .and_then(|g| g.last_git_sync_error.as_deref())
                                .filter(|s| !s.trim().is_empty())
                        })
                        .map(str::to_owned);
                    let sync_at = p
                        .last_git_sync_at
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            gs.as_ref()
                                .and_then(|g| g.last_git_sync_at.as_deref())
                                .filter(|s| !s.trim().is_empty())
                        })
                        .map(str::to_owned);
                    let commit_sha = p
                        .last_git_sync_sha
                        .clone()
                        .or_else(|| gs.as_ref().and_then(|g| g.commit_sha.clone()));
                    let file_count = gs.as_ref().map(|g| g.ticket_files.len());

                    rsx! {
                        section { class: "set",
                            h3 {
                                "Connected Repository"
                                span { class: "note", "{p.git_provider}" }
                                div { class: "actions",
                                    if p.effective_storage_mode() == "git" {
                                        button {
                                            r#type: "button",
                                            class: "btn ghost sm",
                                            disabled: syncing(),
                                            onclick: {
                                                let tr = transport.clone();
                                                let pk = p.key.clone();
                                                move |_| {
                                                    let tr = tr.clone();
                                                    let pk = pk.clone();
                                                    syncing.set(true);
                                                    spawn(async move {
                                                        match tr
                                                            .request_json(
                                                                "POST",
                                                                &format!("/bff/v1/desk/projects/{pk}/git-sync"),
                                                                None,
                                                            )
                                                            .await
                                                        {
                                                            Ok(v) => {
                                                                syncing.set(false);
                                                                on_refresh.call(());
                                                                let pushed = v["pushed"].as_bool().unwrap_or(false);
                                                                let note = v["push_note"].as_str().unwrap_or("");
                                                                if !pushed && !note.is_empty() {
                                                                    on_flash.call(Flash::error(format!(
                                                                        "Synced locally, push failed: {note}"
                                                                    )));
                                                                } else {
                                                                    on_flash.call(Flash::success("Synced .git state"));
                                                                }
                                                            }
                                                            Err(e) => {
                                                                syncing.set(false);
                                                                on_flash.call(Flash::error(e.message));
                                                            }
                                                        }
                                                    });
                                                }
                                            },
                                            if syncing() { "Syncing…" } else { "Sync .git now" }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn ghost sm",
                                        onclick: move |_| on_settings.call(()),
                                        "Repository settings"
                                    }
                                }
                            }
                            div {
                                if let Some(ref err) = sync_err {
                                    div { class: "flash bad", style: "margin-bottom: var(--s3);",
                                        span { "Last .git sync error: {err}" }
                                    }
                                }
                                div { class: "jira-code-meta",
                                    div {
                                        span { class: "mute", "Repository" }
                                        strong { style: "font-family: var(--site-code-font);",
                                            "{p.repo_binding.clone().unwrap_or_else(|| \"Unbound\".into())}"
                                        }
                                    }
                                    div {
                                        span { class: "mute", "Storage mode" }
                                        Badge {
                                            label: if p.effective_storage_mode() == "git" { p.git_ref.clone() } else { "Local SQLite".to_owned() },
                                            tone: if p.effective_storage_mode() == "git" {
                                                if sync_err.is_some() { StatusTone::Warn } else { StatusTone::Ok }
                                            } else {
                                                StatusTone::None
                                            },
                                        }
                                    }
                                    if let Some(ref sha) = commit_sha {
                                        div {
                                            span { class: "mute", "Last synced commit" }
                                            code { "{sha}" }
                                        }
                                    }
                                    if let Some(ref at) = sync_at {
                                        div {
                                            span { class: "mute", "Last synced at" }
                                            span { "{at.get(..19).unwrap_or(at).replace('T', \" \")}" }
                                        }
                                    }
                                    if let Some(n) = file_count {
                                        div {
                                            span { class: "mute", "Tracked files in ref" }
                                            strong { "{n} files" }
                                        }
                                    }
                                    if let Some(ref url) = p.repo_url {
                                        div {
                                            span { class: "mute", "Clone URL" }
                                            code { "{url}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 {
                    "Linked Commits, Pull Requests & CI Builds"
                    span { class: "note", "{linked.len()} links" }
                }
                if linked.is_empty() {
                    div {
                        EmptyState {
                            icon: "branch".to_owned(),
                            title: "No development links yet".to_owned(),
                            hint: "Mention an issue key (e.g. DESK-12) in a Veco commit message, PR title, or Cast build to link it automatically.".to_owned(),
                        }
                    }
                } else {
                    div { style: "padding: 0; overflow-x: auto;",
                        table { class: "record-table",
                            thead {
                                tr {
                                    th { "Issue" }
                                    th { "Provider" }
                                    th { "Status" }
                                    th { "Title" }
                                    th { "Updated" }
                                }
                            }
                            tbody {
                                for (t, dl) in linked {
                                    {
                                        let ko = t.key_text.clone();
                                        rsx! {
                                            tr {
                                                class: "open-row",
                                                onclick: move |_| on_open.call(ko.clone()),
                                                td { "data-label": "Issue",
                                                    span { style: "display: inline-flex; align-items: center; gap: 6px;",
                                                        IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                        span { class: "jira-row-key", "{t.key_text}" }
                                                    }
                                                }
                                                td { "data-label": "Provider", span { class: "chip", "{dl.provider}/{dl.kind}" } }
                                                td { "data-label": "Status", span { class: dev_link_class(&dl.status), "{dl.status}" } }
                                                td { "data-label": "Title",
                                                    if !dl.url.is_empty() {
                                                        a { href: "{dl.url}", target: "_blank", onclick: move |e| e.stop_propagation(), "{dl.title}" }
                                                    } else {
                                                        span { "{dl.title}" }
                                                    }
                                                }
                                                td { "data-label": "Updated", span { class: "mute", "{dl.updated_at}" } }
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
pub fn CalendarView(
    tickets: Vec<TicketSummary>,
    milestones: Vec<MilestoneWithMetrics>,
    on_open: EventHandler<String>,
) -> Element {
    let mut by_date: BTreeMap<String, Vec<(String, String, String, bool)>> = BTreeMap::new();
    for m in milestones {
        if let Some(td) = m.milestone.target_date {
            let day = td.chars().take(10).collect::<String>();
            by_date.entry(day).or_default().push((
                m.milestone.name,
                String::new(),
                "release".to_owned(),
                true,
            ));
        }
    }
    for t in tickets {
        if let Some(dd) = t.due_at {
            let day = dd.chars().take(10).collect::<String>();
            by_date
                .entry(day)
                .or_default()
                .push((t.title, t.key_text, t.kind, false));
        }
    }

    rsx! {
        section { class: "set",
            h3 { "Schedule" span { class: "note", "{by_date.len()} dates" } }
            div {
                if by_date.is_empty() {
                    EmptyState {
                        icon: "clock".to_owned(),
                        title: "No scheduled dates".to_owned(),
                        hint: "Set due dates on issues or release dates on versions to populate the calendar.".to_owned(),
                    }
                } else {
                    div { class: "desk-cal-grid",
                        for (date, items) in by_date {
                            div { class: "desk-cal-day",
                                div { class: "desk-cal-date", "{date}" }
                                for (label, key, kind, is_ms) in items {
                                    if is_ms {
                                        span { class: "jira-st jira-st-done", "Release: {label}" }
                                    } else {
                                        button {
                                            r#type: "button",
                                            class: "jira-cal-item",
                                            onclick: move |_| on_open.call(key.clone()),
                                            IssueTypeIcon { kind: kind.clone(), size: 14 }
                                            span { class: "jira-row-key", "{key}" }
                                            span { class: "jira-cal-title", "{label}" }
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

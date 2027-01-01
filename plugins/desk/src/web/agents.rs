//! Live Agents roster, lease monitor, workload inspector, and handoff controls.

use crate::{
    protocol::{AgentDetailResponse, AgentSummary, TicketSummary},
    web::jira::{IssueTypeIcon, PriorityIcon, StatusLozenge, UserAvatar, format_ttl_remaining},
};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{Badge, EmptyState, Icon, SkeletonRows},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::json;

fn status_tone(status: &str) -> StatusTone {
    match status {
        "working" | "online" => StatusTone::Ok,
        "idle" => StatusTone::Warn,
        _ => StatusTone::None,
    }
}

#[component]
pub fn AgentsView(
    transport: BrowserTransport,
    project: String,
    tickets: Vec<TicketSummary>,
    reload_seq: u64,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut agents = use_signal(Vec::<AgentSummary>::new);
    let mut loading = use_signal(|| true);
    let mut scope_all = use_signal(|| false);
    let mut search = use_signal(String::new);
    let mut selected_agent_id = use_signal(|| Option::<String>::None);
    let mut agent_detail = use_signal(|| Option::<AgentDetailResponse>::None);

    let mut reg_open = use_signal(|| false);
    let mut reg_id = use_signal(String::new);
    let mut reg_role = use_signal(|| "worker".to_owned());
    let mut reg_caps = use_signal(String::new);

    let tr_list = transport.clone();
    use_effect(use_reactive(
        (&project, &reload_seq),
        move |(proj, _seq)| {
            let all = scope_all();
            let tr = tr_list.clone();
            spawn(async move {
                let url = if all || proj.is_empty() {
                    "/bff/v1/desk/agents".to_owned()
                } else {
                    format!("/bff/v1/desk/agents?project={proj}")
                };
                match tr.request_json("GET", &url, None).await {
                    Ok(v) => {
                        if let Ok(list) = serde_json::from_value::<Vec<AgentSummary>>(v) {
                            agents.set(list);
                        }
                        loading.set(false);
                    }
                    Err(e) => {
                        loading.set(false);
                        on_flash.call(Flash::error(format!(
                            "Failed to load agents: {}",
                            e.message
                        )));
                    }
                }
            });
        },
    ));

    let tr_det = transport.clone();
    let sel_id = selected_agent_id();
    use_effect(use_reactive(
        (&sel_id, &reload_seq),
        move |(maybe_id, _seq)| {
            let tr = tr_det.clone();
            spawn(async move {
                let Some(aid) = maybe_id else {
                    agent_detail.set(None);
                    return;
                };
                if let Ok(v) = tr
                    .request_json("GET", &format!("/bff/v1/desk/agents/{aid}"), None)
                    .await
                    && let Ok(det) = serde_json::from_value::<AgentDetailResponse>(v)
                {
                    agent_detail.set(Some(det));
                }
            });
        },
    ));

    let all_agents = agents();
    let q_lc = search().trim().to_ascii_lowercase();
    let filtered: Vec<AgentSummary> = all_agents
        .iter()
        .filter(|a| {
            q_lc.is_empty()
                || a.id.to_ascii_lowercase().contains(&q_lc)
                || a.display_name.to_ascii_lowercase().contains(&q_lc)
                || a.role.to_ascii_lowercase().contains(&q_lc)
                || a.capabilities
                    .iter()
                    .any(|c| c.to_ascii_lowercase().contains(&q_lc))
        })
        .cloned()
        .collect();

    let working_n = all_agents.iter().filter(|a| a.status == "working").count();
    let online_n = all_agents
        .iter()
        .filter(|a| matches!(a.status.as_str(), "working" | "online"))
        .count();
    let leases_n: i64 = all_agents.iter().map(|a| a.active_claims_count).sum();
    let open_todos = tickets
        .iter()
        .filter(|t| {
            t.kind == "todo" && !matches!(t.state_category.as_str(), "completed" | "canceled")
        })
        .count();
    let open_gaps = tickets
        .iter()
        .filter(|t| {
            t.kind == "gap" && !matches!(t.state_category.as_str(), "completed" | "canceled")
        })
        .count();

    rsx! {
        div { class: "desk-agents-wrap",
            div { class: "jira-sum-kpis",
                div { class: "jira-sum-kpi",
                    span { class: "jira-sum-ico prog", Icon { name: "user".to_owned(), size: 18 } }
                    div {
                        strong { "{working_n} working · {online_n} online" }
                        span { class: "mute", "{all_agents.len()} tracked agents (DESK_ID)" }
                    }
                }
                div { class: "jira-sum-kpi",
                    span { class: "jira-sum-ico done", Icon { name: "key".to_owned(), size: 18 } }
                    div {
                        strong { "{leases_n} active leases" }
                        span { class: "mute", "Exclusively claimed tickets" }
                    }
                }
                div { class: "jira-sum-kpi",
                    span { class: "jira-sum-ico todo", Icon { name: "check".to_owned(), size: 18 } }
                    div {
                        strong { "{open_todos} open todos" }
                        span { class: "mute", "Agent & team checklists" }
                    }
                }
                div { class: "jira-sum-kpi",
                    span { class: if open_gaps > 0 { "jira-sum-ico bad" } else { "jira-sum-ico" }, Icon { name: "filter".to_owned(), size: 18 } }
                    div {
                        strong { "{open_gaps} open gaps" }
                        span { class: "mute", "Tracked gaps to resolve" }
                    }
                }
            }

            div { class: "jira-filter-bar",
                label { class: "jira-search-box",
                    Icon { name: "search".to_owned(), size: 14 }
                    input {
                        r#type: "search",
                        placeholder: "Filter agents by DESK_ID, role, or capability…",
                        value: "{search}",
                        oninput: move |e| search.set(e.value()),
                    }
                }
                div { class: "seg",
                    button {
                        r#type: "button",
                        class: if !scope_all() { "on" } else { "" },
                        onclick: move |_| {
                            scope_all.set(false);
                            on_refresh.call(());
                        },
                        "This project"
                    }
                    button {
                        r#type: "button",
                        class: if scope_all() { "on" } else { "" },
                        onclick: move |_| {
                            scope_all.set(true);
                            on_refresh.call(());
                        },
                        "All agents"
                    }
                }
                button {
                    r#type: "button",
                    class: "btn ghost sm",
                    style: "margin-left: auto;",
                    onclick: move |_| reg_open.set(!reg_open()),
                    Icon { name: "plus".to_owned(), size: 13 }
                    "Register agent"
                }
            }

            if reg_open() {
                div { class: "jira-list-box", style: "padding: 12px; margin-bottom: var(--s3);",
                    div { class: "tb",
                        input {
                            placeholder: "DESK_ID (e.g. agent15)",
                            value: "{reg_id}",
                            oninput: move |e| reg_id.set(e.value()),
                        }
                        input {
                            placeholder: "Role (e.g. coder, reviewer, planner)",
                            value: "{reg_role}",
                            oninput: move |e| reg_role.set(e.value()),
                        }
                        input {
                            placeholder: "Capabilities (comma-separated, e.g. rust, nix, ui)",
                            value: "{reg_caps}",
                            oninput: move |e| reg_caps.set(e.value()),
                        }
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            disabled: reg_id().trim().is_empty(),
                            onclick: {
                                let tr = transport.clone();
                                let proj = project.clone();
                                move |_| {
                                    let aid = reg_id().trim().to_owned();
                                    if aid.is_empty() {
                                        return;
                                    }
                                    let role = reg_role().trim().to_owned();
                                    let caps: Vec<String> = reg_caps()
                                        .split(',')
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    let tr = tr.clone();
                                    let proj = proj.clone();
                                    spawn(async move {
                                        match tr
                                            .request_json(
                                                "POST",
                                                "/bff/v1/desk/agents/register",
                                                Some(json!({
                                                    "id": aid,
                                                    "role": if role.is_empty() { "worker" } else { &role },
                                                    "capabilities": caps,
                                                    "project_key": if proj.is_empty() { None } else { Some(proj) },
                                                })),
                                            )
                                            .await
                                        {
                                            Ok(_) => {
                                                reg_id.set(String::new());
                                                reg_caps.set(String::new());
                                                reg_open.set(false);
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Registered agent"));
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

            if loading() && all_agents.is_empty() {
                section { class: "set",
                    h3 { "Loading Agents" }
                    div { SkeletonRows { count: 4 } }
                }
            } else if filtered.is_empty() {
                section { class: "set",
                    div {
                        EmptyState {
                            icon: "user".to_owned(),
                            title: "No agents tracked yet".to_owned(),
                            hint: "Run `DESK_ID=agent15 desk agent register` or `DESK_ID=agent15 desk agent mine` from any agent session.".to_owned(),
                        }
                    }
                }
            } else {
                div { class: "desk-agents-grid",
                    for a in filtered {
                        {
                            let aid_sel = a.id.clone();
                            let is_sel = selected_agent_id().as_deref() == Some(a.id.as_str());
                            let st_cls = format!("desk-agent-status {}", a.status);
                            rsx! {
                                div {
                                    class: if is_sel { "desk-agent-card on" } else { "desk-agent-card" },
                                    onclick: move |_| {
                                        if selected_agent_id().as_deref() == Some(aid_sel.as_str()) {
                                            selected_agent_id.set(None);
                                        } else {
                                            selected_agent_id.set(Some(aid_sel.clone()));
                                        }
                                    },
                                    div { class: "desk-agent-card-head",
                                        UserAvatar { name: a.id.clone(), size: 30, active: a.status == "working" }
                                        div { class: "desk-agent-card-meta",
                                            div { style: "display: flex; align-items: center; gap: 6px; flex-wrap: wrap;",
                                                strong { "{a.id}" }
                                                if !a.display_name.trim().is_empty() && a.display_name != a.id {
                                                    span { class: "mute", style: "font-size: var(--site-font-tiny);", "({a.display_name})" }
                                                }
                                                span { class: "chip", "{a.role}" }
                                                Badge { label: a.status.clone(), tone: status_tone(&a.status) }
                                            }
                                            if let Some(ref seen) = a.last_seen_at {
                                                span { class: "mute", style: "font-size: var(--site-font-tiny);",
                                                    "Last seen {seen.get(..19).unwrap_or(seen).replace('T', \" \")}"
                                                }
                                            }
                                        }
                                        span { class: "{st_cls}" }
                                    }

                                    if !a.capabilities.is_empty() {
                                        div { style: "display: flex; flex-wrap: wrap; gap: 4px;",
                                            for cap in &a.capabilities {
                                                span { class: "jira-label-chip", "{cap}" }
                                            }
                                        }
                                    }

                                    if let Some(ref claim) = a.active_claim {
                                        {
                                            let ck = claim.ticket_key.clone();
                                            let ck_rel = claim.ticket_key.clone();
                                            let tr_rel = transport.clone();
                                            let ttl_lbl = format_ttl_remaining(claim.expires_at.as_deref());
                                            rsx! {
                                                div {
                                                    class: "desk-agent-claim-box",
                                                    onclick: move |e| e.stop_propagation(),
                                                    div { style: "display: flex; align-items: center; gap: 6px;",
                                                        IssueTypeIcon { kind: claim.kind.clone(), size: 14 }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            onclick: move |_| on_open.call(ck.clone()),
                                                            strong { "{claim.ticket_key}" }
                                                        }
                                                        span { class: "desk-lease-pill compact", "{ttl_lbl}" }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            style: "margin-left: auto; font-size: var(--site-font-tiny);",
                                                            title: "Force-release this agent's claim lease",
                                                            onclick: move |_| {
                                                                let tr = tr_rel.clone();
                                                                let k = ck_rel.clone();
                                                                spawn(async move {
                                                                    match tr
                                                                        .request_json(
                                                                            "POST",
                                                                            &format!("/bff/v1/desk/tickets/{k}/release"),
                                                                            Some(json!({ "force": true })),
                                                                        )
                                                                        .await
                                                                    {
                                                                        Ok(_) => {
                                                                            on_refresh.call(());
                                                                            on_flash.call(Flash::success(format!("Released lease on {k}")));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "Force release"
                                                        }
                                                    }
                                                    div { style: "font-size: var(--site-font-small); overflow: hidden; text-overflow: ellipsis; white-space: nowrap;",
                                                        "{claim.ticket_title}"
                                                    }
                                                    div { style: "display: flex; gap: 6px; flex-wrap: wrap; align-items: center;",
                                                        if let Some(ref br) = claim.branch {
                                                            span { class: "jira-dev-pill", "{br}" }
                                                        }
                                                        if let Some(ref cg) = claim.conflict_group {
                                                            span { class: "chip", "group:{cg}" }
                                                        }
                                                        for f in claim.target_files.iter().take(2) {
                                                            code { style: "font-size: 11px;", "{f}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "mute", style: "font-size: var(--site-font-tiny);",
                                            "No active ticket lease"
                                        }
                                    }

                                    div { class: "desk-agent-stats",
                                        span { strong { "{a.assigned_open_count}" } " open" }
                                        span { strong { "{a.in_progress_count}" } " active" }
                                        span { strong { "{a.todo_open_count}" } " todos" }
                                        span { strong { "{a.gap_open_count}" } " gaps" }
                                        span { strong { "{a.completed_count}" } " done" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some(det) = agent_detail() {
                section { class: "set", style: "margin-top: var(--s4);",
                    h3 {
                        "Agent Detail — {det.agent.id}"
                        span { class: "note", "{det.agent.role} · {det.agent.status}" }
                        button {
                            r#type: "button",
                            class: "btn ghost sm",
                            style: "margin-left: auto;",
                            onclick: move |_| selected_agent_id.set(None),
                            "Close"
                        }
                    }
                    div {
                        div { class: "jira-sum-grid",
                            div { class: "jira-sum-card",
                                div { class: "jira-sum-card-head",
                                    h3 { "Active Leases ({det.claimed.len()}) & Assigned ({det.assigned.len()})" }
                                    span { class: "mute", "Open work claimed by or assigned to {det.agent.id}" }
                                }
                                if det.assigned.is_empty() && det.claimed.is_empty() {
                                    EmptyState { icon: "check".to_owned(), title: "No open work".to_owned() }
                                } else {
                                    div { class: "jira-list-box",
                                        for t in det.claimed.iter() {
                                            {
                                                let ko = t.key_text.clone();
                                                let k_rel = t.key_text.clone();
                                                let tr_rel = transport.clone();
                                                let ttl_lbl = format_ttl_remaining(t.claim_expires_at.as_deref());
                                                rsx! {
                                                    div {
                                                        class: "jira-backlog-row",
                                                        onclick: move |_| on_open.call(ko.clone()),
                                                        span { class: "desk-lease-pill compact",
                                                            span { class: "desk-lease-dot" }
                                                            "LEASE · {ttl_lbl}"
                                                        }
                                                        IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                        span { class: "jira-row-key", "{t.key_text}" }
                                                        span { class: "jira-row-title", "{t.title}" }
                                                        if let Some(ref br) = t.claim_branch {
                                                            if !br.is_empty() {
                                                                span { class: "jira-dev-pill", "{br}" }
                                                            }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            style: "font-size: var(--site-font-tiny);",
                                                            onclick: move |ev| {
                                                                ev.stop_propagation();
                                                                let tr = tr_rel.clone();
                                                                let k = k_rel.clone();
                                                                spawn(async move {
                                                                    match tr
                                                                        .request_json(
                                                                            "POST",
                                                                            &format!("/bff/v1/desk/tickets/{k}/release"),
                                                                            Some(json!({ "force": true })),
                                                                        )
                                                                        .await
                                                                    {
                                                                        Ok(_) => {
                                                                            on_refresh.call(());
                                                                            on_flash.call(Flash::success(format!("Released lease on {k}")));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "Release"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        for t in det.assigned.iter().filter(|a| !det.claimed.iter().any(|c| c.id == a.id)) {
                                            {
                                                let ko = t.key_text.clone();
                                                rsx! {
                                                    div {
                                                        class: "jira-backlog-row",
                                                        onclick: move |_| on_open.call(ko.clone()),
                                                        IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                        span { class: "jira-row-key", "{t.key_text}" }
                                                        span { class: "jira-row-title", "{t.title}" }
                                                        StatusLozenge { name: t.state_name.clone(), category: t.state_category.clone() }
                                                        PriorityIcon { priority: t.priority.clone(), size: 14 }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "jira-sum-card",
                                div { class: "jira-sum-card-head",
                                    h3 { "Recently Completed ({det.completed_recent.len()})" }
                                    span { class: "mute", "Closed by or assigned to {det.agent.id}" }
                                }
                                if det.completed_recent.is_empty() {
                                    EmptyState { icon: "overview".to_owned(), title: "No completed items yet".to_owned() }
                                } else {
                                    div { class: "jira-list-box",
                                        for t in det.completed_recent.iter().take(10) {
                                            {
                                                let ko = t.key_text.clone();
                                                rsx! {
                                                    div {
                                                        class: "jira-backlog-row",
                                                        onclick: move |_| on_open.call(ko.clone()),
                                                        IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                        span { class: "jira-row-key done", "{t.key_text}" }
                                                        span { class: "jira-row-title", "{t.title}" }
                                                        StatusLozenge { name: t.state_name.clone(), category: t.state_category.clone() }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if !det.recent_activity.is_empty() {
                            div { class: "jira-sum-card", style: "margin-top: var(--s3);",
                                div { class: "jira-sum-card-head",
                                    h3 { "Recent Activity ({det.recent_activity.len()})" }
                                    span { class: "mute", "Latest actions recorded by {det.agent.id}" }
                                }
                                div { class: "jira-list-box",
                                    for ev in det.recent_activity.iter().take(15) {
                                        div { class: "jira-backlog-row",
                                            span { class: "chip", "{ev.action}" }
                                            span { class: "jira-row-title mute", style: "font-family: var(--site-code-font); font-size: var(--site-font-tiny);",
                                                "{ev.detail_json}"
                                            }
                                            span { class: "mute", style: "font-size: var(--site-font-tiny);",
                                                "{ev.created_at.get(..19).unwrap_or(&ev.created_at).replace('T', \" \")}"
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

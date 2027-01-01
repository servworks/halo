//! Deterministic Plans workspace view: Plan header, Tree, Parallel Waves DAG, Checks, Artifacts, and Apply TOML modal.

use crate::{
    protocol::{Attachment, PlanDetailResponse, PlanListItem, TicketSummary},
    web::{
        jira::{
            IssueTypeIcon, PriorityIcon, StatusLozenge, check_status_tone, format_artifact_expiry,
            format_ttl_remaining, is_image_artifact, is_lease_active, is_markdown_artifact,
            is_text_previewable,
        },
        markdown::MarkdownView,
    },
};
use dioxus::prelude::*;
use halo_core::{HaloTransport, format::format_bytes};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, ModalLayer, SkeletonRows},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const ARTIFACT_KINDS: [&str; 7] = [
    "plan_spec",
    "walkthrough",
    "screenshot",
    "log",
    "diff",
    "test_report",
    "attachment",
];

fn starter_plan_toml(project: &str) -> String {
    format!(
        r#"schema_version = 1
project = "{project}"

[plan]
slug = "new-feature"
title = "New Feature Plan"
goal = "Deliver verified feature end-to-end with passing checks."
spec_md = "High-level architecture and constraints."

[[plan.checks]]
id = "tests"
kind = "command"
label = "Workspace tests pass"
command = "cargo test --workspace"
required = true

[[plan.checks]]
id = "walkthrough"
kind = "artifact_present"
artifact_kind = "walkthrough"
label = "Pinned walkthrough uploaded"
required = true

[[milestones]]
id = "m1"
name = "v0.1.0"

[[epics]]
id = "e1"
title = "Core Implementation"
milestone = "m1"

[[tasks]]
id = "t1"
epic = "e1"
title = "Implement foundation"
kind = "task"
priority = "high"
depends_on = []
target_files = ["src/lib.rs"]
acceptance = ["Unit tests pass"]
"#
    )
}

#[derive(Clone, PartialEq)]
struct ArtifactPreview {
    filename: String,
    kind: String,
    content_type: String,
    body: String,
    download_url: String,
}

#[component]
pub fn PlansView(
    transport: BrowserTransport,
    project: String,
    reload_seq: u64,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut plans = use_signal(Vec::<PlanListItem>::new);
    let mut selected_plan_key = use_signal(String::new);
    let mut plan_detail = use_signal(|| Option::<PlanDetailResponse>::None);
    let mut loading_list = use_signal(|| true);
    let mut loading_detail = use_signal(|| false);
    let mut subtab = use_signal(|| "tree".to_owned());
    let mut horizon_filter = use_signal(|| "all".to_owned());
    let mut collapsed_epics = use_signal(BTreeSet::<String>::new);

    // Quick Create Plan modal state
    let mut show_create_plan = use_signal(|| false);
    let mut new_plan_title = use_signal(String::new);
    let mut new_plan_goal = use_signal(String::new);
    let mut new_plan_horizon = use_signal(|| "short_term".to_owned());
    let mut new_plan_assignee = use_signal(String::new);
    let mut new_plan_due = use_signal(String::new);
    let mut create_plan_busy = use_signal(|| false);

    // Artifacts gallery state
    let mut artifact_kind_filter = use_signal(|| "all".to_owned());
    let mut show_expired = use_signal(|| false);
    let mut upload_kind = use_signal(|| "walkthrough".to_owned());
    let mut upload_pinned = use_signal(|| true);
    let mut preview_artifact = use_signal(|| Option::<ArtifactPreview>::None);

    // Add Task to Plan modal state
    let mut show_add_task = use_signal(|| false);
    let mut add_task_title = use_signal(String::new);
    let mut add_task_kind = use_signal(|| "task".to_owned());
    let mut add_task_prio = use_signal(|| "medium".to_owned());
    let mut add_task_epic = use_signal(String::new);
    let mut add_task_deps = use_signal(String::new);
    let mut add_task_assignee = use_signal(String::new);
    let mut add_task_files = use_signal(String::new);
    let mut add_task_group = use_signal(String::new);
    let mut add_task_busy = use_signal(|| false);

    // Apply Plan TOML modal state
    let mut show_apply_modal = use_signal(|| false);
    let mut apply_raw = use_signal(String::new);
    let mut apply_for_project = use_signal(String::new);
    let mut apply_allow_overlap = use_signal(|| false);
    let mut apply_busy = use_signal(|| false);
    let mut validate_result = use_signal(|| Option::<Value>::None);

    // Fetch project plans list on project or reload_seq change.
    let tr_list = transport.clone();
    let proj_list = project.clone();
    use_effect(use_reactive(
        (&proj_list, &reload_seq),
        move |(proj, _seq)| {
            let tr = tr_list.clone();
            spawn(async move {
                if proj.is_empty() {
                    plans.set(Vec::new());
                    selected_plan_key.set(String::new());
                    plan_detail.set(None);
                    loading_list.set(false);
                    return;
                }
                if plans.peek().is_empty() {
                    loading_list.set(true);
                }
                match tr
                    .request_json("GET", &format!("/bff/v1/desk/projects/{proj}/plans"), None)
                    .await
                {
                    Ok(v) => {
                        if let Ok(list) = serde_json::from_value::<Vec<PlanListItem>>(v) {
                            let cur = selected_plan_key.peek().clone();
                            let still_exists =
                                !cur.is_empty() && list.iter().any(|p| p.plan.key_text == cur);
                            if !still_exists {
                                let next = list
                                    .first()
                                    .map(|p| p.plan.key_text.clone())
                                    .unwrap_or_default();
                                selected_plan_key.set(next);
                            }
                            plans.set(list);
                        }
                        loading_list.set(false);
                    }
                    Err(e) => {
                        loading_list.set(false);
                        on_flash.call(Flash::error(format!("Failed to load plans: {}", e.message)));
                    }
                }
            });
        },
    ));

    // Fetch selected plan detail when selection or reload_seq changes.
    let tr_det = transport.clone();
    let sel_key = selected_plan_key();
    use_effect(use_reactive(
        (&sel_key, &reload_seq),
        move |(pkey, _seq)| {
            let tr = tr_det.clone();
            spawn(async move {
                if pkey.is_empty() {
                    plan_detail.set(None);
                    loading_detail.set(false);
                    return;
                }
                if plan_detail
                    .peek()
                    .as_ref()
                    .is_none_or(|d| d.plan.key_text != pkey)
                {
                    loading_detail.set(true);
                }
                match tr
                    .request_json("GET", &format!("/bff/v1/desk/plans/{pkey}"), None)
                    .await
                {
                    Ok(v) => {
                        if let Ok(det) = serde_json::from_value::<PlanDetailResponse>(v) {
                            plan_detail.set(Some(det));
                        }
                        loading_detail.set(false);
                    }
                    Err(e) => {
                        loading_detail.set(false);
                        on_flash.call(Flash::error(format!(
                            "Failed to load plan {pkey}: {}",
                            e.message
                        )));
                    }
                }
            });
        },
    ));

    let open_apply_modal = {
        let proj = project.clone();
        move |_| {
            if apply_raw.peek().trim().is_empty() || *apply_for_project.peek() != proj {
                apply_raw.set(starter_plan_toml(&proj));
                apply_for_project.set(proj.clone());
            }
            validate_result.set(None);
            show_apply_modal.set(true);
        }
    };

    let visible_plans: Vec<PlanListItem> = plans()
        .into_iter()
        .filter(|item| {
            let hf = horizon_filter();
            hf == "all" || item.plan.plan_horizon == hf
        })
        .collect();

    use_effect(move || {
        let hf = horizon_filter();
        let all = plans();
        let cur = selected_plan_key.peek().clone();
        let matching: Vec<&PlanListItem> = all
            .iter()
            .filter(|item| hf == "all" || item.plan.plan_horizon == hf)
            .collect();
        let cur_in_matching = !cur.is_empty() && matching.iter().any(|p| p.plan.key_text == cur);
        if !cur_in_matching {
            let next = matching
                .first()
                .map(|p| p.plan.key_text.clone())
                .unwrap_or_default();
            if cur != next {
                selected_plan_key.set(next);
            }
        }
    });

    rsx! {
        div { class: "desk-plans-wrap",
            div { class: "tb", style: "margin-bottom: 4px;",
                div { class: "seg",
                    for (hid, hlbl) in [
                        ("all", "All plans"),
                        ("short_term", "Short-term"),
                        ("long_term", "Long-term"),
                        ("milestone", "Milestone"),
                        ("sprint", "Sprint"),
                    ] {
                        button {
                            r#type: "button",
                            class: if horizon_filter() == hid { "on" } else { "" },
                            onclick: move |_| horizon_filter.set(hid.to_owned()),
                            "{hlbl}"
                        }
                    }
                }
                div { style: "margin-left: auto; display: inline-flex; gap: 6px;",
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: move |_| show_create_plan.set(true),
                        Icon { name: "plus".to_owned(), size: 13 }
                        "New Plan"
                    }
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: open_apply_modal.clone(),
                        Icon { name: "plus".to_owned(), size: 13 }
                        "Apply Plan TOML"
                    }
                }
            }

            if loading_list() && plans().is_empty() {
                section { class: "set",
                    h3 { "Loading Plans" }
                    div { SkeletonRows { count: 5 } }
                }
            } else if visible_plans.is_empty() {
                section { class: "set",
                    div {
                        EmptyState {
                            icon: "milestone".to_owned(),
                            title: "No plans match this horizon yet".to_owned(),
                            hint: "Create a short-term or long-term plan directly, or apply a deterministic plan.toml.".to_owned(),
                        }
                        div { style: "display: flex; justify-content: center; gap: 8px; margin-top: var(--s3);",
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                onclick: move |_| show_create_plan.set(true),
                                Icon { name: "plus".to_owned(), size: 13 }
                                "New Plan"
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: open_apply_modal.clone(),
                                Icon { name: "plus".to_owned(), size: 13 }
                                "Apply Plan TOML"
                            }
                        }
                    }
                }
            } else {
                // Plan Selector & Header Band
                if let Some(detail) = plan_detail() {
                    {
                        let p = &detail.plan;
                        let m = &detail.metrics;
                        let pct = (m.done_tasks * 100)
                            .checked_div(m.total_tasks)
                            .unwrap_or(0);
                        let pkey_open = p.key_text.clone();
                        let active_leases: Vec<TicketSummary> = detail
                            .tasks
                            .iter()
                            .filter(|t| is_lease_active(t.claim_expires_at.as_deref()))
                            .cloned()
                            .collect();

                        // Lookup tables for tree, waves, checks, and artifacts.
                        let mut ticket_key_by_id: BTreeMap<String, String> = BTreeMap::new();
                        ticket_key_by_id.insert(p.id.clone(), p.key_text.clone());
                        for ep in &detail.epics {
                            ticket_key_by_id.insert(ep.id.clone(), ep.key_text.clone());
                        }
                        for tk in &detail.tasks {
                            ticket_key_by_id.insert(tk.id.clone(), tk.key_text.clone());
                        }
                        let milestone_by_id: BTreeMap<String, String> = detail
                            .milestones
                            .iter()
                            .map(|ms| {
                                let lbl = match ms.target_date.as_deref() {
                                    Some(td) if !td.is_empty() => format!("{} ({td})", ms.name),
                                    _ => ms.name.clone(),
                                };
                                (ms.id.clone(), lbl)
                            })
                            .collect();
                        let mut blockers_by_task_id: BTreeMap<String, Vec<(String, bool)>> =
                            BTreeMap::new();
                        for edge in &detail.links {
                            if edge.kind == "blocks" {
                                let resolved = matches!(
                                    edge.source_category.as_str(),
                                    "completed" | "canceled"
                                );
                                blockers_by_task_id
                                    .entry(edge.target_id.clone())
                                    .or_default()
                                    .push((edge.source_key.clone(), resolved));
                            }
                        }
                        let mut checks_by_ticket_id: BTreeMap<String, (usize, usize, usize)> =
                            BTreeMap::new();
                        for c in &detail.checks {
                            let entry = checks_by_ticket_id.entry(c.ticket_id.clone()).or_default();
                            entry.0 += 1;
                            if c.status == "pass" {
                                entry.1 += 1;
                            } else if c.status == "fail" {
                                entry.2 += 1;
                            }
                        }
                        let mut artifacts_by_ticket_id: BTreeMap<String, usize> = BTreeMap::new();
                        for a in &detail.artifacts {
                            if a.state != "deleted" {
                                *artifacts_by_ticket_id.entry(a.ticket_id.clone()).or_default() += 1;
                            }
                        }

                        let filtered_artifacts: Vec<Attachment> = detail
                            .artifacts
                            .iter()
                            .filter(|a| {
                                if !show_expired() && a.state == "expired" {
                                    return false;
                                }
                                if artifact_kind_filter() != "all"
                                    && a.kind != artifact_kind_filter()
                                {
                                    return false;
                                }
                                true
                            })
                            .cloned()
                            .collect();

                        rsx! {
                            div { class: "desk-plans-header",
                                div { class: "desk-plans-head-top",
                                    div { class: "desk-plans-head-left",
                                        IssueTypeIcon { kind: "plan".to_owned(), size: 20 }
                                        if visible_plans.len() > 1 {
                                            select {
                                                class: "jira-filter-sel desk-plans-select",
                                                aria_label: "Select plan",
                                                value: "{selected_plan_key}",
                                                onchange: move |e| selected_plan_key.set(e.value()),
                                                for item in visible_plans.iter() {
                                                    option {
                                                        value: "{item.plan.key_text}",
                                                        selected: item.plan.key_text == selected_plan_key(),
                                                        "{item.plan.key_text} [{item.plan.plan_horizon}] — {item.plan.title} ({item.metrics.done_tasks}/{item.metrics.total_tasks})"
                                                    }
                                                }
                                            }
                                        } else {
                                            strong { class: "desk-plans-title", "{p.title}" }
                                        }
                                        span {
                                            class: format!("desk-horizon-badge {}", p.plan_horizon),
                                            if p.plan_horizon == "long_term" { "Long-term" } else if p.plan_horizon == "milestone" { "Milestone" } else if p.plan_horizon == "sprint" { "Sprint" } else { "Short-term" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "jira-link-btn",
                                            onclick: move |_| on_open.call(pkey_open.clone()),
                                            "{p.key_text}"
                                        }
                                        StatusLozenge {
                                            name: p.state_name.clone(),
                                            category: p.state_category.clone(),
                                        }
                                        for ms in &detail.milestones {
                                            span { class: "desk-ms-chip",
                                                Icon { name: "milestone".to_owned(), size: 12 }
                                                "{ms.name}"
                                                if let Some(ref td) = ms.target_date {
                                                    if !td.is_empty() {
                                                        span { class: "mute", "· {td}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    div { class: "desk-plans-head-actions",
                                        button {
                                            r#type: "button",
                                            class: "btn ghost sm",
                                            onclick: move |_| show_add_task.set(true),
                                            Icon { name: "plus".to_owned(), size: 13 }
                                            "Add Task"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn primary sm",
                                            onclick: open_apply_modal.clone(),
                                            Icon { name: "plus".to_owned(), size: 13 }
                                            "Apply Plan TOML"
                                        }
                                    }
                                }

                                // Goal Statement + Rollup Bar
                                div { class: "desk-plans-goal",
                                    div { class: "desk-plans-goal-text",
                                        span { class: "desk-plans-goal-lbl", "GOAL" }
                                        span {
                                            "{p.goal_text.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(\"No goal statement recorded.\")}"
                                        }
                                    }
                                    div { class: "desk-plans-progress",
                                        div { class: "meter", style: "flex: 1;",
                                            i { style: "width: {pct}%;" }
                                        }
                                        span { class: "desk-plans-pct", "{m.done_tasks}/{m.total_tasks} tasks ({pct}%)" }
                                    }
                                }

                                // Metric Pills & Goal Checks
                                div { class: "desk-plans-meta-row",
                                    div { class: "desk-plans-metrics",
                                        span { class: "desk-metric-pill",
                                            "Waves "
                                            strong { "{m.waves_count}" }
                                            if m.max_parallelism > 1 {
                                                span { class: "mute", " (max {m.max_parallelism}x)" }
                                            }
                                        }
                                        span { class: if m.ready_tasks > 0 { "desk-metric-pill ok" } else { "desk-metric-pill" },
                                            "Ready "
                                            strong { "{m.ready_tasks}" }
                                        }
                                        span { class: if m.blocked_tasks > 0 { "desk-metric-pill bad" } else { "desk-metric-pill" },
                                            "Blocked "
                                            strong { "{m.blocked_tasks}" }
                                        }
                                        span { class: if m.active_claims > 0 { "desk-metric-pill accent" } else { "desk-metric-pill" },
                                            "Active Agents "
                                            strong { "{m.active_claims}" }
                                        }
                                        span {
                                            class: if m.checks_failed > 0 {
                                                "desk-metric-pill bad"
                                            } else if m.checks_total > 0 && m.checks_passed == m.checks_total {
                                                "desk-metric-pill ok"
                                            } else {
                                                "desk-metric-pill"
                                            },
                                            "Checks "
                                            strong { "{m.checks_passed}/{m.checks_total}" }
                                        }
                                        span { class: "desk-metric-pill",
                                            "Artifacts "
                                            strong { "{m.artifacts_count}" }
                                        }
                                    }

                                    if !detail.goal_checks.is_empty() {
                                        div { class: "desk-goal-checks",
                                            for gc in &detail.goal_checks {
                                                {
                                                    let cls = match gc.status.as_str() {
                                                        "pass" => "desk-check-pill ok",
                                                        "fail" => "desk-check-pill bad",
                                                        "running" => "desk-check-pill warn",
                                                        _ => "desk-check-pill",
                                                    };
                                                    rsx! {
                                                        span {
                                                            class: "{cls}",
                                                            title: "{gc.kind}: {gc.status}",
                                                            if gc.status == "pass" {
                                                                Icon { name: "check".to_owned(), size: 11 }
                                                            } else if gc.status == "fail" {
                                                                Icon { name: "x".to_owned(), size: 11 }
                                                            }
                                                            "{gc.label}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // 4 Dense Sub-Tabs
                            div { class: "tabs desk-plans-tabs",
                                button {
                                    r#type: "button",
                                    class: if subtab() == "tree" { "on" } else { "" },
                                    onclick: move |_| subtab.set("tree".into()),
                                    Icon { name: "attrs".to_owned(), size: 14 }
                                    "Tree"
                                    span { class: "count", "{m.total_tasks}" }
                                }
                                button {
                                    r#type: "button",
                                    class: if subtab() == "waves" { "on" } else { "" },
                                    onclick: move |_| subtab.set("waves".into()),
                                    Icon { name: "kanban".to_owned(), size: 14 }
                                    "Parallel Waves"
                                    span { class: "count", "{m.waves_count}" }
                                }
                                button {
                                    r#type: "button",
                                    class: if subtab() == "checks" { "on" } else { "" },
                                    onclick: move |_| subtab.set("checks".into()),
                                    Icon { name: "check".to_owned(), size: 14 }
                                    "Checks & Verification"
                                    span {
                                        class: if m.checks_failed > 0 { "count fail" } else { "count" },
                                        "{m.checks_passed}/{m.checks_total}"
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: if subtab() == "artifacts" { "on" } else { "" },
                                    onclick: move |_| subtab.set("artifacts".into()),
                                    Icon { name: "file-text".to_owned(), size: 14 }
                                    "Artifacts"
                                    span { class: "count", "{m.artifacts_count}" }
                                }
                            }

                            // ================================================================
                            // Sub-tab 1: Hierarchy Tree (Plan -> Milestone -> Epic -> Task)
                            // ================================================================
                            if subtab() == "tree" {
                                {
                                    let epic_ids: BTreeSet<String> =
                                        detail.epics.iter().map(|e| e.id.clone()).collect();
                                    let ungrouped_tasks: Vec<TicketSummary> = detail
                                        .tasks
                                        .iter()
                                        .filter(|t| {
                                            t.parent_id
                                                .as_ref()
                                                .is_none_or(|pid| !epic_ids.contains(pid))
                                        })
                                        .cloned()
                                        .collect();

                                    rsx! {
                                        div { class: "desk-plans-tree",
                                            for ep in &detail.epics {
                                                {
                                                    let eid = ep.id.clone();
                                                    let eid_toggle = ep.id.clone();
                                                    let ek_open = ep.key_text.clone();
                                                    let is_collapsed = collapsed_epics().contains(&eid);
                                                    let ep_tasks: Vec<TicketSummary> = detail
                                                        .tasks
                                                        .iter()
                                                        .filter(|t| t.parent_id.as_deref() == Some(eid.as_str()))
                                                        .cloned()
                                                        .collect();
                                                    let ep_done = ep_tasks
                                                        .iter()
                                                        .filter(|t| t.state_category == "completed")
                                                        .count();
                                                    let ep_total = ep_tasks.len();
                                                    let ep_pct = (ep_done * 100)
                                                        .checked_div(ep_total)
                                                        .unwrap_or(0);
                                                    let ms_lbl = ep
                                                        .milestone_id
                                                        .as_ref()
                                                        .and_then(|mid| milestone_by_id.get(mid))
                                                        .cloned();

                                                    rsx! {
                                                        div { class: "desk-tree-epic",
                                                            div { class: "desk-tree-epic-head",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "iconbtn desk-tree-chev",
                                                                    title: if is_collapsed { "Expand epic" } else { "Collapse epic" },
                                                                    onclick: move |_| {
                                                                        let mut next = collapsed_epics();
                                                                        if next.contains(&eid_toggle) {
                                                                            next.remove(&eid_toggle);
                                                                        } else {
                                                                            next.insert(eid_toggle.clone());
                                                                        }
                                                                        collapsed_epics.set(next);
                                                                    },
                                                                    Icon {
                                                                        name: if is_collapsed { "chevron-right".to_owned() } else { "chevron-down".to_owned() },
                                                                        size: 14,
                                                                    }
                                                                }
                                                                IssueTypeIcon { kind: "epic".to_owned(), size: 16 }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "jira-link-btn desk-tree-key",
                                                                    onclick: move |_| on_open.call(ek_open.clone()),
                                                                    "{ep.key_text}"
                                                                }
                                                                strong { class: "desk-tree-epic-title", "{ep.title}" }
                                                                if let Some(ml) = ms_lbl {
                                                                    span { class: "desk-ms-chip",
                                                                        Icon { name: "milestone".to_owned(), size: 11 }
                                                                        "{ml}"
                                                                    }
                                                                }
                                                                div { class: "desk-tree-epic-prog",
                                                                    div { class: "meter", style: "width: 84px;",
                                                                        i { style: "width: {ep_pct}%;" }
                                                                    }
                                                                    span { class: "mute", "{ep_done}/{ep_total}" }
                                                                }
                                                            }
                                                            if !is_collapsed {
                                                                div { class: "desk-tree-tasks",
                                                                    if ep_tasks.is_empty() {
                                                                        div { class: "desk-tree-empty mute", "No tasks in this epic." }
                                                                    } else {
                                                                        for tk in ep_tasks {
                                                                            {
                                                                                let blockers = blockers_by_task_id
                                                                                    .get(&tk.id)
                                                                                    .cloned()
                                                                                    .unwrap_or_default();
                                                                                let chk_stat = checks_by_ticket_id
                                                                                    .get(&tk.id)
                                                                                    .copied()
                                                                                    .unwrap_or((0, 0, 0));
                                                                                let att_cnt = artifacts_by_ticket_id
                                                                                    .get(&tk.id)
                                                                                    .copied()
                                                                                    .unwrap_or(0);
                                                                                rsx! {
                                                                                    PlanTreeTaskRow {
                                                                                        task: tk,
                                                                                        blockers,
                                                                                        checks_stat: chk_stat,
                                                                                        artifact_count: att_cnt,
                                                                                        on_open,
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

                                            if !ungrouped_tasks.is_empty() {
                                                div { class: "desk-tree-epic",
                                                    div { class: "desk-tree-epic-head",
                                                        Icon { name: "attrs".to_owned(), size: 15 }
                                                        strong { class: "desk-tree-epic-title", "Direct Plan Tasks" }
                                                        span { class: "jira-col-count", "{ungrouped_tasks.len()}" }
                                                    }
                                                    div { class: "desk-tree-tasks",
                                                        for tk in ungrouped_tasks {
                                                            {
                                                                let blockers = blockers_by_task_id
                                                                    .get(&tk.id)
                                                                    .cloned()
                                                                    .unwrap_or_default();
                                                                let chk_stat = checks_by_ticket_id
                                                                    .get(&tk.id)
                                                                    .copied()
                                                                    .unwrap_or((0, 0, 0));
                                                                let att_cnt = artifacts_by_ticket_id
                                                                    .get(&tk.id)
                                                                    .copied()
                                                                    .unwrap_or(0);
                                                                rsx! {
                                                                    PlanTreeTaskRow {
                                                                        task: tk,
                                                                        blockers,
                                                                        checks_stat: chk_stat,
                                                                        artifact_count: att_cnt,
                                                                        on_open,
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }

                                            if detail.epics.is_empty() && detail.tasks.is_empty() {
                                                section { class: "set",
                                                    div {
                                                        EmptyState {
                                                            icon: "attrs".to_owned(),
                                                            title: "Plan has no epics or tasks".to_owned(),
                                                            hint: "Re-apply the plan TOML with epics and tasks.".to_owned(),
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            // ================================================================
                            // Sub-tab 2: Parallel Waves (DAG)
                            // ================================================================
                            else if subtab() == "waves" {
                                div { class: "desk-waves-section",
                                    // Active Agent Leases Strip
                                    if !active_leases.is_empty() {
                                        div { class: "desk-leases-strip",
                                            div { class: "desk-leases-strip-head",
                                                span { class: "desk-lease-dot" }
                                                strong { "Active Agent Leases ({active_leases.len()})" }
                                            }
                                            div { class: "desk-leases-list",
                                                for lt in active_leases {
                                                    {
                                                        let lk_open = lt.key_text.clone();
                                                        let lk_rel = lt.key_text.clone();
                                                        let tr_rel = transport.clone();
                                                        let actor = lt
                                                            .claim_agent_id
                                                            .as_deref()
                                                            .filter(|s| !s.trim().is_empty())
                                                            .or(lt.claimed_by.as_deref())
                                                            .unwrap_or("agent")
                                                            .to_owned();
                                                        let ttl = format_ttl_remaining(
                                                            lt.claim_expires_at.as_deref(),
                                                        );
                                                        rsx! {
                                                            div { class: "desk-lease-chip-row",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "jira-link-btn",
                                                                    onclick: move |_| on_open.call(lk_open.clone()),
                                                                    "{lt.key_text}"
                                                                }
                                                                span { class: "desk-lease-pill",
                                                                    "{actor}"
                                                                    if let Some(ref br) = lt.claim_branch {
                                                                        if !br.is_empty() {
                                                                            span { class: "mute", "@{br}" }
                                                                        }
                                                                    }
                                                                }
                                                                span { class: "mute", "{ttl}" }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "btn ghost sm",
                                                                    onclick: move |_| {
                                                                        let tr = tr_rel.clone();
                                                                        let k = lk_rel.clone();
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
                                                                    "Force Release"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if detail.waves.is_empty() {
                                        section { class: "set",
                                            div {
                                                EmptyState {
                                                    icon: "kanban".to_owned(),
                                                    title: "No waves computed".to_owned(),
                                                    hint: "Tasks materialized from a plan TOML appear grouped into parallel waves.".to_owned(),
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "desk-wave-cols",
                                            for wave in &detail.waves {
                                                div { class: "desk-wave-col",
                                                    div { class: "desk-wave-col-head",
                                                        div { class: "desk-wave-col-title",
                                                            span { class: "desk-wave-badge", "W{wave.wave}" }
                                                            strong { "Wave {wave.wave}" }
                                                        }
                                                        div { class: "desk-wave-col-meta",
                                                            span { class: "jira-col-count", "{wave.done}/{wave.total}" }
                                                            if wave.running > 0 {
                                                                span { class: "desk-lease-pill compact",
                                                                    span { class: "desk-lease-dot" }
                                                                    "{wave.running} active"
                                                                }
                                                            }
                                                        }
                                                    }
                                                    div { class: "desk-wave-cards",
                                                        for item in &wave.items {
                                                            {
                                                                let tk = &item.ticket;
                                                                let tk_open = tk.key_text.clone();
                                                                let tk_act = tk.key_text.clone();
                                                                let is_done = tk.state_category == "completed";
                                                                let claimed = item.is_claimed
                                                                    || is_lease_active(tk.claim_expires_at.as_deref());
                                                                let card_cls = if is_done {
                                                                    "desk-wave-card is-done"
                                                                } else if claimed {
                                                                    "desk-wave-card is-claimed"
                                                                } else if item.is_blocked {
                                                                    "desk-wave-card is-blocked"
                                                                } else if item.is_ready {
                                                                    "desk-wave-card is-ready"
                                                                } else {
                                                                    "desk-wave-card"
                                                                };
                                                                let dep_edges = blockers_by_task_id
                                                                    .get(&tk.id)
                                                                    .cloned()
                                                                    .unwrap_or_default();
                                                                let actor = tk
                                                                    .claim_agent_id
                                                                    .as_deref()
                                                                    .filter(|s| !s.trim().is_empty())
                                                                    .or(tk.claimed_by.as_deref())
                                                                    .unwrap_or("agent")
                                                                    .to_owned();
                                                                let ttl = format_ttl_remaining(
                                                                    tk.claim_expires_at.as_deref(),
                                                                );
                                                                let tr_act = transport.clone();

                                                                rsx! {
                                                                    div {
                                                                        class: "{card_cls}",
                                                                        onclick: move |_| on_open.call(tk_open.clone()),
                                                                        div { class: "desk-wave-card-top",
                                                                            IssueTypeIcon { kind: tk.kind.clone(), size: 15 }
                                                                            span {
                                                                                class: if is_done { "jira-card-key done" } else { "jira-card-key" },
                                                                                "{tk.key_text}"
                                                                            }
                                                                            PriorityIcon { priority: tk.priority.clone(), size: 14 }
                                                                            span { style: "margin-left: auto;",
                                                                                StatusLozenge {
                                                                                    name: tk.state_name.clone(),
                                                                                    category: tk.state_category.clone(),
                                                                                }
                                                                            }
                                                                        }
                                                                        div { class: "desk-wave-card-title", "{tk.title}" }
                                                                        if let Some(ref asg) = tk.assignee {
                                                                            if !asg.trim().is_empty() {
                                                                                div { class: "mute", style: "font-size: var(--site-font-tiny); margin-bottom: 4px;",
                                                                                    "@{asg}"
                                                                                }
                                                                            }
                                                                        }

                                                                        if !dep_edges.is_empty() {
                                                                            div { class: "desk-wave-deps",
                                                                                for (bk, resolved) in dep_edges {
                                                                                    {
                                                                                        let bk_click = bk.clone();
                                                                                        rsx! {
                                                                                            button {
                                                                                                r#type: "button",
                                                                                                class: if resolved { "desk-dep-chip done" } else { "desk-dep-chip" },
                                                                                                onclick: move |ev| {
                                                                                                    ev.stop_propagation();
                                                                                                    on_open.call(bk_click.clone());
                                                                                                },
                                                                                                "← {bk}"
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }

                                                                        div {
                                                                            class: "desk-wave-card-foot",
                                                                            onclick: move |ev| ev.stop_propagation(),
                                                                            if claimed {
                                                                                span { class: "desk-lease-pill",
                                                                                    span { class: "desk-lease-dot" }
                                                                                    "{actor}"
                                                                                    if let Some(ref br) = tk.claim_branch {
                                                                                        if !br.is_empty() {
                                                                                            span { class: "mute", "@{br}" }
                                                                                        }
                                                                                    }
                                                                                    span { class: "mute", "· {ttl}" }
                                                                                }
                                                                                button {
                                                                                    r#type: "button",
                                                                                    class: "btn ghost sm",
                                                                                    onclick: move |_| {
                                                                                        let tr = tr_act.clone();
                                                                                        let k = tk_act.clone();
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
                                                                                                    on_flash.call(Flash::success(format!("Released {k}")));
                                                                                                }
                                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                            }
                                                                                        });
                                                                                    },
                                                                                    "Release"
                                                                                }
                                                                            } else if item.is_blocked {
                                                                                Badge { label: "Blocked".to_owned(), tone: StatusTone::Fail }
                                                                            } else if item.is_ready {
                                                                                Badge { label: "Ready".to_owned(), tone: StatusTone::Ok }
                                                                                button {
                                                                                    r#type: "button",
                                                                                    class: "btn ghost sm",
                                                                                    onclick: move |_| {
                                                                                        let tr = tr_act.clone();
                                                                                        let k = tk_act.clone();
                                                                                        spawn(async move {
                                                                                            match tr
                                                                                                .request_json(
                                                                                                    "POST",
                                                                                                    &format!("/bff/v1/desk/tickets/{k}/claim"),
                                                                                                    Some(json!({ "ttl_seconds": 1800 })),
                                                                                                )
                                                                                                .await
                                                                                            {
                                                                                                Ok(_) => {
                                                                                                    on_refresh.call(());
                                                                                                    on_flash.call(Flash::success(format!("Claimed {k}")));
                                                                                                }
                                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                            }
                                                                                        });
                                                                                    },
                                                                                    "Claim"
                                                                                }
                                                                            } else if is_done {
                                                                                Badge { label: "Done".to_owned(), tone: StatusTone::Ok }
                                                                            } else {
                                                                                span { class: "mute", "{tk.state_name}" }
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
                            // ================================================================
                            // Sub-tab 3: Checks & Verification Matrix
                            // ================================================================
                            else if subtab() == "checks" {
                                div { class: "jira-list-box",
                                    if detail.checks.is_empty() {
                                        div { style: "padding: var(--s5);",
                                            EmptyState {
                                                icon: "check".to_owned(),
                                                title: "No verification checks defined".to_owned(),
                                                hint: "Add [[plan.checks]] or [[tasks.checks]] to your plan TOML.".to_owned(),
                                            }
                                        }
                                    } else {
                                        div { style: "overflow-x: auto;",
                                            table { class: "record-table jira-table",
                                                thead {
                                                    tr {
                                                        th { style: "width: 96px;", "Ticket" }
                                                        th { "Check" }
                                                        th { style: "width: 120px;", "Kind" }
                                                        th { style: "width: 82px;", "Gate" }
                                                        th { style: "width: 94px;", "Status" }
                                                        th { "Last Actor / Summary" }
                                                        th { style: "width: 170px; text-align: right;", "Actions" }
                                                    }
                                                }
                                                tbody {
                                                    for chk in &detail.checks {
                                                        {
                                                            let tk_open = chk.ticket_key.clone();
                                                            let tk_pass = chk.ticket_key.clone();
                                                            let tk_fail = chk.ticket_key.clone();
                                                            let cid_pass = chk.id.clone();
                                                            let cid_fail = chk.id.clone();
                                                            let tr_pass = transport.clone();
                                                            let tr_fail = transport.clone();
                                                            let tone = check_status_tone(&chk.status);
                                                            let art_url = chk
                                                                .last_artifact_id
                                                                .as_ref()
                                                                .map(|aid| format!("/bff/v1/desk/artifacts/{aid}/download"));

                                                            rsx! {
                                                                tr {
                                                                    td { "data-label": "Ticket",
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "jira-link-btn",
                                                                            onclick: move |_| on_open.call(tk_open.clone()),
                                                                            "{chk.ticket_key}"
                                                                        }
                                                                    }
                                                                    td { "data-label": "Check",
                                                                        div { class: "desk-check-cell",
                                                                            strong { "{chk.label}" }
                                                                            code { class: "mute", "{chk.check_key}" }
                                                                        }
                                                                    }
                                                                    td { "data-label": "Kind",
                                                                        span { class: "chip", "{chk.kind}" }
                                                                    }
                                                                    td { "data-label": "Gate",
                                                                        if chk.required {
                                                                            Badge { label: "Required".to_owned(), tone: StatusTone::Warn }
                                                                        } else {
                                                                            span { class: "mute", "Optional" }
                                                                        }
                                                                    }
                                                                    td { "data-label": "Status",
                                                                        Badge { label: chk.status.clone(), tone }
                                                                    }
                                                                    td { "data-label": "Summary",
                                                                        div { class: "desk-check-summary",
                                                                            if let Some(ref actor) = chk.last_actor {
                                                                                strong { "{actor}" }
                                                                            }
                                                                            if let Some(ref sum) = chk.last_output_summary {
                                                                                span { class: "mute", "{sum}" }
                                                                            } else if chk.last_actor.is_none() {
                                                                                span { class: "mute", "Not reported yet" }
                                                                            }
                                                                        }
                                                                    }
                                                                    td { "data-label": "Actions", style: "text-align: right;",
                                                                        div { class: "desk-check-actions",
                                                                            if let Some(u) = art_url {
                                                                                a {
                                                                                    class: "btn ghost sm",
                                                                                    href: "{u}",
                                                                                    target: "_blank",
                                                                                    "Artifact"
                                                                                }
                                                                            }
                                                                            button {
                                                                                r#type: "button",
                                                                                class: "btn ghost sm",
                                                                                onclick: move |_| {
                                                                                    let tr = tr_pass.clone();
                                                                                    let k = tk_pass.clone();
                                                                                    let cid = cid_pass.clone();
                                                                                    spawn(async move {
                                                                                        match tr
                                                                                            .request_json(
                                                                                                "POST",
                                                                                                &format!("/bff/v1/desk/tickets/{k}/checks/{cid}/report"),
                                                                                                Some(json!({ "status": "pass", "summary": "Marked pass via web UI" })),
                                                                                            )
                                                                                            .await
                                                                                        {
                                                                                            Ok(_) => {
                                                                                                on_refresh.call(());
                                                                                                on_flash.call(Flash::success("Check marked pass"));
                                                                                            }
                                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                        }
                                                                                    });
                                                                                },
                                                                                "Pass"
                                                                            }
                                                                            button {
                                                                                r#type: "button",
                                                                                class: "btn danger sm",
                                                                                onclick: move |_| {
                                                                                    let tr = tr_fail.clone();
                                                                                    let k = tk_fail.clone();
                                                                                    let cid = cid_fail.clone();
                                                                                    spawn(async move {
                                                                                        match tr
                                                                                            .request_json(
                                                                                                "POST",
                                                                                                &format!("/bff/v1/desk/tickets/{k}/checks/{cid}/report"),
                                                                                                Some(json!({ "status": "fail", "summary": "Marked fail via web UI" })),
                                                                                            )
                                                                                            .await
                                                                                        {
                                                                                            Ok(_) => {
                                                                                                on_refresh.call(());
                                                                                                on_flash.call(Flash::warn("Check marked fail"));
                                                                                            }
                                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                        }
                                                                                    });
                                                                                },
                                                                                "Fail"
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
                            // ================================================================
                            // Sub-tab 4: Artifacts Gallery
                            // ================================================================
                            else {
                                div { class: "desk-artifacts-section",
                                    div { class: "desk-artifacts-bar",
                                        div { class: "desk-artifacts-filters",
                                            button {
                                                r#type: "button",
                                                class: if artifact_kind_filter() == "all" { "jira-qfilter on" } else { "jira-qfilter" },
                                                onclick: move |_| artifact_kind_filter.set("all".into()),
                                                "All"
                                            }
                                            for k in ARTIFACT_KINDS {
                                                button {
                                                    r#type: "button",
                                                    class: if artifact_kind_filter() == k { "jira-qfilter on" } else { "jira-qfilter" },
                                                    onclick: move |_| artifact_kind_filter.set(k.to_owned()),
                                                    "{k}"
                                                }
                                            }
                                            label { class: "jira-check-inline", style: "margin-left: 6px;",
                                                input {
                                                    r#type: "checkbox",
                                                    checked: show_expired(),
                                                    onchange: move |e| show_expired.set(e.checked()),
                                                }
                                                span { "Show expired" }
                                            }
                                        }

                                        // Direct Plan Artifact Upload
                                        div { class: "desk-artifact-upload-inline",
                                            select {
                                                class: "jira-filter-sel",
                                                aria_label: "Upload artifact kind",
                                                value: "{upload_kind}",
                                                onchange: move |e| {
                                                    let k = e.value();
                                                    upload_pinned.set(matches!(k.as_str(), "plan_spec" | "walkthrough"));
                                                    upload_kind.set(k);
                                                },
                                                for k in ARTIFACT_KINDS {
                                                    option { value: "{k}", "{k}" }
                                                }
                                            }
                                            label { class: "jira-check-inline",
                                                input {
                                                    r#type: "checkbox",
                                                    checked: upload_pinned(),
                                                    onchange: move |e| upload_pinned.set(e.checked()),
                                                }
                                                span { "Pin" }
                                            }
                                            label { class: "btn ghost sm desk-file-btn",
                                                Icon { name: "upload".to_owned(), size: 13 }
                                                "Upload"
                                                input {
                                                    r#type: "file",
                                                    style: "display: none;",
                                                    onchange: {
                                                        let tr = transport.clone();
                                                        let pk = p.key_text.clone();
                                                        move |ev| {
                                                            let tr = tr.clone();
                                                            let pk = pk.clone();
                                                            let kind = upload_kind();
                                                            let pin_str = if upload_pinned() { "true" } else { "false" }.to_owned();
                                                            spawn(async move {
                                                                let files = ev.files();
                                                                if let Some(file) = files.into_iter().next() {
                                                                    let fname = file.name();
                                                                    if let Ok(bytes) = file.read_bytes().await {
                                                                        match tr
                                                                            .upload_multipart(
                                                                                &format!("/bff/v1/desk/plans/{pk}/artifacts"),
                                                                                vec![
                                                                                    ("kind".into(), kind),
                                                                                    ("pinned".into(), pin_str),
                                                                                ],
                                                                                "file",
                                                                                &fname,
                                                                                bytes.to_vec(),
                                                                            )
                                                                            .await
                                                                        {
                                                                            Ok(_) => {
                                                                                on_refresh.call(());
                                                                                on_flash.call(Flash::success(format!("Uploaded {fname}")));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    }
                                                                }
                                                            });
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }

                                    if filtered_artifacts.is_empty() {
                                        section { class: "set",
                                            div {
                                                EmptyState {
                                                    icon: "file-text".to_owned(),
                                                    title: "No artifacts match the current filter".to_owned(),
                                                    hint: "Upload a walkthrough, screenshot, log, or test report above or via `desk ticket artifact upload`.".to_owned(),
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "desk-artifact-grid",
                                            for att in filtered_artifacts {
                                                {
                                                    let is_expired = att.state == "expired";
                                                    let is_pinned = att.pinned != 0;
                                                    let is_img = !is_expired
                                                        && is_image_artifact(
                                                            &att.content_type,
                                                            &att.filename,
                                                        );
                                                    let can_preview = !is_expired
                                                        && is_text_previewable(&att.content_type, &att.filename);
                                                    let dl_url = format!("/bff/v1/desk/artifacts/{}/download", att.id);
                                                    let short_sha: String = att.sha256.chars().take(12).collect();
                                                    let (exp_lbl, exp_tone) = format_artifact_expiry(
                                                        att.pinned,
                                                        &att.state,
                                                        att.expires_at.as_deref(),
                                                    );
                                                    let linked_key = ticket_key_by_id.get(&att.ticket_id).cloned();
                                                    let aid_pin = att.id.clone();
                                                    let aid_del = att.id.clone();
                                                    let tr_pin = transport.clone();
                                                    let tr_del = transport.clone();
                                                    let tr_prev = transport.clone();
                                                    let prev_url = dl_url.clone();
                                                    let prev_name = att.filename.clone();
                                                    let prev_kind = att.kind.clone();
                                                    let prev_ct = att.content_type.clone();
                                                    let card_cls = if is_expired {
                                                        "desk-artifact-card desk-expired-row"
                                                    } else {
                                                        "desk-artifact-card"
                                                    };

                                                    rsx! {
                                                        div { class: "{card_cls}",
                                                            if is_img {
                                                                a {
                                                                    class: "desk-artifact-thumb",
                                                                    href: "{dl_url}",
                                                                    target: "_blank",
                                                                    img { src: "{dl_url}", alt: "{att.filename}" }
                                                                }
                                                            }
                                                            div { class: "desk-artifact-head",
                                                                span { class: "chip", "{att.kind}" }
                                                                Badge { label: exp_lbl, tone: exp_tone }
                                                                if let Some(tk) = linked_key {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "jira-link-btn",
                                                                        style: "margin-left: auto; font-size: var(--site-font-tiny);",
                                                                        onclick: move |_| on_open.call(tk.clone()),
                                                                        "{tk}"
                                                                    }
                                                                }
                                                            }
                                                            div { class: "desk-artifact-name",
                                                                if is_expired {
                                                                    span { class: "desk-check-done", "{att.filename}" }
                                                                } else {
                                                                    a { href: "{dl_url}", target: "_blank", strong { "{att.filename}" } }
                                                                }
                                                            }
                                                            div { class: "desk-artifact-meta",
                                                                span { "{format_bytes(att.size_bytes.max(0) as u64)}" }
                                                                span { "· {att.storage_backend}" }
                                                                if !short_sha.is_empty() {
                                                                    code { "{short_sha}" }
                                                                    CopyButton {
                                                                        text: att.sha256.clone(),
                                                                        title: "Copy SHA-256".to_owned(),
                                                                    }
                                                                }
                                                            }
                                                            div { class: "desk-artifact-actions",
                                                                if can_preview {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "btn ghost sm",
                                                                        onclick: move |_| {
                                                                            let tr = tr_prev.clone();
                                                                            let u = prev_url.clone();
                                                                            let fname = prev_name.clone();
                                                                            let kd = prev_kind.clone();
                                                                            let ct = prev_ct.clone();
                                                                            spawn(async move {
                                                                                match tr.request_text("GET", &u, None).await {
                                                                                    Ok(body) => {
                                                                                        preview_artifact.set(Some(ArtifactPreview {
                                                                                            filename: fname,
                                                                                            kind: kd,
                                                                                            content_type: ct,
                                                                                            body,
                                                                                            download_url: u,
                                                                                        }));
                                                                                    }
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                            });
                                                                        },
                                                                        "Preview"
                                                                    }
                                                                }
                                                                if !is_expired {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "btn ghost sm",
                                                                        onclick: move |_| {
                                                                            let tr = tr_pin.clone();
                                                                            let aid = aid_pin.clone();
                                                                            spawn(async move {
                                                                                match tr
                                                                                    .request_json(
                                                                                        "PATCH",
                                                                                        &format!("/bff/v1/desk/artifacts/{aid}"),
                                                                                        Some(json!({ "pinned": !is_pinned })),
                                                                                    )
                                                                                    .await
                                                                                {
                                                                                    Ok(_) => {
                                                                                        on_refresh.call(());
                                                                                        on_flash.call(Flash::success(if is_pinned {
                                                                                            "Artifact unpinned"
                                                                                        } else {
                                                                                            "Artifact pinned"
                                                                                        }));
                                                                                    }
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                            });
                                                                        },
                                                                        if is_pinned { "Unpin" } else { "Pin" }
                                                                    }
                                                                }
                                                                ConfirmButton {
                                                                    label: "Delete".to_owned(),
                                                                    class: "danger small".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let tr = tr_del.clone();
                                                                        let aid = aid_del.clone();
                                                                        spawn(async move {
                                                                            match tr
                                                                                .request_json(
                                                                                    "DELETE",
                                                                                    &format!("/bff/v1/desk/artifacts/{aid}"),
                                                                                    None,
                                                                                )
                                                                                .await
                                                                            {
                                                                                Ok(_) => {
                                                                                    on_refresh.call(());
                                                                                    on_flash.call(Flash::success("Artifact deleted"));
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
                } else if loading_detail() {
                    section { class: "set",
                        h3 { "Loading Plan Details" }
                        div { SkeletonRows { count: 6 } }
                    }
                }
            }

            // Artifact Markdown / Text Preview Modal
            if let Some(prev) = preview_artifact() {
                ModalLayer {
                    label: prev.filename.clone(),
                    on_close: move |_| preview_artifact.set(None),
                    div {
                        class: "modal-card modal-wide desk-artifact-preview-modal",
                        onclick: move |e| e.stop_propagation(),
                        div { class: "tb",
                            span { class: "chip", "{prev.kind}" }
                            h3 { style: "margin: 0;", "{prev.filename}" }
                            a {
                                class: "btn ghost sm",
                                style: "margin-left: auto;",
                                href: "{prev.download_url}",
                                target: "_blank",
                                "Download"
                            }
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                onclick: move |_| preview_artifact.set(None),
                                "Close"
                            }
                        }
                        div { class: "desk-artifact-preview-body",
                            if is_markdown_artifact(&prev.kind, &prev.content_type, &prev.filename) {
                                MarkdownView { text: prev.body.clone() }
                            } else {
                                pre { class: "desk-code", "{prev.body}" }
                            }
                        }
                    }
                }
            }

            // Apply Plan TOML Modal
            if show_apply_modal() {
                ModalLayer {
                    label: "Apply Plan TOML".to_owned(),
                    on_close: move |_| show_apply_modal.set(false),
                    div {
                        class: "jira-create-modal desk-apply-modal",
                        onclick: move |e| e.stop_propagation(),
                        div { class: "jira-create-head",
                            h2 { "Validate & Apply Plan TOML" }
                            button {
                                r#type: "button",
                                class: "iconbtn",
                                title: "Close",
                                onclick: move |_| show_apply_modal.set(false),
                                "×"
                            }
                        }
                        div { class: "jira-create-body",
                            div { class: "desk-field",
                                div { style: "display: flex; align-items: center; justify-content: space-between;",
                                    label { "Plan Document (TOML or JSON, schema_version = 1)" }
                                    button {
                                        r#type: "button",
                                        class: "jira-link-btn",
                                        onclick: {
                                            let proj = project.clone();
                                            move |_| {
                                                apply_raw.set(starter_plan_toml(&proj));
                                                apply_for_project.set(proj.clone());
                                                validate_result.set(None);
                                            }
                                        },
                                        "Insert template"
                                    }
                                }
                                textarea {
                                    class: "desk-plan-editor",
                                    rows: 14,
                                    placeholder: "Paste plan.toml or plan.json…",
                                    value: "{apply_raw}",
                                    oninput: move |e| apply_raw.set(e.value()),
                                }
                            }
                            label { class: "jira-check-inline",
                                input {
                                    r#type: "checkbox",
                                    checked: apply_allow_overlap(),
                                    onchange: move |e| apply_allow_overlap.set(e.checked()),
                                }
                                span { "Allow overlapping target_files in the same wave (warnings instead of errors)" }
                            }

                            if let Some(res) = validate_result() {
                                {
                                    let ok = res["ok"].as_bool().unwrap_or(false);
                                    let errors: Vec<String> = res["errors"]
                                        .as_array()
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let warnings: Vec<String> = res["warnings"]
                                        .as_array()
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let waves: Vec<(u64, Vec<String>)> = res["waves"]
                                        .as_array()
                                        .map(|arr| {
                                            arr.iter()
                                                .map(|w| {
                                                    let num = w["wave"].as_u64().unwrap_or(0);
                                                    let ids = w["task_ids"]
                                                        .as_array()
                                                        .map(|a| {
                                                            a.iter()
                                                                .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                                                                .collect()
                                                        })
                                                        .unwrap_or_default();
                                                    (num, ids)
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let crit: Vec<String> = res["critical_path"]
                                        .as_array()
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let max_par = res["max_parallelism"].as_u64().unwrap_or(0);
                                    rsx! {
                                        div { class: if ok { "desk-validate-box ok" } else { "desk-validate-box fail" },
                                            div { class: "desk-validate-head",
                                                strong {
                                                    if ok {
                                                        "Valid Plan · {waves.len()} waves · max {max_par}x parallel"
                                                    } else {
                                                        "Validation failed ({errors.len()} errors)"
                                                    }
                                                }
                                            }
                                            if !errors.is_empty() {
                                                ul { class: "desk-validate-list",
                                                    for err in errors {
                                                        li { "{err}" }
                                                    }
                                                }
                                            }
                                            if !warnings.is_empty() {
                                                div { class: "mute", style: "font-size: var(--site-font-tiny);",
                                                    strong { "Warnings:" }
                                                    for w in warnings {
                                                        div { "• {w}" }
                                                    }
                                                }
                                            }
                                            if !waves.is_empty() {
                                                div { class: "desk-validate-waves",
                                                    for (wn, ids) in waves {
                                                        span { class: "desk-metric-pill",
                                                            strong { "W{wn}:" }
                                                            " {ids.join(\", \")}"
                                                        }
                                                    }
                                                }
                                            }
                                            if !crit.is_empty() {
                                                div { class: "mute", style: "font-size: var(--site-font-tiny);",
                                                    "Critical path: "
                                                    code { "{crit.join(\" → \")}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "jira-create-foot",
                            button {
                                r#type: "button",
                                class: "btn ghost",
                                disabled: apply_busy() || apply_raw().trim().is_empty(),
                                onclick: {
                                    let tr = transport.clone();
                                    let proj = project.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let proj = proj.clone();
                                        let raw = apply_raw();
                                        let allow = apply_allow_overlap();
                                        apply_busy.set(true);
                                        spawn(async move {
                                            match tr
                                                .request_json(
                                                    "POST",
                                                    &format!("/bff/v1/desk/projects/{proj}/plans/validate"),
                                                    Some(json!({ "raw": raw, "allow_overlap": allow })),
                                                )
                                                .await
                                            {
                                                Ok(v) => {
                                                    apply_busy.set(false);
                                                    validate_result.set(Some(v));
                                                }
                                                Err(e) => {
                                                    apply_busy.set(false);
                                                    validate_result.set(Some(json!({
                                                        "ok": false,
                                                        "errors": [e.message],
                                                    })));
                                                }
                                            }
                                        });
                                    }
                                },
                                if apply_busy() { "Checking…" } else { "Validate" }
                            }
                            div { class: "jira-create-actions",
                                button {
                                    r#type: "button",
                                    class: "btn ghost",
                                    onclick: move |_| show_apply_modal.set(false),
                                    "Cancel"
                                }
                                button {
                                    r#type: "button",
                                    class: "btn primary",
                                    disabled: apply_busy() || apply_raw().trim().is_empty(),
                                    onclick: {
                                        let tr = transport.clone();
                                        let proj = project.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let proj = proj.clone();
                                            let raw = apply_raw();
                                            let allow = apply_allow_overlap();
                                            apply_busy.set(true);
                                            spawn(async move {
                                                match tr
                                                    .request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/projects/{proj}/plans/apply"),
                                                        Some(json!({
                                                            "raw": raw,
                                                            "allow_overlap": allow,
                                                            "attach_spec": true,
                                                        })),
                                                    )
                                                    .await
                                                {
                                                    Ok(v) => {
                                                        apply_busy.set(false);
                                                        let pk = v["plan_key"]
                                                            .as_str()
                                                            .unwrap_or("")
                                                            .to_owned();
                                                        let tc = v["diff"]["tasks_created"]
                                                            .as_u64()
                                                            .unwrap_or(0);
                                                        let tu = v["diff"]["tasks_updated"]
                                                            .as_u64()
                                                            .unwrap_or(0);
                                                        if !pk.is_empty() {
                                                            selected_plan_key.set(pk.clone());
                                                        }
                                                        show_apply_modal.set(false);
                                                        validate_result.set(None);
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success(format!(
                                                            "Applied plan {pk} (+{tc} created, ~{tu} updated)"
                                                        )));
                                                    }
                                                    Err(e) => {
                                                        apply_busy.set(false);
                                                        validate_result.set(Some(json!({
                                                            "ok": false,
                                                            "errors": [e.message],
                                                        })));
                                                    }
                                                }
                                            });
                                        }
                                    },
                                    if apply_busy() { "Applying…" } else { "Apply Plan" }
                                }
                            }
                        }
                    }
                }
            }

            if show_add_task() {
                if let Some(detail) = plan_detail() {
                    {
                        let pkey = detail.plan.key_text.clone();
                        let epics = detail.epics.clone();
                        rsx! {
                            ModalLayer {
                                label: format!("Add task to {pkey}"),
                                on_close: move |_| show_add_task.set(false),
                                div {
                                    class: "jira-create-modal",
                                    onclick: move |e| e.stop_propagation(),
                                    div { class: "jira-create-head",
                                        h2 { "Add task to {pkey}" }
                                        button {
                                            r#type: "button",
                                            class: "iconbtn",
                                            onclick: move |_| show_add_task.set(false),
                                            "×"
                                        }
                                    }
                                    div { class: "jira-create-body",
                                        div { class: "desk-field",
                                            label { "Task Title *" }
                                            input {
                                                autofocus: true,
                                                placeholder: "e.g. Implement git-sync retry backoff",
                                                value: "{add_task_title}",
                                                oninput: move |e| add_task_title.set(e.value()),
                                            }
                                        }
                                        div { class: "jira-create-grid-2",
                                            div { class: "desk-field",
                                                label { "Type" }
                                                select {
                                                    value: "{add_task_kind}",
                                                    onchange: move |e| add_task_kind.set(e.value()),
                                                    option { value: "task", "Task" }
                                                    option { value: "todo", "Todo" }
                                                    option { value: "gap", "Gap" }
                                                    option { value: "bug", "Bug" }
                                                    option { value: "story", "Story" }
                                                    option { value: "epic", "Epic" }
                                                    option { value: "chore", "Chore" }
                                                }
                                            }
                                            div { class: "desk-field",
                                                label { "Priority" }
                                                select {
                                                    value: "{add_task_prio}",
                                                    onchange: move |e| add_task_prio.set(e.value()),
                                                    option { value: "urgent", "Urgent" }
                                                    option { value: "high", "High" }
                                                    option { value: "medium", "Medium" }
                                                    option { value: "low", "Low" }
                                                }
                                            }
                                        }
                                        div { class: "jira-create-grid-2",
                                            div { class: "desk-field",
                                                label { "Epic (optional)" }
                                                select {
                                                    value: "{add_task_epic}",
                                                    onchange: move |e| add_task_epic.set(e.value()),
                                                    option { value: "", "Direct child of plan" }
                                                    for ep in &epics {
                                                        option { value: "{ep.key_text}", "{ep.key_text} — {ep.title}" }
                                                    }
                                                }
                                            }
                                            div { class: "desk-field",
                                                label { "Assignee / Agent" }
                                                input {
                                                    placeholder: "e.g. agent15",
                                                    value: "{add_task_assignee}",
                                                    oninput: move |e| add_task_assignee.set(e.value()),
                                                }
                                            }
                                        }
                                        div { class: "jira-create-grid-2",
                                            div { class: "desk-field",
                                                label { "Depends On (comma-separated keys)" }
                                                input {
                                                    placeholder: "e.g. DESK-12, DESK-14",
                                                    value: "{add_task_deps}",
                                                    oninput: move |e| add_task_deps.set(e.value()),
                                                }
                                            }
                                            div { class: "desk-field",
                                                label { "Conflict Group" }
                                                input {
                                                    placeholder: "e.g. db-schema",
                                                    value: "{add_task_group}",
                                                    oninput: move |e| add_task_group.set(e.value()),
                                                }
                                            }
                                        }
                                        div { class: "desk-field",
                                            label { "Target Files (comma-separated globs/paths)" }
                                            input {
                                                placeholder: "e.g. src/server/tickets.rs, src/client/ticket.rs",
                                                value: "{add_task_files}",
                                                oninput: move |e| add_task_files.set(e.value()),
                                            }
                                        }
                                    }
                                    div { class: "jira-create-foot",
                                        div {}
                                        div { class: "jira-create-actions",
                                            button {
                                                r#type: "button",
                                                class: "btn ghost",
                                                onclick: move |_| show_add_task.set(false),
                                                "Cancel"
                                            }
                                            button {
                                                r#type: "button",
                                                class: "btn primary",
                                                disabled: add_task_busy() || add_task_title().trim().is_empty(),
                                                onclick: {
                                                    let tr = transport.clone();
                                                    let pkey = pkey.clone();
                                                    move |_| {
                                                        let title = add_task_title().trim().to_owned();
                                                        if title.is_empty() {
                                                            return;
                                                        }
                                                        let kind = add_task_kind();
                                                        let prio = add_task_prio();
                                                        let epic = add_task_epic().trim().to_owned();
                                                        let asg = add_task_assignee().trim().to_owned();
                                                        let grp = add_task_group().trim().to_owned();
                                                        let deps: Vec<String> = add_task_deps()
                                                            .split(',')
                                                            .map(|s| s.trim().to_owned())
                                                            .filter(|s| !s.is_empty())
                                                            .collect();
                                                        let files: Vec<String> = add_task_files()
                                                            .split(',')
                                                            .map(|s| s.trim().to_owned())
                                                            .filter(|s| !s.is_empty())
                                                            .collect();
                                                        let tr = tr.clone();
                                                        let pkey = pkey.clone();
                                                        add_task_busy.set(true);
                                                        spawn(async move {
                                                            match tr
                                                                .request_json(
                                                                    "POST",
                                                                    &format!("/bff/v1/desk/plans/{pkey}/tasks"),
                                                                    Some(json!({
                                                                        "title": title,
                                                                        "kind": kind,
                                                                        "priority": prio,
                                                                        "epic": if epic.is_empty() { None } else { Some(epic) },
                                                                        "assignee": if asg.is_empty() { None } else { Some(asg) },
                                                                        "conflict_group": if grp.is_empty() { None } else { Some(grp) },
                                                                        "depends_on": deps,
                                                                        "target_files": files,
                                                                    })),
                                                                )
                                                                .await
                                                            {
                                                                Ok(v) => {
                                                                    add_task_busy.set(false);
                                                                    let tk = v["key_text"].as_str().unwrap_or("task");
                                                                    add_task_title.set(String::new());
                                                                    add_task_epic.set(String::new());
                                                                    add_task_deps.set(String::new());
                                                                    add_task_assignee.set(String::new());
                                                                    add_task_files.set(String::new());
                                                                    add_task_group.set(String::new());
                                                                    show_add_task.set(false);
                                                                    on_refresh.call(());
                                                                    on_flash.call(Flash::success(format!("Added {tk} to {pkey}")));
                                                                }
                                                                Err(e) => {
                                                                    add_task_busy.set(false);
                                                                    on_flash.call(Flash::error(e.message));
                                                                }
                                                            }
                                                        });
                                                    }
                                                },
                                                if add_task_busy() { "Adding…" } else { "Add Task" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if show_create_plan() {
                ModalLayer {
                    label: "Create plan".to_owned(),
                    on_close: move |_| show_create_plan.set(false),
                    div {
                        class: "jira-create-modal",
                        onclick: move |e| e.stop_propagation(),
                        div { class: "jira-create-head",
                            h2 { "Create plan" }
                            button {
                                r#type: "button",
                                class: "iconbtn",
                                onclick: move |_| show_create_plan.set(false),
                                "×"
                            }
                        }
                        div { class: "jira-create-body",
                            div { class: "desk-field",
                                label { "Plan Title *" }
                                input {
                                    autofocus: true,
                                    placeholder: "e.g. Q2 Distributed Runtime Roadmap",
                                    value: "{new_plan_title}",
                                    oninput: move |e| new_plan_title.set(e.value()),
                                }
                            }
                            div { class: "jira-create-grid-2",
                                div { class: "desk-field",
                                    label { "Horizon *" }
                                    select {
                                        value: "{new_plan_horizon}",
                                        onchange: move |e| new_plan_horizon.set(e.value()),
                                        option { value: "short_term", "Short-term plan" }
                                        option { value: "long_term", "Long-term plan" }
                                        option { value: "milestone", "Milestone plan" }
                                        option { value: "sprint", "Sprint plan" }
                                    }
                                }
                                div { class: "desk-field",
                                    label { "Target Date" }
                                    input {
                                        placeholder: "YYYY-MM-DD",
                                        value: "{new_plan_due}",
                                        oninput: move |e| new_plan_due.set(e.value()),
                                    }
                                }
                            }
                            div { class: "desk-field",
                                label { "Goal *" }
                                textarea {
                                    rows: 3,
                                    placeholder: "Verifiable outcome or long-term objective…",
                                    value: "{new_plan_goal}",
                                    oninput: move |e| new_plan_goal.set(e.value()),
                                }
                            }
                            div { class: "desk-field",
                                label { "Owner / Agent" }
                                input {
                                    placeholder: "e.g. agent15 or username",
                                    value: "{new_plan_assignee}",
                                    oninput: move |e| new_plan_assignee.set(e.value()),
                                }
                            }
                        }
                        div { class: "jira-create-foot",
                            div {}
                            div { class: "jira-create-actions",
                                button {
                                    r#type: "button",
                                    class: "btn ghost",
                                    onclick: move |_| show_create_plan.set(false),
                                    "Cancel"
                                }
                                button {
                                    r#type: "button",
                                    class: "btn primary",
                                    disabled: create_plan_busy() || new_plan_title().trim().is_empty(),
                                    onclick: {
                                        let tr = transport.clone();
                                        let proj = project.clone();
                                        move |_| {
                                            let title = new_plan_title().trim().to_owned();
                                            if title.is_empty() {
                                                return;
                                            }
                                            let goal = new_plan_goal().trim().to_owned();
                                            let horizon = new_plan_horizon();
                                            let asg = new_plan_assignee().trim().to_owned();
                                            let due = new_plan_due().trim().to_owned();
                                            let tr = tr.clone();
                                            let proj = proj.clone();
                                            create_plan_busy.set(true);
                                            spawn(async move {
                                                match tr
                                                    .request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/projects/{proj}/plans"),
                                                        Some(json!({
                                                            "title": title,
                                                            "goal": if goal.is_empty() { None } else { Some(goal) },
                                                            "horizon": horizon,
                                                            "assignee": if asg.is_empty() { None } else { Some(asg) },
                                                            "due_at": if due.is_empty() { None } else { Some(due) },
                                                        })),
                                                    )
                                                    .await
                                                {
                                                    Ok(v) => {
                                                        create_plan_busy.set(false);
                                                        if let Some(pk) = v["plan"]["key_text"].as_str() {
                                                            selected_plan_key.set(pk.to_owned());
                                                        }
                                                        new_plan_title.set(String::new());
                                                        new_plan_goal.set(String::new());
                                                        new_plan_assignee.set(String::new());
                                                        new_plan_due.set(String::new());
                                                        show_create_plan.set(false);
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success("Created plan"));
                                                    }
                                                    Err(e) => {
                                                        create_plan_busy.set(false);
                                                        on_flash.call(Flash::error(e.message));
                                                    }
                                                }
                                            });
                                        }
                                    },
                                    if create_plan_busy() { "Creating…" } else { "Create Plan" }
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
fn PlanTreeTaskRow(
    task: TicketSummary,
    blockers: Vec<(String, bool)>,
    checks_stat: (usize, usize, usize),
    artifact_count: usize,
    on_open: EventHandler<String>,
) -> Element {
    let tk_open = task.key_text.clone();
    let is_done = task.state_category == "completed";
    let claimed = is_lease_active(task.claim_expires_at.as_deref());
    let actor = task
        .claim_agent_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(task.claimed_by.as_deref())
        .unwrap_or("agent")
        .to_owned();
    let unresolved_blockers: Vec<String> = blockers
        .into_iter()
        .filter(|(_, resolved)| !*resolved)
        .map(|(k, _)| k)
        .collect();
    let (chk_total, chk_pass, chk_fail) = checks_stat;

    rsx! {
        div {
            class: "desk-tree-task-row",
            onclick: move |_| on_open.call(tk_open.clone()),
            IssueTypeIcon { kind: task.kind.clone(), size: 15 }
            span {
                class: if is_done { "jira-row-key done" } else { "jira-row-key" },
                "{task.key_text}"
            }
            if let Some(w) = task.wave_index {
                span { class: "desk-wave-badge", "W{w}" }
            }
            span { class: "jira-row-title", "{task.title}" }
            div { class: "desk-tree-task-meta",
                if let Some(ref asg) = task.assignee {
                    if !asg.trim().is_empty() {
                        span { class: "chip", title: "Assignee", "@{asg}" }
                    }
                }
                if claimed {
                    span { class: "desk-lease-pill compact",
                        span { class: "desk-lease-dot" }
                        "{actor}"
                        if let Some(ref br) = task.claim_branch {
                            if !br.is_empty() {
                                span { class: "mute", "@{br}" }
                            }
                        }
                    }
                }
                for bk in unresolved_blockers {
                    span { class: "desk-dep-chip", "← {bk}" }
                }
                if chk_total > 0 {
                    span {
                        class: if chk_fail > 0 {
                            "desk-check-pill bad"
                        } else if chk_pass == chk_total {
                            "desk-check-pill ok"
                        } else {
                            "desk-check-pill"
                        },
                        "{chk_pass}/{chk_total} checks"
                    }
                }
                if artifact_count > 0 {
                    span { class: "jira-pts-pill", title: "Artifacts", "{artifact_count} art" }
                }
                PriorityIcon { priority: task.priority.clone(), size: 14 }
                StatusLozenge {
                    name: task.state_name.clone(),
                    category: task.state_category.clone(),
                }
            }
        }
    }
}

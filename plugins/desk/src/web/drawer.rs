//! Authentic Jira Issue Detail View supporting both centered Modal (Board/Timeline) and SplitPane (Backlog/Filters).

use crate::{
    protocol::{CycleWithMetrics, MilestoneWithMetrics, Project, ProjectDetail, TicketDetail},
    web::{
        jira::{
            IssueTypeIcon, PriorityIcon, StatusDropdown, StatusLozenge, UserAvatar,
            check_status_tone, dev_link_class, format_artifact_expiry, format_minutes,
            format_ttl_remaining, is_image_artifact, is_lease_active,
        },
        markdown::MarkdownView,
    },
};
use dioxus::prelude::*;
use halo_core::{HaloTransport, format::format_bytes};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueViewMode {
    Modal,
    SplitPane,
}

#[component]
pub fn TicketDrawer(
    transport: BrowserTransport,
    detail: TicketDetail,
    project_detail: Option<ProjectDetail>,
    all_projects: Vec<Project>,
    cycles: Vec<CycleWithMetrics>,
    milestones: Vec<MilestoneWithMetrics>,
    user: String,
    #[props(default = IssueViewMode::Modal)] mode: IssueViewMode,
    on_close: EventHandler<()>,
    on_open_key: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let t = detail.ticket.clone();
    let tkey = t.key_text.clone();
    let states = project_detail
        .as_ref()
        .map(|d| d.states.clone())
        .unwrap_or_default();
    let project_fields = project_detail
        .as_ref()
        .map(|d| d.fields.clone())
        .unwrap_or_default();
    let project_components = project_detail
        .as_ref()
        .map(|d| d.components.clone())
        .unwrap_or_default();

    let mut synced_for = use_signal(String::new);
    let mut edit_mode = use_signal(|| false);
    let mut edit_title = use_signal(String::new);
    let mut edit_desc = use_signal(String::new);
    let mut edit_assignee = use_signal(String::new);
    let mut edit_labels = use_signal(String::new);
    let mut edit_pts = use_signal(String::new);
    let mut edit_start = use_signal(String::new);
    let mut edit_due = use_signal(String::new);
    let mut edit_res = use_signal(String::new);
    let mut edit_orig_mins = use_signal(String::new);
    let mut edit_parent = use_signal(String::new);
    let mut edit_target_files = use_signal(String::new);
    let mut edit_conflict_group = use_signal(String::new);
    let mut edit_acceptance = use_signal(String::new);
    let mut edit_goal_text = use_signal(String::new);
    let mut edit_plan_horizon = use_signal(|| "short_term".to_owned());
    let mut move_proj_target = use_signal(String::new);

    let mut show_subtask_add = use_signal(|| false);
    let mut show_link_add = use_signal(|| false);
    let mut show_check_add = use_signal(|| false);
    let mut show_vcheck_add = use_signal(|| false);
    let mut show_close_box = use_signal(|| false);
    let mut close_reason_draft = use_signal(String::new);
    let mut vcheck_key = use_signal(String::new);
    let mut vcheck_kind = use_signal(|| "command".to_owned());
    let mut vcheck_label = use_signal(String::new);
    let mut vcheck_cmd = use_signal(String::new);
    let mut vcheck_required = use_signal(|| true);
    let mut details_open = use_signal(|| true);
    let mut dev_open = use_signal(|| true);

    let mut new_check = use_signal(String::new);
    let mut new_subtask = use_signal(String::new);
    let mut new_link_target = use_signal(String::new);
    let mut new_link_kind = use_signal(|| "blocks".to_owned());
    let mut new_comment = use_signal(String::new);
    let mut handoff_to = use_signal(String::new);
    let mut handoff_note = use_signal(String::new);
    let mut editing_comment_id = use_signal(|| Option::<String>::None);
    let mut editing_comment_body = use_signal(String::new);
    let mut wl_mins = use_signal(|| "30".to_owned());
    let mut wl_note = use_signal(String::new);
    let mut footer_tab = use_signal(|| "comments".to_owned());
    let mut upload_kind = use_signal(|| "attachment".to_owned());
    let mut upload_pinned = use_signal(|| false);

    if synced_for() != t.id {
        synced_for.set(t.id.clone());
        edit_mode.set(false);
        edit_title.set(t.title.clone());
        edit_desc.set(t.description_md.clone());
        edit_assignee.set(t.assignee.clone().unwrap_or_default());
        edit_labels.set(
            t.labels
                .iter()
                .map(|l| l.name.clone())
                .collect::<Vec<_>>()
                .join(", "),
        );
        edit_pts.set(t.estimate_points.map(|p| p.to_string()).unwrap_or_default());
        edit_start.set(t.start_date.clone().unwrap_or_default());
        edit_due.set(t.due_at.clone().unwrap_or_default());
        edit_res.set(t.resolution.clone().unwrap_or_default());
        edit_orig_mins.set(
            t.original_estimate_minutes
                .map(|m| m.to_string())
                .unwrap_or_default(),
        );
        edit_parent.set(
            detail
                .parent
                .as_ref()
                .map(|p| p.key_text.clone())
                .unwrap_or_default(),
        );
        let parsed_files: Vec<String> =
            serde_json::from_str(&t.target_files_json).unwrap_or_default();
        edit_target_files.set(parsed_files.join(", "));
        edit_conflict_group.set(t.conflict_group.clone().unwrap_or_default());
        let parsed_acc: Vec<String> = serde_json::from_str(&t.acceptance_json).unwrap_or_default();
        edit_acceptance.set(parsed_acc.join("\n"));
        edit_goal_text.set(t.goal_text.clone().unwrap_or_default());
        edit_plan_horizon.set(t.plan_horizon.clone());
        show_subtask_add.set(false);
        show_link_add.set(false);
        show_check_add.set(false);
        show_vcheck_add.set(false);
        show_close_box.set(false);
        close_reason_draft.set(String::new());
        vcheck_key.set(String::new());
        vcheck_label.set(String::new());
        vcheck_cmd.set(String::new());
        new_check.set(String::new());
        new_subtask.set(String::new());
        new_link_target.set(String::new());
        new_comment.set(String::new());
        handoff_to.set(String::new());
        handoff_note.set(String::new());
        editing_comment_id.set(None);
        editing_comment_body.set(String::new());
    }

    let active_lease = is_lease_active(t.claim_expires_at.as_deref());
    let lease_actor = t
        .claim_agent_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(t.claimed_by.as_deref())
        .unwrap_or("agent")
        .to_owned();
    let lease_ttl = format_ttl_remaining(t.claim_expires_at.as_deref());
    let is_open_for_claim = !matches!(t.state_category.as_str(), "completed" | "canceled");
    let vchecks_passed = detail.checks.iter().filter(|c| c.status == "pass").count();
    let vchecks_total = detail.checks.len();

    let is_watching = detail.watchers.iter().any(|w| w == &user);
    let check_done = detail.checklist.iter().filter(|c| c.done != 0).count();
    let check_total = detail.checklist.len();
    let check_pct = (check_done * 100).checked_div(check_total).unwrap_or(0);
    let sub_done = detail
        .subtasks
        .iter()
        .filter(|s| s.state_category == "completed")
        .count();
    let sub_total = detail.subtasks.len();
    let sub_pct = (sub_done * 100).checked_div(sub_total).unwrap_or(0);

    let slug_branch: String = t
        .title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .take(5)
        .collect::<Vec<_>>()
        .join("-");
    let actor_prefix = if user.is_empty() {
        "dev"
    } else {
        user.as_str()
    };
    let git_cmd = format!(
        "git checkout -b {actor_prefix}/{}-{slug_branch}",
        t.key_text.to_ascii_lowercase()
    );

    let logged = detail.logged_minutes_total;
    let orig = t.original_estimate_minutes.unwrap_or(0);
    let time_pct = if orig > 0 {
        ((logged * 100) / orig).min(100)
    } else {
        0
    };

    let inner = rsx! {
        div {
            class: if mode == IssueViewMode::Modal { "jira-issue-modal" } else { "jira-issue-split" },
            onclick: move |e| e.stop_propagation(),

            // Jira Issue Top Breadcrumb & Action Bar
            div { class: "jira-issue-top",
                div { class: "jira-issue-crumbs",
                    span { class: "mute", "{t.project_key}" }
                    if let Some(ref par) = detail.parent {
                        {
                            let pk = par.key_text.clone();
                            rsx! {
                                span { class: "mute", "/" }
                                button {
                                    r#type: "button",
                                    class: "jira-link-btn",
                                    title: "{par.title}",
                                    onclick: move |_| on_open_key.call(pk.clone()),
                                    "{par.key_text}"
                                }
                            }
                        }
                    }
                    span { class: "mute", "/" }
                    IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                    strong { class: "jira-issue-key", "{t.key_text}" }
                    if let Some(w) = t.wave_index {
                        span { class: "desk-wave-badge", title: "Execution Wave {w}", "W{w}" }
                    }
                    CopyButton { text: t.key_text.clone(), title: "Copy issue key".to_owned() }
                    if t.security_level == "restricted" {
                        Badge { label: "Restricted".to_owned(), tone: StatusTone::Warn }
                    }
                }
                div { class: "jira-issue-top-actions",
                    button {
                        r#type: "button",
                        class: if is_watching { "jira-qfilter on" } else { "jira-qfilter" },
                        onclick: {
                            let tr = transport.clone();
                            let k = tkey.clone();
                            move |_| {
                                let tr = tr.clone();
                                let k = k.clone();
                                spawn(async move {
                                    let res = if is_watching {
                                        tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/watchers/@me"), None).await
                                    } else {
                                        tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/watchers"), Some(json!({}))).await
                                    };
                                    match res {
                                        Ok(_) => on_refresh.call(()),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        Icon { name: "eye".to_owned(), size: 14 }
                        span { "{detail.watchers.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: {
                            let tr = transport.clone();
                            let k = tkey.clone();
                            move |_| {
                                let tr = tr.clone();
                                let k = k.clone();
                                spawn(async move {
                                    match tr.request_json(
                                        "POST",
                                        &format!("/bff/v1/desk/tickets/{k}/clone"),
                                        Some(json!({ "include_checklist": true, "include_labels": true })),
                                    ).await {
                                        Ok(v) => {
                                            let ck = v["key_text"].as_str().unwrap_or("").to_owned();
                                            on_refresh.call(());
                                            on_flash.call(Flash::success(format!("Cloned to {ck}")));
                                            if !ck.is_empty() { on_open_key.call(ck); }
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Clone"
                    }
                    button {
                        r#type: "button",
                        class: "iconbtn",
                        title: "Close (Esc)",
                        onclick: move |_| on_close.call(()),
                        "×"
                    }
                }
            }

            // Jira 2-Column Issue Layout (Narrative left + Status/Details right)
            div { class: if mode == IssueViewMode::Modal { "jira-issue-body" } else { "jira-issue-body split" },
                div { class: "jira-issue-main",
                    // Title
                    if !edit_mode() {
                        div { class: "jira-issue-title-row",
                            h1 {
                                class: "jira-issue-h1",
                                onclick: move |_| edit_mode.set(true),
                                "{t.title}"
                            }
                        }

                        // Jira Iconic Action Strip right below the title
                        div { class: "jira-action-strip",
                            button {
                                r#type: "button",
                                class: "jira-strip-btn",
                                onclick: move |_| show_subtask_add.set(!show_subtask_add()),
                                Icon { name: "plus".to_owned(), size: 13 }
                                span { "Add child issue" }
                            }
                            button {
                                r#type: "button",
                                class: "jira-strip-btn",
                                onclick: move |_| show_link_add.set(!show_link_add()),
                                Icon { name: "branch".to_owned(), size: 13 }
                                span { "Link issue" }
                            }
                            button {
                                r#type: "button",
                                class: "jira-strip-btn",
                                onclick: move |_| show_check_add.set(!show_check_add()),
                                Icon { name: "check".to_owned(), size: 13 }
                                span { "Add checklist" }
                            }
                            button {
                                r#type: "button",
                                class: "jira-strip-btn",
                                onclick: move |_| show_vcheck_add.set(!show_vcheck_add()),
                                Icon { name: "check".to_owned(), size: 13 }
                                span { "Add check" }
                            }
                            button {
                                r#type: "button",
                                class: "jira-strip-btn",
                                onclick: move |_| edit_mode.set(true),
                                span { "Edit" }
                            }
                            if !active_lease && is_open_for_claim {
                                button {
                                    r#type: "button",
                                    class: "jira-strip-btn",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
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
                                        }
                                    },
                                    Icon { name: "lock".to_owned(), size: 13 }
                                    span { "Claim" }
                                }
                            }
                            if is_open_for_claim {
                                button {
                                    r#type: "button",
                                    class: "jira-strip-btn",
                                    onclick: move |_| show_close_box.set(!show_close_box()),
                                    Icon { name: "check".to_owned(), size: 13 }
                                    span { "Close" }
                                }
                            }
                        }
                        if show_close_box() && is_open_for_claim {
                            div { class: "tb", style: "margin-bottom: var(--s3);",
                                input {
                                    autofocus: true,
                                    placeholder: "Optional close reason / resolution summary…",
                                    value: "{close_reason_draft}",
                                    oninput: move |e| close_reason_draft.set(e.value()),
                                }
                                button {
                                    r#type: "button",
                                    class: "btn primary sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
                                            let reason = close_reason_draft().trim().to_owned();
                                            spawn(async move {
                                                match tr
                                                    .request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/tickets/{k}/close"),
                                                        Some(json!({
                                                            "reason": if reason.is_empty() { None } else { Some(reason) },
                                                        })),
                                                    )
                                                    .await
                                                {
                                                    Ok(v) => {
                                                        show_close_box.set(false);
                                                        close_reason_draft.set(String::new());
                                                        on_refresh.call(());
                                                        let unlocked: Vec<&str> = v["unlocked_ready"]
                                                            .as_array()
                                                            .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect())
                                                            .unwrap_or_default();
                                                        let msg = if unlocked.is_empty() {
                                                            format!("Closed {k}")
                                                        } else {
                                                            format!("Closed {k} — unlocked: {}", unlocked.join(", "))
                                                        };
                                                        on_flash.call(Flash::success(msg));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Confirm Close"
                                }
                            }
                        }
                    }

                    // Active Agent Lease Strip
                    if active_lease {
                        div { class: "desk-lease-strip",
                            span { class: "desk-lease-dot" }
                            strong { "Claimed by {lease_actor}" }
                            if let Some(ref br) = t.claim_branch {
                                if !br.is_empty() {
                                    code { "@{br}" }
                                }
                            }
                            span { class: "mute", "· {lease_ttl}" }
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                style: "margin-left: auto;",
                                onclick: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let k = k.clone();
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
                                    }
                                },
                                "Release"
                            }
                        }
                    }

                    // Description
                    div { class: "jira-section",
                        div { class: "jira-section-head",
                            h4 { "Description" }
                            if !edit_mode() {
                                button {
                                    r#type: "button",
                                    class: "jira-link-btn",
                                    onclick: move |_| edit_mode.set(true),
                                    "Edit"
                                }
                            }
                        }
                        if edit_mode() {
                            div { class: "desk-form",
                                div { class: "desk-field",
                                    label { "Summary" }
                                    input { value: "{edit_title}", oninput: move |e| edit_title.set(e.value()) }
                                }
                                div { class: "desk-field",
                                    label { "Description (Markdown)" }
                                    textarea {
                                        rows: 8,
                                        value: "{edit_desc}",
                                        placeholder: "Add a description…",
                                        oninput: move |e| edit_desc.set(e.value()),
                                    }
                                }
                                div { class: "actions",
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let nt = edit_title();
                                                let nd = edit_desc();
                                                spawn(async move {
                                                    match tr.request_json(
                                                        "PATCH",
                                                        &format!("/bff/v1/desk/tickets/{k}"),
                                                        Some(json!({ "title": nt, "description_md": nd })),
                                                    ).await {
                                                        Ok(_) => {
                                                            edit_mode.set(false);
                                                            on_refresh.call(());
                                                            on_flash.call(Flash::success("Saved changes"));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Save"
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn ghost sm",
                                        onclick: move |_| edit_mode.set(false),
                                        "Cancel"
                                    }
                                }
                            }
                        } else if t.description_md.trim().is_empty() {
                            div {
                                class: "jira-desc-empty",
                                onclick: move |_| edit_mode.set(true),
                                "Add a description…"
                            }
                        } else {
                            div { class: "desk-md",
                                MarkdownView { text: t.description_md.clone() }
                            }
                        }
                    }

                    // Child Issues / Subtasks
                    if sub_total > 0 || show_subtask_add() {
                        div { class: "jira-section",
                            div { class: "jira-section-head",
                                h4 { "Child issues" }
                                if sub_total > 0 {
                                    span { class: "mute", "{sub_pct}% Done ({sub_done}/{sub_total})" }
                                }
                            }
                            if sub_total > 0 {
                                div { class: "meter", style: "margin-bottom: 8px;", i { style: "width: {sub_pct}%;" } }
                                div { class: "jira-sub-list",
                                    for sub in detail.subtasks {
                                        {
                                            let sk = sub.key_text.clone();
                                            rsx! {
                                                div {
                                                    class: "jira-sub-row",
                                                    onclick: move |_| on_open_key.call(sk.clone()),
                                                    IssueTypeIcon { kind: sub.kind.clone(), size: 15 }
                                                    span { class: "jira-row-key", "{sub.key_text}" }
                                                    span { class: "jira-row-title", "{sub.title}" }
                                                    PriorityIcon { priority: sub.priority.clone(), size: 14 }
                                                    StatusLozenge { name: sub.state_name.clone(), category: sub.state_category.clone() }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if show_subtask_add() {
                                div { class: "tb", style: "margin-top: 8px;",
                                    input {
                                        autofocus: true,
                                        placeholder: "What needs to be done?",
                                        value: "{new_subtask}",
                                        oninput: move |e| new_subtask.set(e.value()),
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let proj = t.project_key.clone();
                                            let parent_k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let proj = proj.clone();
                                                let parent_k = parent_k.clone();
                                                let st_title = new_subtask();
                                                if st_title.trim().is_empty() { return; }
                                                spawn(async move {
                                                    match tr.request_json(
                                                        "POST",
                                                        "/bff/v1/desk/tickets",
                                                        Some(json!({ "project": proj, "title": st_title, "parent": parent_k, "kind": "task" })),
                                                    ).await {
                                                        Ok(_) => {
                                                            new_subtask.set(String::new());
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
                    }

                    // Acceptance Checklist
                    if check_total > 0 || show_check_add() {
                        div { class: "jira-section",
                            div { class: "jira-section-head",
                                h4 { "Checklist" }
                                if check_total > 0 {
                                    span { class: "mute", "{check_done}/{check_total} ({check_pct}%)" }
                                }
                            }
                            if check_total > 0 {
                                div { class: "meter", style: "margin-bottom: 8px;", i { style: "width: {check_pct}%;" } }
                            }
                            for item in detail.checklist {
                                {
                                    let iid = item.id.clone();
                                    let iid_del = item.id.clone();
                                    let k = tkey.clone();
                                    let k_del = tkey.clone();
                                    let next_done = item.done == 0;
                                    let tr1 = transport.clone();
                                    let tr2 = transport.clone();
                                    rsx! {
                                        div { class: "desk-check-row",
                                            input {
                                                r#type: "checkbox",
                                                checked: item.done != 0,
                                                onchange: move |_| {
                                                    let tr = tr1.clone();
                                                    let k = k.clone();
                                                    let iid = iid.clone();
                                                    spawn(async move {
                                                        match tr.request_json(
                                                            "PATCH",
                                                            &format!("/bff/v1/desk/tickets/{k}/checklist/{iid}"),
                                                            Some(json!({ "done": next_done })),
                                                        ).await {
                                                            Ok(_) => on_refresh.call(()),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                },
                                            }
                                            span { class: if item.done != 0 { "desk-check-done" } else { "" }, style: "flex: 1;", "{item.text}" }
                                            button {
                                                r#type: "button",
                                                class: "jira-row-move-btn",
                                                onclick: move |_| {
                                                    let tr = tr2.clone();
                                                    let k = k_del.clone();
                                                    let iid = iid_del.clone();
                                                    spawn(async move {
                                                        match tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/checklist/{iid}"), None).await {
                                                            Ok(_) => on_refresh.call(()),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                },
                                                "×"
                                            }
                                        }
                                    }
                                }
                            }
                            if show_check_add() {
                                div { class: "tb", style: "margin-top: 8px;",
                                    input {
                                        placeholder: "Add checklist item…",
                                        value: "{new_check}",
                                        oninput: move |e| new_check.set(e.value()),
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let txt = new_check();
                                                if txt.trim().is_empty() { return; }
                                                spawn(async move {
                                                    match tr.request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/tickets/{k}/checklist"),
                                                        Some(json!({ "text": txt })),
                                                    ).await {
                                                        Ok(_) => {
                                                            new_check.set(String::new());
                                                            on_refresh.call(());
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Add"
                                    }
                                }
                            }
                        }
                    }

                    // Verification Checks
                    if !detail.checks.is_empty() || show_vcheck_add() {
                        div { class: "jira-section",
                            div { class: "jira-section-head",
                                h4 { "Verification checks" }
                                span { class: "mute", "{vchecks_passed}/{vchecks_total} passing" }
                            }
                            if !detail.checks.is_empty() {
                                div { class: "desk-checks-list",
                                    for chk in detail.checks.clone() {
                                        {
                                            let tone = check_status_tone(&chk.status);
                                            let cid_pass = chk.id.clone();
                                            let cid_fail = chk.id.clone();
                                            let cid_del = chk.id.clone();
                                            let k_pass = tkey.clone();
                                            let k_fail = tkey.clone();
                                            let k_del = tkey.clone();
                                            let tr_pass = transport.clone();
                                            let tr_fail = transport.clone();
                                            let tr_del = transport.clone();
                                            let art_url = chk
                                                .last_artifact_id
                                                .as_ref()
                                                .map(|aid| format!("/bff/v1/desk/artifacts/{aid}/download"));
                                            rsx! {
                                                div { class: "desk-check-item",
                                                    div { class: "desk-check-item-main",
                                                        Badge { label: chk.status.clone(), tone }
                                                        strong { "{chk.label}" }
                                                        span { class: "chip", "{chk.kind}" }
                                                        if chk.required != 0 {
                                                            span { class: "desk-check-pill warn", "required" }
                                                        }
                                                    }
                                                    if let Some(ref sum) = chk.last_output_summary {
                                                        if !sum.trim().is_empty() {
                                                            div { class: "mute", style: "font-size: var(--site-font-tiny);", "{sum}" }
                                                        }
                                                    }
                                                    div { class: "desk-check-actions",
                                                        if let Some(u) = art_url {
                                                            a { class: "btn ghost sm", href: "{u}", target: "_blank", "Artifact" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "btn ghost sm",
                                                            onclick: move |_| {
                                                                let tr = tr_pass.clone();
                                                                let k = k_pass.clone();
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
                                                                        Ok(_) => on_refresh.call(()),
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
                                                                let k = k_fail.clone();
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
                                                                        Ok(_) => on_refresh.call(()),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "Fail"
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-row-move-btn",
                                                            title: "Delete check",
                                                            onclick: move |_| {
                                                                let tr = tr_del.clone();
                                                                let k = k_del.clone();
                                                                let cid = cid_del.clone();
                                                                spawn(async move {
                                                                    match tr
                                                                        .request_json(
                                                                            "DELETE",
                                                                            &format!("/bff/v1/desk/tickets/{k}/checks/{cid}"),
                                                                            None,
                                                                        )
                                                                        .await
                                                                    {
                                                                        Ok(_) => {
                                                                            on_refresh.call(());
                                                                            on_flash.call(Flash::success("Deleted check"));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "×"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if show_vcheck_add() {
                                div { class: "desk-form", style: "margin-top: 8px;",
                                    div { class: "tb",
                                        input {
                                            placeholder: "Check key (e.g. unit-tests)",
                                            value: "{vcheck_key}",
                                            oninput: move |e| vcheck_key.set(e.value()),
                                        }
                                        select {
                                            value: "{vcheck_kind}",
                                            onchange: move |e| vcheck_kind.set(e.value()),
                                            option { value: "command", "command" }
                                            option { value: "manual", "manual" }
                                            option { value: "artifact_present", "artifact_present" }
                                            option { value: "cast_build", "cast_build" }
                                        }
                                        input {
                                            placeholder: "Label (e.g. Cargo tests pass)",
                                            value: "{vcheck_label}",
                                            oninput: move |e| vcheck_label.set(e.value()),
                                        }
                                    }
                                    div { class: "tb",
                                        if vcheck_kind() == "command" {
                                            input {
                                                placeholder: "Shell command (e.g. cargo test)",
                                                value: "{vcheck_cmd}",
                                                oninput: move |e| vcheck_cmd.set(e.value()),
                                            }
                                        } else if vcheck_kind() == "artifact_present" {
                                            input {
                                                placeholder: "Artifact kind (e.g. walkthrough)",
                                                value: "{vcheck_cmd}",
                                                oninput: move |e| vcheck_cmd.set(e.value()),
                                            }
                                        }
                                        label { style: "display: inline-flex; align-items: center; gap: 4px; font-size: var(--site-font-tiny);",
                                            input {
                                                r#type: "checkbox",
                                                checked: vcheck_required(),
                                                onchange: move |e| vcheck_required.set(e.checked()),
                                            }
                                            "Required"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn primary sm",
                                            disabled: vcheck_key().trim().is_empty(),
                                            onclick: {
                                                let tr = transport.clone();
                                                let k = tkey.clone();
                                                move |_| {
                                                    let ck = vcheck_key().trim().to_owned();
                                                    if ck.is_empty() { return; }
                                                    let kind = vcheck_kind();
                                                    let lbl = vcheck_label().trim().to_owned();
                                                    let extra = vcheck_cmd().trim().to_owned();
                                                    let req = vcheck_required();
                                                    let config = if kind == "command" && !extra.is_empty() {
                                                        json!({ "command": extra })
                                                    } else if kind == "artifact_present" && !extra.is_empty() {
                                                        json!({ "artifact_kind": extra })
                                                    } else {
                                                        json!({})
                                                    };
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    spawn(async move {
                                                        match tr
                                                            .request_json(
                                                                "POST",
                                                                &format!("/bff/v1/desk/tickets/{k}/checks"),
                                                                Some(json!({
                                                                    "check_key": ck,
                                                                    "kind": kind,
                                                                    "label": if lbl.is_empty() { ck.clone() } else { lbl },
                                                                    "config": config,
                                                                    "required": req,
                                                                })),
                                                            )
                                                            .await
                                                        {
                                                            Ok(_) => {
                                                                vcheck_key.set(String::new());
                                                                vcheck_label.set(String::new());
                                                                vcheck_cmd.set(String::new());
                                                                show_vcheck_add.set(false);
                                                                on_refresh.call(());
                                                                on_flash.call(Flash::success("Added verification check"));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                }
                                            },
                                            "Add Check"
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Linked Issues
                    if !detail.links.is_empty() || show_link_add() {
                        div { class: "jira-section",
                            div { class: "jira-section-head",
                                h4 { "Linked issues" }
                            }
                            div { class: "jira-sub-list",
                                for lk in detail.links {
                                    {
                                        let pk = lk.peer_key.clone();
                                        let lid = lk.id.clone();
                                        let k = tkey.clone();
                                        let tr = transport.clone();
                                        rsx! {
                                            div {
                                                class: "jira-sub-row",
                                                onclick: move |_| on_open_key.call(pk.clone()),
                                                span { class: "chip", "{lk.kind}" }
                                                span { class: "jira-row-key", "{lk.peer_key}" }
                                                span { class: "jira-row-title", "{lk.peer_title}" }
                                                button {
                                                    r#type: "button",
                                                    class: "jira-row-move-btn",
                                                    onclick: move |ev| {
                                                        ev.stop_propagation();
                                                        let tr = tr.clone();
                                                        let k = k.clone();
                                                        let lid = lid.clone();
                                                        spawn(async move {
                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/links/{lid}"), None).await;
                                                            on_refresh.call(());
                                                        });
                                                    },
                                                    "×"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if show_link_add() {
                                div { class: "tb", style: "margin-top: 8px;",
                                    select {
                                        value: "{new_link_kind}",
                                        onchange: move |e| new_link_kind.set(e.value()),
                                        option { value: "blocks", "blocks" }
                                        option { value: "relates_to", "relates to" }
                                        option { value: "duplicates", "duplicates" }
                                        option { value: "discovered_from", "discovered from" }
                                    }
                                    input {
                                        placeholder: "Issue key (e.g. DESK-4)",
                                        value: "{new_link_target}",
                                        oninput: move |e| new_link_target.set(e.value()),
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let tgt = new_link_target();
                                                let kind = new_link_kind();
                                                if tgt.trim().is_empty() { return; }
                                                spawn(async move {
                                                    match tr.request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/tickets/{k}/links"),
                                                        Some(json!({ "target": tgt, "kind": kind })),
                                                    ).await {
                                                        Ok(_) => {
                                                            new_link_target.set(String::new());
                                                            on_refresh.call(());
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Link"
                                    }
                                }
                            }
                        }
                    }

                    // Jira Activity Section: Comments | Attachments | Work log | History
                    div { class: "jira-section",
                        div { class: "jira-activity-head",
                            h4 { "Activity" }
                            span { class: "mute", style: "font-size: var(--site-font-tiny);", "Show:" }
                            for (tid, lbl) in [
                                ("comments", format!("Comments ({})", detail.comments.len())),
                                ("attachments", format!("Attachments ({})", detail.attachments.len())),
                                ("worklogs", format!("Work log ({})", format_minutes(logged))),
                                ("activity", format!("History ({})", detail.activity.len())),
                            ] {
                                button {
                                    r#type: "button",
                                    class: if footer_tab() == tid { "jira-qfilter on" } else { "jira-qfilter" },
                                    onclick: move |_| footer_tab.set(tid.to_owned()),
                                    "{lbl}"
                                }
                            }
                        }

                        if footer_tab() == "attachments" {
                            div { class: "desk-stack",
                                for att in detail.attachments {
                                    {
                                        let is_expired = att.state == "expired";
                                        let is_pinned = att.pinned != 0;
                                        let att_url = format!("/bff/v1/desk/artifacts/{}/download", att.id);
                                        let is_img = !is_expired
                                            && is_image_artifact(&att.content_type, &att.filename);
                                        let (exp_lbl, exp_tone) = format_artifact_expiry(
                                            att.pinned,
                                            &att.state,
                                            att.expires_at.as_deref(),
                                        );
                                        let short_sha: String = att.sha256.chars().take(10).collect();
                                        let aid_pin = att.id.clone();
                                        let aid_del = att.id.clone();
                                        let tr_pin = transport.clone();
                                        let tr_del = transport.clone();
                                        rsx! {
                                            div { class: if is_expired { "desk-comment desk-expired-row" } else { "desk-comment" },
                                                div { class: "desk-comment-head",
                                                    span { class: "chip", "{att.kind}" }
                                                    if is_expired {
                                                        span { class: "desk-check-done", strong { "{att.filename}" } }
                                                    } else {
                                                        a { href: "{att_url}", target: "_blank", strong { "{att.filename}" } }
                                                    }
                                                    Badge { label: exp_lbl, tone: exp_tone }
                                                    span { "{format_bytes(att.size_bytes.max(0) as u64)} · {att.storage_backend}" }
                                                    if !short_sha.is_empty() {
                                                        code { "{short_sha}" }
                                                    }
                                                    div { style: "margin-left: auto; display: inline-flex; gap: 8px; align-items: center;",
                                                        if !is_expired {
                                                            button {
                                                                r#type: "button",
                                                                class: "jira-link-btn",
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
                                                                            Ok(_) => on_refresh.call(()),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    });
                                                                },
                                                                if is_pinned { "Unpin" } else { "Pin" }
                                                            }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            onclick: move |_| {
                                                                let tr = tr_del.clone();
                                                                let aid = aid_del.clone();
                                                                spawn(async move {
                                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/artifacts/{aid}"), None).await;
                                                                    on_refresh.call(());
                                                                });
                                                            },
                                                            "Delete"
                                                        }
                                                    }
                                                }
                                                if is_img {
                                                    a { href: "{att_url}", target: "_blank",
                                                        img { src: "{att_url}", style: "max-width: 100%; max-height: 220px; border-radius: var(--site-radius-small);" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "tb",
                                    select {
                                        class: "jira-filter-sel",
                                        aria_label: "Artifact kind",
                                        value: "{upload_kind}",
                                        onchange: move |e| {
                                            let k = e.value();
                                            upload_pinned.set(matches!(k.as_str(), "plan_spec" | "walkthrough"));
                                            upload_kind.set(k);
                                        },
                                        for k in ["attachment", "screenshot", "log", "diff", "walkthrough", "test_report", "plan_spec"] {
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
                                    input {
                                        r#type: "file",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |ev| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let kind = upload_kind();
                                                let pin_str = if upload_pinned() { "true" } else { "false" }.to_owned();
                                                spawn(async move {
                                                    let files = ev.files();
                                                    if let Some(file) = files.into_iter().next() {
                                                        let fname = file.name();
                                                        if let Ok(bytes) = file.read_bytes().await {
                                                            match tr.upload_multipart(
                                                                &format!("/bff/v1/desk/tickets/{k}/attachments"),
                                                                vec![
                                                                    ("kind".into(), kind),
                                                                    ("pinned".into(), pin_str),
                                                                ],
                                                                "file",
                                                                &fname,
                                                                bytes.to_vec(),
                                                            ).await {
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
                        } else if footer_tab() == "worklogs" {
                            div { class: "desk-stack",
                                if orig > 0 {
                                    div { class: "desk-progress-row",
                                        div { class: "meter", style: "flex: 1;", i { style: "width: {time_pct}%;" } }
                                        span { "{format_minutes(logged)} logged / {format_minutes(orig)} estimated" }
                                    }
                                }
                                for wl in detail.worklogs {
                                    {
                                        let wid = wl.id.clone();
                                        let k = tkey.clone();
                                        let tr = transport.clone();
                                        rsx! {
                                            div { class: "desk-check-row",
                                                UserAvatar { name: wl.author.clone(), size: 22 }
                                                strong { "{wl.author}" }
                                                span { class: "chip", "{format_minutes(wl.minutes)}" }
                                                span { style: "flex: 1;", "{wl.note}" }
                                                span { class: "mute", "{wl.logged_at}" }
                                                button {
                                                    r#type: "button",
                                                    class: "jira-row-move-btn",
                                                    onclick: move |_| {
                                                        let tr = tr.clone();
                                                        let k = k.clone();
                                                        let wid = wid.clone();
                                                        spawn(async move {
                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/worklogs/{wid}"), None).await;
                                                            on_refresh.call(());
                                                        });
                                                    },
                                                    "×"
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "tb",
                                    input { style: "max-width: 84px;", placeholder: "Mins", value: "{wl_mins}", oninput: move |e| wl_mins.set(e.value()) }
                                    input { placeholder: "Work description…", value: "{wl_note}", oninput: move |e| wl_note.set(e.value()) }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let mins: i64 = wl_mins().trim().parse().unwrap_or(0);
                                                let note = wl_note();
                                                if mins <= 0 { return; }
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/worklogs"), Some(json!({ "minutes": mins, "note": note }))).await {
                                                        Ok(_) => {
                                                            wl_note.set(String::new());
                                                            on_refresh.call(());
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Log time"
                                    }
                                }
                            }
                        } else if footer_tab() == "activity" {
                            div {
                                for act in detail.activity {
                                    div { class: "desk-check-row",
                                        UserAvatar { name: act.actor.clone(), size: 20 }
                                        strong { "{act.actor}" }
                                        span { class: "chip", "{act.action}" }
                                        span { class: "mute", style: "flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{act.detail_json}" }
                                        span { class: "mute", style: "font-size: var(--site-font-tiny);", "{act.created_at}" }
                                    }
                                }
                            }
                        } else {
                            div { class: "jira-comments",
                                // Jira Comment Composer with user avatar on left
                                div { class: "jira-comment-compose",
                                    UserAvatar { name: if user.is_empty() { "me".into() } else { user.clone() }, size: 28 }
                                    div { style: "flex: 1; display: flex; flex-direction: column; gap: 8px;",
                                        textarea {
                                            rows: 3,
                                            placeholder: "Add a comment… (Markdown & @mentions supported)",
                                            value: "{new_comment}",
                                            oninput: move |e| new_comment.set(e.value()),
                                        }
                                        if !new_comment().trim().is_empty() {
                                            div { class: "actions",
                                                button {
                                                    r#type: "button",
                                                    class: "btn primary sm",
                                                    onclick: {
                                                        let tr = transport.clone();
                                                        let k = tkey.clone();
                                                        move |_| {
                                                            let tr = tr.clone();
                                                            let k = k.clone();
                                                            let body_md = new_comment();
                                                            if body_md.trim().is_empty() { return; }
                                                            spawn(async move {
                                                                match tr.request_json(
                                                                    "POST",
                                                                    &format!("/bff/v1/desk/tickets/{k}/comments"),
                                                                    Some(json!({ "body_md": body_md })),
                                                                ).await {
                                                                    Ok(_) => {
                                                                        new_comment.set(String::new());
                                                                        on_refresh.call(());
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                            });
                                                        }
                                                    },
                                                    "Save"
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "btn ghost sm",
                                                    onclick: move |_| new_comment.set(String::new()),
                                                    "Cancel"
                                                }
                                            }
                                        }
                                    }
                                }

                                for cm in detail.comments {
                                    {
                                        let cid = cm.id.clone();
                                        let cid_ed = cm.id.clone();
                                        let cid_save = cm.id.clone();
                                        let cid_del = cm.id.clone();
                                        let body_ed = cm.body_md.clone();
                                        let is_editing = editing_comment_id().as_deref() == Some(cm.id.as_str());
                                        let tr_save = transport.clone();
                                        let tr_del = transport.clone();
                                        let k_save = tkey.clone();
                                        let k_del = tkey.clone();
                                        rsx! {
                                            div { class: "jira-comment-item",
                                                UserAvatar { name: cm.author.clone(), size: 28 }
                                                div { class: "jira-comment-body",
                                                    div { class: "desk-comment-head",
                                                        strong { style: "color: var(--fg);", "{cm.author}" }
                                                        span { "{cm.created_at}" }
                                                        if cm.edited != 0 { span { "(edited)" } }
                                                    }
                                                    if is_editing {
                                                        textarea {
                                                            rows: 3,
                                                            value: "{editing_comment_body}",
                                                            oninput: move |e| editing_comment_body.set(e.value()),
                                                        }
                                                        div { class: "tb",
                                                            button {
                                                                r#type: "button",
                                                                class: "btn primary sm",
                                                                onclick: move |_| {
                                                                    let tr = tr_save.clone();
                                                                    let k = k_save.clone();
                                                                    let cid = cid_save.clone();
                                                                    let b = editing_comment_body();
                                                                    spawn(async move {
                                                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}/comments/{cid}"), Some(json!({ "body_md": b }))).await;
                                                                        editing_comment_id.set(None);
                                                                        on_refresh.call(());
                                                                    });
                                                                },
                                                                "Save"
                                                            }
                                                            button {
                                                                r#type: "button",
                                                                class: "btn ghost sm",
                                                                onclick: move |_| editing_comment_id.set(None),
                                                                "Cancel"
                                                            }
                                                        }
                                                    } else {
                                                        div { class: "desk-md",
                                                            MarkdownView { text: cm.body_md.clone() }
                                                        }
                                                    }
                                                    div { class: "jira-comment-foot",
                                                        for emo in ["👍", "🚀", "👀", "❤️"] {
                                                            {
                                                                let count = cm.reactions.iter().find(|r| r.emoji == emo).map(|r| r.count).unwrap_or(0);
                                                                let tr_r = transport.clone();
                                                                let k_r = tkey.clone();
                                                                let cid_r = cid.clone();
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: if count > 0 { "jira-react on" } else { "jira-react" },
                                                                        onclick: move |_| {
                                                                            let tr = tr_r.clone();
                                                                            let k = k_r.clone();
                                                                            let cid = cid_r.clone();
                                                                            spawn(async move {
                                                                                let _ = tr.request_json(
                                                                                    "POST",
                                                                                    &format!("/bff/v1/desk/tickets/{k}/comments/{cid}/reactions"),
                                                                                    Some(json!({ "emoji": emo })),
                                                                                ).await;
                                                                                on_refresh.call(());
                                                                            });
                                                                        },
                                                                        if count > 0 { "{emo} {count}" } else { "{emo}" }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            onclick: move |_| {
                                                                editing_comment_id.set(Some(cid_ed.clone()));
                                                                editing_comment_body.set(body_ed.clone());
                                                            },
                                                            "Edit"
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "jira-link-btn",
                                                            onclick: move |_| {
                                                                let tr = tr_del.clone();
                                                                let k = k_del.clone();
                                                                let cid = cid_del.clone();
                                                                spawn(async move {
                                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/comments/{cid}"), None).await;
                                                                    on_refresh.call(());
                                                                });
                                                            },
                                                            "Delete"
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

                // Right Column: Prominent Status Dropdown + Collapsible Details & Development cards
                aside { class: "jira-issue-side",
                    div { class: "jira-status-row",
                        StatusDropdown {
                            transport: transport.clone(),
                            ticket_key: tkey.clone(),
                            state_slug: t.state_slug.clone(),
                            state_category: t.state_category.clone(),
                            states: states.clone(),
                            large: true,
                            on_refresh,
                            on_flash,
                        }
                        if let Some(ref res) = t.resolution {
                            if !res.trim().is_empty() {
                                span { class: "jira-res-badge", "✓ {res}" }
                            }
                        }
                    }

                    // Collapsible Jira Details Panel
                    div { class: "jira-side-card",
                        button {
                            r#type: "button",
                            class: "jira-side-card-head",
                            onclick: move |_| details_open.set(!details_open()),
                            strong { "Details" }
                            span { class: if details_open() { "jira-chev open" } else { "jira-chev" }, "▸" }
                        }
                        if details_open() {
                            div { class: "jira-details-grid",
                                span { class: "jira-dt", "Assignee" }
                                div { class: "jira-dd",
                                    div { class: "jira-inline-field",
                                        if !edit_assignee().trim().is_empty() {
                                            UserAvatar { name: edit_assignee(), size: 22 }
                                        }
                                        input {
                                            placeholder: "Unassigned",
                                            value: "{edit_assignee}",
                                            oninput: move |e| edit_assignee.set(e.value()),
                                        }
                                    }
                                    if !user.is_empty() && edit_assignee().trim() != user {
                                        button {
                                            r#type: "button",
                                            class: "jira-link-btn",
                                            onclick: {
                                                let u = user.clone();
                                                let tr = transport.clone();
                                                let k = tkey.clone();
                                                move |_| {
                                                    edit_assignee.set(u.clone());
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let u = u.clone();
                                                    spawn(async move {
                                                        match tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "assignee": u }))).await {
                                                            Ok(_) => on_refresh.call(()),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                }
                                            },
                                            "Assign to me"
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Priority" }
                                div { class: "jira-dd jira-inline-field",
                                    PriorityIcon { priority: t.priority.clone(), size: 15 }
                                    select {
                                        value: "{t.priority}",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |e| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let val = e.value();
                                                spawn(async move {
                                                    match tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "priority": val }))).await {
                                                        Ok(_) => on_refresh.call(()),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        for (p, lbl) in [("urgent", "Highest"), ("high", "High"), ("medium", "Medium"), ("low", "Low"), ("none", "None")] {
                                            option { value: "{p}", selected: p == t.priority, "{lbl}" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Type" }
                                div { class: "jira-dd jira-inline-field",
                                    IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                    select {
                                        value: "{t.kind}",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |e| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let val = e.value();
                                                spawn(async move {
                                                    match tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "kind": val }))).await {
                                                        Ok(_) => on_refresh.call(()),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        for (kd, lbl) in [
                                            ("plan", "Plan"),
                                            ("task", "Task"),
                                            ("todo", "Todo"),
                                            ("gap", "Gap"),
                                            ("story", "Story"),
                                            ("bug", "Bug"),
                                            ("epic", "Epic"),
                                            ("incident", "Incident"),
                                            ("chore", "Chore"),
                                        ] {
                                            option { value: "{kd}", selected: kd == t.kind, "{lbl}" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Sprint" }
                                div { class: "jira-dd",
                                    select {
                                        value: "{t.cycle_id.clone().unwrap_or_default()}",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |e| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let val = e.value();
                                                spawn(async move {
                                                    let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "cycle_id": if val.is_empty() { Value::Null } else { json!(val) } }))).await;
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        option { value: "", selected: t.cycle_id.is_none(), "Backlog" }
                                        for c in cycles {
                                            option { value: "{c.cycle.id}", selected: t.cycle_id.as_deref() == Some(c.cycle.id.as_str()), "{c.cycle.name}" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Fix Version" }
                                div { class: "jira-dd",
                                    select {
                                        value: "{t.milestone_id.clone().unwrap_or_default()}",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |e| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let val = e.value();
                                                spawn(async move {
                                                    let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "milestone_id": if val.is_empty() { Value::Null } else { json!(val) } }))).await;
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        option { value: "", selected: t.milestone_id.is_none(), "None" }
                                        for m in milestones {
                                            option { value: "{m.milestone.id}", selected: t.milestone_id.as_deref() == Some(m.milestone.id.as_str()), "{m.milestone.name}" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Labels" }
                                div { class: "jira-dd",
                                    input { placeholder: "comma separated", value: "{edit_labels}", oninput: move |e| edit_labels.set(e.value()) }
                                }

                                span { class: "jira-dt", "Story points" }
                                div { class: "jira-dd",
                                    input { placeholder: "None", value: "{edit_pts}", oninput: move |e| edit_pts.set(e.value()) }
                                }

                                span { class: "jira-dt", "Time tracking" }
                                div { class: "jira-dd",
                                    if orig > 0 || logged > 0 {
                                        div { class: "meter", style: "margin-bottom: 4px;", i { style: "width: {time_pct}%;" } }
                                        span { class: "mute", style: "font-size: var(--site-font-tiny);", "{format_minutes(logged)} logged / {format_minutes(orig)} est" }
                                    }
                                    input { placeholder: "Original est (mins)", value: "{edit_orig_mins}", oninput: move |e| edit_orig_mins.set(e.value()) }
                                }

                                span { class: "jira-dt", "Start date" }
                                div { class: "jira-dd",
                                    input { placeholder: "YYYY-MM-DD", value: "{edit_start}", oninput: move |e| edit_start.set(e.value()) }
                                }

                                span { class: "jira-dt", "Due date" }
                                div { class: "jira-dd",
                                    input { placeholder: "YYYY-MM-DD", value: "{edit_due}", oninput: move |e| edit_due.set(e.value()) }
                                }

                                span { class: "jira-dt", "Parent" }
                                div { class: "jira-dd",
                                    input { placeholder: "e.g. DESK-1", value: "{edit_parent}", oninput: move |e| edit_parent.set(e.value()) }
                                }

                                span { class: "jira-dt", "Resolution" }
                                div { class: "jira-dd",
                                    input { placeholder: "Unresolved", value: "{edit_res}", oninput: move |e| edit_res.set(e.value()) }
                                }

                                if let Some(ref cr) = t.close_reason {
                                    if !cr.trim().is_empty() {
                                        span { class: "jira-dt", "Close reason" }
                                        div { class: "jira-dd",
                                            span { class: "mute", "{cr}" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Target files" }
                                div { class: "jira-dd",
                                    input { placeholder: "comma separated paths/globs", value: "{edit_target_files}", oninput: move |e| edit_target_files.set(e.value()) }
                                }

                                span { class: "jira-dt", "Conflict group" }
                                div { class: "jira-dd",
                                    input { placeholder: "optional mutex group", value: "{edit_conflict_group}", oninput: move |e| edit_conflict_group.set(e.value()) }
                                }

                                span { class: "jira-dt", "Acceptance" }
                                div { class: "jira-dd",
                                    textarea {
                                        rows: 3,
                                        placeholder: "One criterion per line",
                                        value: "{edit_acceptance}",
                                        oninput: move |e| edit_acceptance.set(e.value()),
                                    }
                                }

                                if t.kind == "plan" || t.goal_text.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                                    span { class: "jira-dt", "Goal" }
                                    div { class: "jira-dd",
                                        input { placeholder: "Verifiable plan goal", value: "{edit_goal_text}", oninput: move |e| edit_goal_text.set(e.value()) }
                                    }
                                }

                                if t.kind == "plan" {
                                    span { class: "jira-dt", "Horizon" }
                                    div { class: "jira-dd",
                                        select {
                                            value: "{edit_plan_horizon}",
                                            onchange: move |e| edit_plan_horizon.set(e.value()),
                                            option { value: "short_term", "Short-term" }
                                            option { value: "long_term", "Long-term" }
                                            option { value: "milestone", "Milestone" }
                                            option { value: "sprint", "Sprint" }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Reporter" }
                                div { class: "jira-dd jira-inline-field",
                                    UserAvatar { name: t.reporter.clone(), size: 20 }
                                    span { "{t.reporter}" }
                                }

                                if !project_components.is_empty() {
                                    span { class: "jira-dt", "Components" }
                                    div { class: "jira-dd", style: "display: flex; flex-wrap: wrap; gap: 4px;",
                                        for comp in project_components {
                                            {
                                                let has = t.components.iter().any(|c| c.id == comp.id);
                                                let cur_names: Vec<String> = t.components.iter().map(|c| c.name.clone()).collect();
                                                let cname = comp.name.clone();
                                                let tr = transport.clone();
                                                let k = tkey.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: if has { "jira-qfilter on" } else { "jira-qfilter" },
                                                        onclick: move |_| {
                                                            let tr = tr.clone();
                                                            let k = k.clone();
                                                            let mut next = cur_names.clone();
                                                            if has { next.retain(|n| n != &cname); } else { next.push(cname.clone()); }
                                                            spawn(async move {
                                                                let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "components": next }))).await;
                                                                on_refresh.call(());
                                                            });
                                                        },
                                                        "{comp.name}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                for cf in project_fields {
                                    {
                                        let cur_val = detail
                                            .custom_fields
                                            .iter()
                                            .find(|v| v.field_id == cf.id)
                                            .map(|v| match &v.value {
                                                Value::String(s) => s.clone(),
                                                other => other.to_string(),
                                            })
                                            .unwrap_or_default();
                                        let opts: Vec<String> = serde_json::from_str(&cf.options_json).unwrap_or_default();
                                        let slug = cf.slug.clone();
                                        let ft = cf.field_type.clone();
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        rsx! {
                                            span { class: "jira-dt", "{cf.name}" }
                                            div { class: "jira-dd",
                                                if cf.field_type == "select" && !opts.is_empty() {
                                                    select {
                                                        value: "{cur_val}",
                                                        onchange: move |e| {
                                                            let tr = tr.clone();
                                                            let k = k.clone();
                                                            let slug = slug.clone();
                                                            let val = e.value();
                                                            spawn(async move {
                                                                let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "custom_fields": { slug: val } }))).await;
                                                                on_refresh.call(());
                                                            });
                                                        },
                                                        option { value: "", selected: cur_val.is_empty(), "(unset)" }
                                                        for o in opts { option { value: "{o}", selected: o == cur_val, "{o}" } }
                                                    }
                                                } else {
                                                    input {
                                                        value: "{cur_val}",
                                                        placeholder: "{cf.field_type}",
                                                        onchange: move |e| {
                                                            let tr = tr.clone();
                                                            let k = k.clone();
                                                            let slug = slug.clone();
                                                            let raw = e.value();
                                                            let parsed = if ft == "number" {
                                                                raw.parse::<f64>().map(Value::from).unwrap_or(Value::String(raw))
                                                            } else if ft == "bool" {
                                                                Value::Bool(raw == "true")
                                                            } else {
                                                                Value::String(raw)
                                                            };
                                                            spawn(async move {
                                                                let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "custom_fields": { slug: parsed } }))).await;
                                                                on_refresh.call(());
                                                            });
                                                        },
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                span { class: "jira-dt", "Security" }
                                div { class: "jira-dd",
                                    select {
                                        value: "{t.security_level}",
                                        onchange: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |e| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let val = e.value();
                                                spawn(async move {
                                                    let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "security_level": val }))).await;
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        option { value: "default", selected: t.security_level != "restricted", "Default" }
                                        option { value: "restricted", selected: t.security_level == "restricted", "Restricted" }
                                    }
                                }

                                div { style: "grid-column: 1 / -1; padding-top: 6px;",
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        style: "width: 100%;",
                                        onclick: {
                                            let tr = transport.clone();
                                            let k = tkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let a = edit_assignee();
                                                let r = edit_res();
                                                let pts: Option<f64> = edit_pts().trim().parse().ok();
                                                let mins: Option<i64> = edit_orig_mins().trim().parse().ok();
                                                let sd = edit_start();
                                                let dd = edit_due();
                                                let par = edit_parent();
                                                let lbls: Vec<String> = edit_labels()
                                                    .split(',')
                                                    .map(|s| s.trim().to_owned())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                let tfiles: Vec<String> = edit_target_files()
                                                    .split(',')
                                                    .map(|s| s.trim().to_owned())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                let cg = edit_conflict_group();
                                                let acc: Vec<String> = edit_acceptance()
                                                    .lines()
                                                    .map(|s| s.trim().to_owned())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                let goal = edit_goal_text();
                                                let horizon = edit_plan_horizon();
                                                let is_plan = t.kind == "plan";
                                                spawn(async move {
                                                    let mut patch = serde_json::Map::new();
                                                    patch.insert("assignee".into(), if a.trim().is_empty() { Value::Null } else { json!(a.trim()) });
                                                    patch.insert("resolution".into(), if r.trim().is_empty() { Value::Null } else { json!(r.trim()) });
                                                    patch.insert("estimate_points".into(), json!(pts));
                                                    patch.insert("original_estimate_minutes".into(), json!(mins));
                                                    patch.insert("start_date".into(), if sd.trim().is_empty() { Value::Null } else { json!(sd.trim()) });
                                                    patch.insert("due_at".into(), if dd.trim().is_empty() { Value::Null } else { json!(dd.trim()) });
                                                    patch.insert("labels".into(), json!(lbls));
                                                    patch.insert("target_files".into(), json!(tfiles));
                                                    patch.insert("conflict_group".into(), if cg.trim().is_empty() { Value::Null } else { json!(cg.trim()) });
                                                    patch.insert("acceptance".into(), json!(acc));
                                                    if is_plan || !goal.trim().is_empty() {
                                                        patch.insert("goal_text".into(), if goal.trim().is_empty() { Value::Null } else { json!(goal.trim()) });
                                                    }
                                                    if is_plan {
                                                        patch.insert("plan_horizon".into(), json!(horizon));
                                                    }
                                                    patch.insert("parent".into(), if par.trim().is_empty() { Value::Null } else { json!(par.trim()) });
                                                    match tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(Value::Object(patch))).await {
                                                        Ok(_) => {
                                                            on_refresh.call(());
                                                            on_flash.call(Flash::success("Updated issue details"));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Save details"
                                    }
                                }
                            }
                        }
                    }

                    // Agent Handoff Panel
                    div { class: "jira-side-card",
                        div { class: "jira-side-card-head",
                            strong { "Agent Handoff" }
                        }
                        div { class: "jira-side-card-body",
                            input {
                                placeholder: "Hand off to agent or user (e.g. agent15)",
                                value: "{handoff_to}",
                                oninput: move |e| handoff_to.set(e.value()),
                            }
                            input {
                                placeholder: "Optional handoff note…",
                                value: "{handoff_note}",
                                oninput: move |e| handoff_note.set(e.value()),
                            }
                            button {
                                r#type: "button",
                                class: "btn ghost sm",
                                disabled: handoff_to().trim().is_empty(),
                                onclick: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let to = handoff_to().trim().to_owned();
                                        if to.is_empty() {
                                            return;
                                        }
                                        let note = handoff_note().trim().to_owned();
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        spawn(async move {
                                            match tr
                                                .request_json(
                                                    "POST",
                                                    &format!("/bff/v1/desk/tickets/{k}/handoff"),
                                                    Some(json!({ "to": to, "note": note })),
                                                )
                                                .await
                                            {
                                                Ok(_) => {
                                                    handoff_to.set(String::new());
                                                    handoff_note.set(String::new());
                                                    on_refresh.call(());
                                                    on_flash.call(Flash::success(format!("Handed off {k} to {to}")));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Hand off ticket"
                            }
                        }
                    }

                    // Collapsible Jira Development Panel
                    div { class: "jira-side-card",
                        button {
                            r#type: "button",
                            class: "jira-side-card-head",
                            onclick: move |_| dev_open.set(!dev_open()),
                            strong { "Development" }
                            span { class: if dev_open() { "jira-chev open" } else { "jira-chev" }, "▸" }
                        }
                        if dev_open() {
                            div { class: "jira-side-card-body",
                                div { class: "jira-dev-branch",
                                    code { "{git_cmd}" }
                                    CopyButton { text: git_cmd.clone(), title: "Copy git branch command".to_owned() }
                                }
                                if detail.dev_links.is_empty() {
                                    span { class: "mute", style: "font-size: var(--site-font-tiny);",
                                        "Include {t.key_text} in a commit or PR to link Veco & Cast builds."
                                    }
                                } else {
                                    div { style: "display: flex; flex-direction: column; gap: 6px;",
                                        for dl in detail.dev_links {
                                            if !dl.url.is_empty() {
                                                a { class: dev_link_class(&dl.status), href: "{dl.url}", target: "_blank",
                                                    strong { "{dl.provider}/{dl.kind}" }
                                                    span { "{dl.status}" }
                                                    span { style: "overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{dl.title}" }
                                                }
                                            } else {
                                                span { class: dev_link_class(&dl.status),
                                                    strong { "{dl.provider}/{dl.kind}" }
                                                    span { "{dl.status}" }
                                                    span { "{dl.title}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Footer metadata + Move Project + Delete
                    div { class: "jira-side-foot",
                        span { class: "mute", "Created {t.created_at}" }
                        span { class: "mute", "Updated {t.updated_at}" }
                        if all_projects.len() > 1 {
                            div { style: "display: flex; gap: 6px; margin-top: 6px;",
                                select {
                                    style: "flex: 1;",
                                    value: "{move_proj_target}",
                                    onchange: move |e| move_proj_target.set(e.value()),
                                    option { value: "", "Move to project…" }
                                    for p in all_projects {
                                        if p.key != t.project_key {
                                            option { value: "{p.key}", "{p.key} — {p.name}" }
                                        }
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: "btn ghost sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
                                            let tgt = move_proj_target();
                                            if tgt.is_empty() { return; }
                                            spawn(async move {
                                                match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/move-project"), Some(json!({ "target_project": tgt }))).await {
                                                    Ok(v) => {
                                                        let nk = v["key_text"].as_str().unwrap_or("").to_owned();
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success(format!("Moved to {nk}")));
                                                        if !nk.is_empty() { on_open_key.call(nk); }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Move"
                                }
                            }
                        }
                        div { style: "margin-top: 8px;",
                            ConfirmButton {
                                label: "Delete issue".to_owned(),
                                class: "danger small".to_owned(),
                                on_confirm: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        spawn(async move {
                                            match tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}"), None).await {
                                                Ok(_) => {
                                                    on_close.call(());
                                                    on_refresh.call(());
                                                    on_flash.call(Flash::success(format!("Deleted {k}")));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                            }
                        }
                    }
                }
            }
        }
    };

    if mode == IssueViewMode::Modal {
        rsx! {
            div {
                class: "jira-modal-backdrop",
                onclick: move |_| on_close.call(()),
                {inner}
            }
        }
    } else {
        inner
    }
}

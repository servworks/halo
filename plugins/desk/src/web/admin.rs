//! List (bulk actions), Triage, Inbox, and Project Settings (Git accounts, storage, workflow, automation, RBAC).

use crate::{
    protocol::{
        GitAccount, NotificationItem, ProjectArtifactsResponse, ProjectDetail, ServerSshKeyInfo,
        TicketSummary, WorkflowState,
    },
    web::jira::{IssueTypeIcon, PriorityIcon, StatusDropdown, UserAvatar, dev_link_class},
};
use dioxus::prelude::*;
use halo_core::{HaloTransport, format::format_bytes};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[component]
pub fn ListView(
    transport: BrowserTransport,
    project: String,
    tickets: Vec<TicketSummary>,
    states: Vec<WorkflowState>,
    mut selected_keys: Signal<BTreeSet<String>>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut bulk_state = use_signal(String::new);
    let mut bulk_prio = use_signal(String::new);
    let mut quick_title = use_signal(String::new);
    let mut quick_kind = use_signal(|| "task".to_owned());
    let sel_count = selected_keys().len();
    let total = tickets.len();

    rsx! {
        div { class: "jira-list-box",
            if sel_count > 0 {
                div { class: "jira-bulk-bar",
                    strong { "{sel_count} selected" }
                    select {
                        value: "{bulk_state}",
                        onchange: move |e| bulk_state.set(e.value()),
                        option { value: "", "Change status…" }
                        for s in &states { option { value: "{s.slug}", "{s.name}" } }
                    }
                    select {
                        value: "{bulk_prio}",
                        onchange: move |e| bulk_prio.set(e.value()),
                        option { value: "", "Change priority…" }
                        for (p, lbl) in [("urgent", "Highest"), ("high", "High"), ("medium", "Medium"), ("low", "Low"), ("none", "None")] {
                            option { value: "{p}", "{lbl}" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: {
                            let tr = transport.clone();
                            move |_| {
                                let tr = tr.clone();
                                let keys: Vec<String> = selected_keys().into_iter().collect();
                                let st = bulk_state();
                                let pr = bulk_prio();
                                if st.is_empty() && pr.is_empty() { return; }
                                spawn(async move {
                                    let mut body = serde_json::Map::new();
                                    body.insert("tickets".into(), json!(keys));
                                    if !st.is_empty() { body.insert("state".into(), json!(st)); }
                                    if !pr.is_empty() { body.insert("priority".into(), json!(pr)); }
                                    match tr.request_json("POST", "/bff/v1/desk/tickets/bulk", Some(Value::Object(body))).await {
                                        Ok(_) => {
                                            selected_keys.set(BTreeSet::new());
                                            bulk_state.set(String::new());
                                            bulk_prio.set(String::new());
                                            on_refresh.call(());
                                            on_flash.call(Flash::success("Bulk update applied"));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Apply"
                    }
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: move |_| selected_keys.set(BTreeSet::new()),
                        "Clear"
                    }
                }
            }
            if tickets.is_empty() {
                div { style: "padding: var(--s5);",
                    EmptyState {
                        icon: "filter".to_owned(),
                        title: "No issues match the current filter".to_owned(),
                        hint: "Adjust your query or create an issue below.".to_owned(),
                    }
                }
            } else {
                div { style: "overflow-x: auto;",
                    table { class: "record-table jira-table",
                        thead {
                            tr {
                                th { style: "width: 34px;", "" }
                                th { style: "width: 38px;", "Type" }
                                th { style: "width: 96px;", "Key" }
                                th { "Summary" }
                                th { style: "width: 146px;", "Status" }
                                th { style: "width: 44px;", "P" }
                                th { style: "width: 130px;", "Assignee" }
                                th { style: "width: 68px;", "Pts" }
                                th { style: "width: 108px;", "Due date" }
                                th { "Development" }
                            }
                        }
                        tbody {
                            for t in tickets {
                                {
                                    let k_chk = t.key_text.clone();
                                    let k_row = t.key_text.clone();
                                    let checked = selected_keys().contains(&t.key_text);
                                    let is_done = t.state_category == "completed";
                                    rsx! {
                                        tr {
                                            class: "open-row",
                                            onclick: move |_| on_open.call(k_row.clone()),
                                            td {
                                                onclick: move |e| e.stop_propagation(),
                                                input {
                                                    r#type: "checkbox",
                                                    checked,
                                                    onchange: move |_| {
                                                        let mut next = selected_keys();
                                                        if next.contains(&k_chk) { next.remove(&k_chk); } else { next.insert(k_chk.clone()); }
                                                        selected_keys.set(next);
                                                    },
                                                }
                                            }
                                            td { "data-label": "Type",
                                                IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                                            }
                                            td { "data-label": "Key",
                                                span { class: if is_done { "jira-row-key done" } else { "jira-row-key" }, "{t.key_text}" }
                                            }
                                            td { "data-label": "Summary",
                                                strong { style: "font-weight: 500;", "{t.title}" }
                                            }
                                            td { "data-label": "Status",
                                                onclick: move |e| e.stop_propagation(),
                                                StatusDropdown {
                                                    transport: transport.clone(),
                                                    ticket_key: t.key_text.clone(),
                                                    state_slug: t.state_slug.clone(),
                                                    state_category: t.state_category.clone(),
                                                    states: states.clone(),
                                                    on_refresh,
                                                    on_flash,
                                                }
                                            }
                                            td { "data-label": "Priority",
                                                PriorityIcon { priority: t.priority.clone(), size: 15 }
                                            }
                                            td { "data-label": "Assignee",
                                                div { style: "display: flex; flex-direction: column; gap: 3px;",
                                                    if let Some(ref a) = t.assignee {
                                                        span { class: "jira-inline-field",
                                                            UserAvatar { name: a.clone(), size: 22 }
                                                            span { "{a}" }
                                                        }
                                                    } else {
                                                        span { class: "mute", "Unassigned" }
                                                    }
                                                    if crate::web::jira::is_lease_active(t.claim_expires_at.as_deref()) {
                                                        span {
                                                            class: "desk-lease-pill compact",
                                                            span { class: "desk-lease-dot" }
                                                            "{t.claim_agent_id.as_deref().or(t.claimed_by.as_deref()).unwrap_or(\"agent\")}"
                                                        }
                                                    }
                                                }
                                            }
                                            td { "data-label": "Points",
                                                if let Some(pts) = t.estimate_points {
                                                    span { class: "jira-pts-pill", "{pts}" }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td { "data-label": "Due",
                                                span { class: "mute", "{t.due_at.clone().unwrap_or_else(|| \"—\".into())}" }
                                            }
                                            td { "data-label": "Dev",
                                                div { style: "display: inline-flex; gap: 4px; flex-wrap: wrap;",
                                                    for dl in t.dev_links.iter().take(2) {
                                                        span { class: dev_link_class(&dl.status), "{dl.provider}:{dl.status}" }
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

            // Jira bottom "+ Create" inline spreadsheet row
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
                    placeholder: "+ Create issue ({total} total)…",
                    value: "{quick_title}",
                    oninput: move |e| quick_title.set(e.value()),
                }
                button {
                    r#type: "button",
                    class: "btn primary sm",
                    disabled: quick_title().trim().is_empty(),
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
                                    Some(json!({ "project": proj, "title": title, "kind": kd })),
                                ).await {
                                    Ok(_) => {
                                        quick_title.set(String::new());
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

#[component]
pub fn TriageView(
    transport: BrowserTransport,
    items: Vec<TicketSummary>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    rsx! {
        section { class: "set",
            h3 {
                "Triage Queue"
                span { class: "note", "{items.len()} incoming" }
            }
            if items.is_empty() {
                div {
                    EmptyState {
                        icon: "check".to_owned(),
                        title: "Triage queue is clear".to_owned(),
                        hint: "Incoming intake submissions and unreviewed tickets appear here.".to_owned(),
                    }
                }
            } else {
                div { class: "box", style: "border: 0; border-radius: 0;",
                    for t in items {
                        {
                            let k_open = t.key_text.clone();
                            let k_acc = t.key_text.clone();
                            let k_snz = t.key_text.clone();
                            let k_dec = t.key_text.clone();
                            let tr1 = transport.clone();
                            let tr2 = transport.clone();
                            let tr3 = transport.clone();
                            rsx! {
                                div { class: "it",
                                    div { class: "main", style: "cursor: pointer;", onclick: move |_| on_open.call(k_open.clone()),
                                        div { class: "ttl row",
                                            span { class: "desk-card-key", "{t.key_text}" }
                                            strong { "{t.title}" }
                                            span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                        }
                                        div { class: "sub",
                                            span { "Reported by {t.reporter}" }
                                            span { "· {t.kind}" }
                                        }
                                    }
                                    div { class: "aside",
                                        button {
                                            r#type: "button",
                                            class: "btn primary sm",
                                            onclick: move |_| {
                                                let tr = tr1.clone();
                                                let k = k_acc.clone();
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/accept"), Some(json!({}))).await {
                                                        Ok(_) => {
                                                            on_refresh.call(());
                                                            on_flash.call(Flash::success(format!("Accepted {k}")));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            },
                                            "Accept"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn ghost sm",
                                            onclick: move |_| {
                                                let tr = tr2.clone();
                                                let k = k_snz.clone();
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/snooze"), Some(json!({}))).await {
                                                        Ok(_) => on_refresh.call(()),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            },
                                            "Snooze 3d"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn ghost sm",
                                            onclick: move |_| {
                                                let tr = tr3.clone();
                                                let k = k_dec.clone();
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/decline"), Some(json!({}))).await {
                                                        Ok(_) => on_refresh.call(()),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            },
                                            "Decline"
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
pub fn InboxView(
    transport: BrowserTransport,
    items: Vec<NotificationItem>,
    unread_count: usize,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    rsx! {
        section { class: "set",
            h3 {
                "Notifications"
                span { class: "note", "{unread_count} unread" }
                if unread_count > 0 {
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        style: "margin-left: auto;",
                        onclick: {
                            let tr = transport.clone();
                            move |_| {
                                let tr = tr.clone();
                                spawn(async move {
                                    match tr.request_json("POST", "/bff/v1/desk/inbox/read-all", None).await {
                                        Ok(_) => on_refresh.call(()),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Mark All Read"
                    }
                }
            }
            if items.is_empty() {
                div {
                    EmptyState {
                        icon: "comment".to_owned(),
                        title: "No notifications".to_owned(),
                        hint: "Mentions, assignments, and watched ticket updates appear here.".to_owned(),
                    }
                }
            } else {
                div { class: "box", style: "border: 0; border-radius: 0;",
                    for n in items {
                        {
                            let nid = n.id.clone();
                            let tkey = n.ticket_key.clone();
                            let tr = transport.clone();
                            let unread = n.read_at.is_none();
                            rsx! {
                                div { class: "it",
                                    div { class: "main",
                                        div { class: "ttl row",
                                            Badge {
                                                label: n.kind.clone(),
                                                tone: if unread { StatusTone::Ok } else { StatusTone::None },
                                            }
                                            strong { "{n.title}" }
                                        }
                                        if !n.body.is_empty() {
                                            div { class: "sub", "{n.body}" }
                                        }
                                        div { class: "sub",
                                            span { "{n.actor}" }
                                            span { "· {n.created_at}" }
                                        }
                                    }
                                    div { class: "aside",
                                        if let Some(tk) = tkey {
                                            button {
                                                r#type: "button",
                                                class: "btn ghost sm",
                                                onclick: move |_| on_open.call(tk.clone()),
                                                "Open {tk}"
                                            }
                                        }
                                        if unread {
                                            button {
                                                r#type: "button",
                                                class: "btn ghost sm",
                                                onclick: move |_| {
                                                    let tr = tr.clone();
                                                    let nid = nid.clone();
                                                    spawn(async move {
                                                        let _ = tr.request_json("POST", &format!("/bff/v1/desk/inbox/{nid}/read"), None).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                                "Mark Read"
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
pub fn SettingsView(
    transport: BrowserTransport,
    detail: Option<ProjectDetail>,
    git_accounts: Vec<GitAccount>,
    server_ssh_key: ServerSshKeyInfo,
    subtab: String,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    // Git binding & storage state.
    let mut edit_repo_for = use_signal(String::new);
    let mut edit_provider = use_signal(|| "veco".to_owned());
    let mut edit_account = use_signal(String::new);
    let mut edit_binding = use_signal(String::new);
    let mut edit_repo_url = use_signal(String::new);
    let mut edit_storage = use_signal(|| "local".to_owned());
    let mut edit_git_ref = use_signal(|| "refs/desk/state".to_owned());
    let mut syncing_git = use_signal(|| false);
    let mut edit_retention_days = use_signal(String::new);
    let mut edit_require_checks = use_signal(|| true);
    let mut artifacts_meta = use_signal(|| Option::<ProjectArtifactsResponse>::None);
    let mut artifacts_tick = use_signal(|| 0u64);
    let mut sweeping = use_signal(|| false);

    // Git account creation form state.
    let mut acct_name = use_signal(String::new);
    let mut acct_provider = use_signal(|| "veco".to_owned());
    let mut acct_url = use_signal(|| "https://veco.bresilla.com".to_owned());
    let mut acct_auth_mode = use_signal(|| "ssh".to_owned());
    let mut acct_user = use_signal(|| "git".to_owned());
    let mut acct_ssh_port = use_signal(String::new);
    let mut acct_gen_ssh = use_signal(|| true);
    let mut acct_ssh_key = use_signal(String::new);
    let mut acct_token = use_signal(String::new);
    let mut testing_acct = use_signal(|| Option::<String>::None);

    // Workflow, labels, components, fields, templates, automations, SLA, RBAC, intake, import.
    let mut state_name = use_signal(String::new);
    let mut state_cat = use_signal(|| "started".to_owned());
    let mut tr_from = use_signal(String::new);
    let mut tr_to = use_signal(String::new);
    let mut tr_req_res = use_signal(|| false);
    let mut label_name = use_signal(String::new);
    let mut label_color = use_signal(|| "#6366f1".to_owned());
    let mut comp_name = use_signal(String::new);
    let mut comp_lead = use_signal(String::new);
    let mut cf_name = use_signal(String::new);
    let mut cf_type = use_signal(|| "text".to_owned());
    let mut cf_opts = use_signal(String::new);
    let mut cf_req = use_signal(|| false);
    let mut tpl_name = use_signal(String::new);
    let mut tpl_kind = use_signal(|| "bug".to_owned());
    let mut tpl_body = use_signal(String::new);
    let mut auto_name = use_signal(String::new);
    let mut auto_trig = use_signal(|| "ticket.created".to_owned());
    let mut auto_act = use_signal(|| "add_label".to_owned());
    let mut auto_val = use_signal(String::new);
    let mut sla_name = use_signal(String::new);
    let mut sla_dql = use_signal(|| "kind:bug".to_owned());
    let mut sla_res_mins = use_signal(|| "240".to_owned());
    let mut mem_sub = use_signal(String::new);
    let mut mem_role = use_signal(|| "member".to_owned());
    let mut intake_slug = use_signal(String::new);
    let mut intake_title = use_signal(String::new);
    let mut import_fmt = use_signal(|| "csv".to_owned());
    let mut import_text = use_signal(String::new);

    let proj_key_for_art = detail
        .as_ref()
        .map(|d| d.project.key.clone())
        .unwrap_or_default();
    let tr_art = transport.clone();
    use_effect(use_reactive(
        (&proj_key_for_art, &subtab),
        move |(pk, tab)| {
            let _tick = artifacts_tick();
            let tr = tr_art.clone();
            spawn(async move {
                if pk.is_empty() || (!tab.is_empty() && tab != "general") {
                    return;
                }
                if let Ok(v) = tr
                    .request_json(
                        "GET",
                        &format!("/bff/v1/desk/projects/{pk}/artifacts"),
                        None,
                    )
                    .await
                    && let Ok(resp) = serde_json::from_value::<ProjectArtifactsResponse>(v)
                {
                    artifacts_meta.set(Some(resp));
                }
            });
        },
    ));

    // Allow configuring Git accounts even before any project exists.
    if subtab == "access" {
        let mode_now = acct_auth_mode();
        let wants_ssh = matches!(mode_now.as_str(), "ssh" | "both");
        let wants_token = matches!(mode_now.as_str(), "token" | "both");
        return rsx! {
            div { class: "desk-stack",
                if server_ssh_key.configured {
                    section { class: "set",
                        h3 {
                            "Server SSH Deploy Key"
                            span { class: "note", "Default passwordless Git push identity (like veco mirror)" }
                        }
                        div {
                            div { class: "desk-form",
                                div { class: "desk-field",
                                    label { "Public Key (add in veco.bresilla.com → SSH Keys, or as a repo Deploy Key)" }
                                    div { style: "display: flex; align-items: center; gap: 8px;",
                                        code { style: "flex: 1; padding: 8px 10px; border: 1px solid var(--line); border-radius: var(--site-radius); background: var(--panel); font-size: var(--site-font-tiny); overflow-x: auto; white-space: nowrap;",
                                            "{server_ssh_key.public_key}"
                                        }
                                        CopyButton { text: server_ssh_key.public_key.clone(), title: "Copy SSH public key".to_owned() }
                                    }
                                    if !server_ssh_key.fingerprint.is_empty() {
                                        small { "Fingerprint: {server_ssh_key.fingerprint}" }
                                    }
                                }
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 {
                        "Git Accounts & Credentials"
                        span { class: "note", "Supports SSH keys, HTTP tokens, or both per remote" }
                    }
                    div {
                        if git_accounts.is_empty() {
                            EmptyState {
                                icon: "key".to_owned(),
                                title: "No custom Git accounts saved".to_owned(),
                                hint: "Add an SSH key (auto-generated or pasted) and/or an access token below for Veco, GitHub, GitLab, or Gitea.".to_owned(),
                            }
                        } else {
                            table { class: "record-table", style: "margin-bottom: var(--s4);",
                                thead {
                                    tr {
                                        th { "Name" }
                                        th { "Provider" }
                                        th { "Auth" }
                                        th { "Base URL" }
                                        th { "Credentials" }
                                        th { style: "text-align: right;", "Actions" }
                                    }
                                }
                                tbody {
                                    for a in &git_accounts {
                                        {
                                            let aid_test = a.id.clone();
                                            let aid_del = a.id.clone();
                                            let tr_test = transport.clone();
                                            let tr_del = transport.clone();
                                            let is_testing = testing_acct().as_deref() == Some(a.id.as_str());
                                            let mode_lbl = if a.auth_mode.is_empty() { "token".to_owned() } else { a.auth_mode.clone() };
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Name", strong { "{a.name}" } }
                                                    td { "data-label": "Provider", Badge { label: a.provider.clone(), tone: StatusTone::None } }
                                                    td { "data-label": "Auth", Badge { label: mode_lbl, tone: StatusTone::Ok } }
                                                    td { "data-label": "Base URL", code { "{a.base_url}" } }
                                                    td { "data-label": "Credentials",
                                                        div { style: "display: inline-flex; align-items: center; gap: 6px; flex-wrap: wrap;",
                                                            if a.has_ssh_key {
                                                                span { class: "chip", "SSH key" }
                                                                if !a.ssh_public_key.is_empty() {
                                                                    CopyButton { text: a.ssh_public_key.clone(), title: "Copy SSH public key".to_owned() }
                                                                }
                                                            }
                                                            if a.has_token {
                                                                code { "{a.token_hint}" }
                                                            }
                                                            if !a.has_ssh_key && !a.has_token {
                                                                Badge { label: "none".to_owned(), tone: StatusTone::Warn }
                                                            }
                                                        }
                                                    }
                                                    td { "data-label": "Actions", style: "text-align: right;",
                                                        div { style: "display: inline-flex; gap: 6px; justify-content: flex-end;",
                                                            button {
                                                                r#type: "button",
                                                                class: "btn ghost sm",
                                                                disabled: is_testing,
                                                                onclick: move |_| {
                                                                    let tr = tr_test.clone();
                                                                    let id = aid_test.clone();
                                                                    testing_acct.set(Some(id.clone()));
                                                                    spawn(async move {
                                                                        match tr.request_json("POST", &format!("/bff/v1/desk/integrations/git/accounts/{id}/test"), None).await {
                                                                            Ok(v) => {
                                                                                testing_acct.set(None);
                                                                                let mut parts = Vec::new();
                                                                                if v["ssh_ok"].as_bool() == Some(true) {
                                                                                    parts.push("SSH ok".to_owned());
                                                                                }
                                                                                if let Some(cnt) = v["repo_count"].as_u64() {
                                                                                    parts.push(format!("{cnt} repos discovered"));
                                                                                }
                                                                                let msg = if parts.is_empty() { "Connected".to_owned() } else { parts.join(" · ") };
                                                                                on_flash.call(Flash::success(msg));
                                                                            }
                                                                            Err(e) => {
                                                                                testing_acct.set(None);
                                                                                on_flash.call(Flash::error(format!("Test failed: {}", e.message)));
                                                                            }
                                                                        }
                                                                    });
                                                                },
                                                                if is_testing { "Testing…" } else { "Test" }
                                                            }
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                class: "danger small".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let tr = tr_del.clone();
                                                                    let id = aid_del.clone();
                                                                    spawn(async move {
                                                                        match tr.request_json("DELETE", &format!("/bff/v1/desk/integrations/git/accounts/{id}"), None).await {
                                                                            Ok(_) => {
                                                                                on_refresh.call(());
                                                                                on_flash.call(Flash::success("Git account deleted"));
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

                        div { class: "desk-form",
                            div { class: "desk-field",
                                label { "Authentication Method" }
                                div { class: "seg",
                                    for (mid, mlbl) in [
                                        ("ssh", "SSH Key"),
                                        ("token", "Access Token"),
                                        ("both", "Both (SSH + Token)"),
                                    ] {
                                        button {
                                            r#type: "button",
                                            class: if mode_now == mid { "on" } else { "" },
                                            onclick: move |_| acct_auth_mode.set(mid.to_owned()),
                                            "{mlbl}"
                                        }
                                    }
                                }
                            }
                            div { class: "desk-form-row",
                                div { class: "desk-field",
                                    label { "Account Name *" }
                                    input {
                                        placeholder: "veco-ssh",
                                        value: "{acct_name}",
                                        oninput: move |e| acct_name.set(e.value()),
                                    }
                                }
                                div { class: "desk-field",
                                    label { "Provider" }
                                    select {
                                        value: "{acct_provider}",
                                        onchange: move |e| {
                                            let p = e.value();
                                            let def = match p.as_str() {
                                                "veco" => "https://veco.bresilla.com",
                                                "github" => "https://github.com",
                                                "gitlab" => "https://gitlab.com",
                                                _ => "",
                                            };
                                            acct_provider.set(p);
                                            if !def.is_empty() {
                                                acct_url.set(def.to_owned());
                                            }
                                        },
                                        option { value: "veco", "Veco" }
                                        option { value: "github", "GitHub" }
                                        option { value: "gitlab", "GitLab" }
                                        option { value: "gitea", "Gitea" }
                                        option { value: "git", "Generic Git" }
                                    }
                                }
                            }
                            div { class: "desk-form-row-3",
                                div { class: "desk-field",
                                    label { "Base URL *" }
                                    input {
                                        placeholder: "https://veco.bresilla.com",
                                        value: "{acct_url}",
                                        oninput: move |e| acct_url.set(e.value()),
                                    }
                                }
                                div { class: "desk-field",
                                    label { if wants_ssh { "SSH User" } else { "Username" } }
                                    input {
                                        placeholder: if wants_ssh { "git" } else { "desk-bot" },
                                        value: "{acct_user}",
                                        oninput: move |e| acct_user.set(e.value()),
                                    }
                                }
                                if wants_ssh {
                                    div { class: "desk-field",
                                        label { "SSH Port (optional)" }
                                        input {
                                            placeholder: "22",
                                            value: "{acct_ssh_port}",
                                            oninput: move |e| acct_ssh_port.set(e.value()),
                                        }
                                    }
                                }
                            }
                            if wants_ssh {
                                div { class: "desk-field",
                                    label { style: "display: inline-flex; align-items: center; gap: 8px; cursor: pointer;",
                                        input {
                                            r#type: "checkbox",
                                            checked: acct_gen_ssh(),
                                            onchange: move |_| acct_gen_ssh.set(!acct_gen_ssh()),
                                        }
                                        "Auto-generate a new Ed25519 SSH keypair (copy its public key from the table after saving)"
                                    }
                                    if !acct_gen_ssh() {
                                        textarea {
                                            rows: 5,
                                            placeholder: "-----BEGIN OPENSSH PRIVATE KEY-----",
                                            value: "{acct_ssh_key}",
                                            oninput: move |e| acct_ssh_key.set(e.value()),
                                        }
                                    }
                                    small { "Git pushes/pulls automatically use SSH (rewriting HTTPS remote URLs to ssh://). Private keys are never exposed in API responses." }
                                }
                            }
                            if wants_token {
                                div { class: "desk-field",
                                    label { "Personal Access Token *" }
                                    input {
                                        r#type: "password",
                                        placeholder: "Paste Veco or Git remote access token",
                                        value: "{acct_token}",
                                        oninput: move |e| acct_token.set(e.value()),
                                    }
                                    small { "Used for private repository discovery and HTTP Git sync. In Veco, a repo/folder/org token with the desk:write scope can sync refs/desk/* and issues without code-push access." }
                                }
                            }
                            div { class: "actions",
                                button {
                                    r#type: "button",
                                    class: "btn primary",
                                    disabled: acct_name().trim().is_empty() || acct_url().trim().is_empty(),
                                    onclick: {
                                        let tr = transport.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let mode = acct_auth_mode();
                                            let port_val: Option<u16> = acct_ssh_port().trim().parse().ok();
                                            let body = json!({
                                                "name": acct_name(),
                                                "provider": acct_provider(),
                                                "base_url": acct_url(),
                                                "username": acct_user(),
                                                "auth_mode": mode,
                                                "token": acct_token(),
                                                "ssh_private_key": if acct_gen_ssh() { String::new() } else { acct_ssh_key() },
                                                "generate_ssh_key": acct_gen_ssh(),
                                                "ssh_port": port_val,
                                            });
                                            spawn(async move {
                                                match tr.request_json("POST", "/bff/v1/desk/integrations/git/accounts", Some(body)).await {
                                                    Ok(v) => {
                                                        acct_name.set(String::new());
                                                        acct_ssh_key.set(String::new());
                                                        acct_token.set(String::new());
                                                        on_refresh.call(());
                                                        if v["has_ssh_key"].as_bool() == Some(true) {
                                                            on_flash.call(Flash::success("Git account saved — copy its SSH public key from the table and add it to your Git host"));
                                                        } else {
                                                            on_flash.call(Flash::success("Git account saved"));
                                                        }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Add Git Account"
                                }
                            }
                        }
                    }
                }

                if let Some(pd) = detail {
                    {
                        let pkey = pd.project.key.clone();
                        rsx! {
                            section { class: "set",
                                h3 {
                                    "Project Members (RBAC)"
                                    span { class: "note", "{pd.members.len()} members on {pkey}" }
                                }
                                div {
                                    if !pd.members.is_empty() {
                                        table { class: "record-table", style: "margin-bottom: var(--s3);",
                                            thead {
                                                tr {
                                                    th { "Principal" }
                                                    th { "Role" }
                                                    th { style: "text-align: right;", "Actions" }
                                                }
                                            }
                                            tbody {
                                                for m in &pd.members {
                                                    {
                                                        let sub = m.principal.clone();
                                                        let pk = pkey.clone();
                                                        let tr = transport.clone();
                                                        rsx! {
                                                            tr {
                                                                td { "data-label": "Principal", strong { "{m.principal}" } }
                                                                td { "data-label": "Role", Badge { label: m.role.clone(), tone: StatusTone::None } }
                                                                td { "data-label": "Actions", style: "text-align: right;",
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "btn ghost sm",
                                                                        onclick: move |_| {
                                                                            let tr = tr.clone();
                                                                            let pk = pk.clone();
                                                                            let sub = sub.clone();
                                                                            spawn(async move {
                                                                                let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/members/{sub}"), None).await;
                                                                                on_refresh.call(());
                                                                            });
                                                                        },
                                                                        "Remove"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    div { class: "tb",
                                        input { placeholder: "Username", value: "{mem_sub}", oninput: move |e| mem_sub.set(e.value()) }
                                        select {
                                            value: "{mem_role}",
                                            onchange: move |e| mem_role.set(e.value()),
                                            for r in ["viewer", "reporter", "member", "maintainer", "admin"] { option { value: "{r}", "{r}" } }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn primary sm",
                                            onclick: {
                                                let tr = transport.clone();
                                                let pk = pkey.clone();
                                                move |_| {
                                                    let tr = tr.clone();
                                                    let pk = pk.clone();
                                                    let s = mem_sub();
                                                    let r = mem_role();
                                                    if s.trim().is_empty() { return; }
                                                    spawn(async move {
                                                        match tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/members"), Some(json!({ "principal": s, "role": r }))).await {
                                                            Ok(_) => {
                                                                mem_sub.set(String::new());
                                                                on_refresh.call(());
                                                                on_flash.call(Flash::success("Member saved"));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                }
                                            },
                                            "Add Member"
                                        }
                                    }
                                }
                            }

                            section { class: "set",
                                h3 {
                                    "Public Intake Forms"
                                    span { class: "note", "{pd.intake_forms.len()} active" }
                                }
                                div {
                                    if !pd.intake_forms.is_empty() {
                                        table { class: "record-table", style: "margin-bottom: var(--s3);",
                                            thead {
                                                tr {
                                                    th { "Title" }
                                                    th { "Public URL" }
                                                    th { style: "text-align: right;", "Actions" }
                                                }
                                            }
                                            tbody {
                                                for f in &pd.intake_forms {
                                                    {
                                                        let fid = f.id.clone();
                                                        let pk = pkey.clone();
                                                        let tr = transport.clone();
                                                        rsx! {
                                                            tr {
                                                                td { "data-label": "Title", strong { "{f.title}" } }
                                                                td { "data-label": "Public URL", a { href: "/intake/{f.slug}", target: "_blank", code { "/intake/{f.slug}" } } }
                                                                td { "data-label": "Actions", style: "text-align: right;",
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "btn ghost sm",
                                                                        onclick: move |_| {
                                                                            let tr = tr.clone();
                                                                            let pk = pk.clone();
                                                                            let fid = fid.clone();
                                                                            spawn(async move {
                                                                                let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/intake-forms/{fid}"), None).await;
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
                                    div { class: "tb",
                                        input { placeholder: "slug (e.g. support)", value: "{intake_slug}", oninput: move |e| intake_slug.set(e.value()) }
                                        input { placeholder: "Form title", value: "{intake_title}", oninput: move |e| intake_title.set(e.value()) }
                                        button {
                                            r#type: "button",
                                            class: "btn primary sm",
                                            onclick: {
                                                let tr = transport.clone();
                                                let pk = pkey.clone();
                                                move |_| {
                                                    let tr = tr.clone();
                                                    let pk = pk.clone();
                                                    let sl = intake_slug();
                                                    let ti = intake_title();
                                                    if sl.trim().is_empty() || ti.trim().is_empty() { return; }
                                                    spawn(async move {
                                                        match tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/intake-forms"), Some(json!({ "slug": sl, "title": ti, "public_enabled": true, "require_auth": false }))).await {
                                                            Ok(_) => {
                                                                intake_slug.set(String::new());
                                                                intake_title.set(String::new());
                                                                on_refresh.call(());
                                                                on_flash.call(Flash::success("Intake form created"));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                }
                                            },
                                            "Create Form"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
    }

    let Some(pd) = detail else {
        return rsx! {
            section { class: "set",
                div {
                    EmptyState {
                        icon: "settings".to_owned(),
                        title: "No project selected".to_owned(),
                        hint: "Create or pick a project to configure its Git repository, workflow, and automations.".to_owned(),
                    }
                }
            }
        };
    };

    if edit_repo_for() != pd.project.id {
        edit_repo_for.set(pd.project.id.clone());
        edit_provider.set(if pd.project.git_provider.is_empty() {
            "veco".to_owned()
        } else {
            pd.project.git_provider.clone()
        });
        edit_account.set(pd.project.git_account_id.clone().unwrap_or_default());
        edit_binding.set(pd.project.repo_binding.clone().unwrap_or_default());
        edit_repo_url.set(pd.project.repo_url.clone().unwrap_or_default());
        edit_storage.set(pd.project.effective_storage_mode().to_owned());
        edit_git_ref.set(if pd.project.git_ref.is_empty() {
            "refs/desk/state".to_owned()
        } else {
            pd.project.git_ref.clone()
        });
        edit_retention_days.set(
            pd.project
                .artifact_retention_days
                .map(|d| d.to_string())
                .unwrap_or_default(),
        );
        edit_require_checks.set(pd.project.require_checks_on_close != 0);
    }

    let pkey = pd.project.key.clone();
    let enforce = pd.project.enforce_transitions != 0;

    rsx! {
        div { class: "desk-stack",
            if subtab == "general" || subtab.is_empty() {
                section { class: "set",
                    h3 {
                        "Git Repository & .git Storage"
                        span { class: "note", "{pd.project.key}" }
                    }
                    div {
                        div { class: "desk-form",
                            div { class: "desk-form-row",
                                div { class: "desk-field",
                                    label { "Git Provider" }
                                    select {
                                        value: "{edit_provider}",
                                        onchange: move |e| edit_provider.set(e.value()),
                                        option { value: "veco", "Veco" }
                                        option { value: "github", "GitHub" }
                                        option { value: "gitlab", "GitLab" }
                                        option { value: "gitea", "Gitea" }
                                        option { value: "git", "Custom Git URL" }
                                    }
                                }
                                div { class: "desk-field",
                                    label { "Git Account (push & private sync credentials)" }
                                    select {
                                        value: "{edit_account}",
                                        onchange: move |e| edit_account.set(e.value()),
                                        option { value: "", "Default server credential" }
                                        for a in &git_accounts {
                                            option { value: "{a.id}", "{a.name} ({a.provider})" }
                                        }
                                    }
                                }
                            }
                            div { class: "desk-form-row",
                                div { class: "desk-field",
                                    label { "Repository Binding (owner/repo)" }
                                    input {
                                        placeholder: "servworks/desk",
                                        value: "{edit_binding}",
                                        oninput: move |e| edit_binding.set(e.value()),
                                    }
                                }
                                div { class: "desk-field",
                                    label { "Clone URL" }
                                    input {
                                        placeholder: "https://veco.bresilla.com/servworks/desk.git",
                                        value: "{edit_repo_url}",
                                        oninput: move |e| edit_repo_url.set(e.value()),
                                    }
                                }
                            }
                            div { class: "desk-field",
                                label { "Ticket Storage Mode" }
                                div { class: "desk-choices",
                                    button {
                                        r#type: "button",
                                        class: if edit_storage() == "local" { "desk-choice on" } else { "desk-choice" },
                                        onclick: move |_| edit_storage.set("local".into()),
                                        span { class: "desk-choice-head",
                                            Icon { name: "database".to_owned(), size: 15 }
                                            "Local Desk Database"
                                        }
                                        span { class: "desk-choice-desc",
                                            "Tickets stay in Desk SQLite and link to commits, PRs, CI runs, and releases."
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: if edit_storage() == "git" { "desk-choice on" } else { "desk-choice" },
                                        onclick: move |_| edit_storage.set("git".into()),
                                        span { class: "desk-choice-head",
                                            Icon { name: "branch".to_owned(), size: 15 }
                                            "Store inside .git (orphan ref)"
                                        }
                                        span { class: "desk-choice-desc",
                                            "Auto-commits and pushes tickets onto refs/desk/* without touching main."
                                        }
                                    }
                                }
                            }
                            if edit_storage() == "git" {
                                div { class: "desk-field",
                                    label { "Orphan Git Ref" }
                                    input {
                                        placeholder: "refs/desk/state",
                                        value: "{edit_git_ref}",
                                        oninput: move |e| edit_git_ref.set(e.value()),
                                    }
                                    small { "Must start with refs/desk/. Every ticket or comment write auto-commits and pushes to this ref." }
                                }
                            }
                            if let Some(ref sha) = pd.project.last_git_sync_sha {
                                p { class: "mute", style: "margin: 0; font-size: var(--site-font-small);",
                                    "Last .git commit: "
                                    code { "{sha}" }
                                    " ({pd.project.last_git_sync_at.clone().unwrap_or_default()})"
                                }
                            }
                            if let Some(ref err) = pd.project.last_git_sync_error {
                                div { class: "flash fail", style: "margin: 0;",
                                    span { strong { "Sync error: " } "{err}" }
                                }
                            }
                            div { class: "actions",
                                button {
                                    r#type: "button",
                                    class: "btn primary",
                                    onclick: {
                                        let tr = transport.clone();
                                        let pk = pkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let pk = pk.clone();
                                            let prov = edit_provider();
                                            let acct = edit_account();
                                            let bind = edit_binding();
                                            let url = edit_repo_url();
                                            let st_mode = edit_storage();
                                            let gref = edit_git_ref();
                                            spawn(async move {
                                                let body = json!({
                                                    "git_provider": prov,
                                                    "git_account_id": if acct.trim().is_empty() { Value::Null } else { json!(acct) },
                                                    "repo_binding": if bind.trim().is_empty() { Value::Null } else { json!(bind) },
                                                    "repo_url": if url.trim().is_empty() { Value::Null } else { json!(url) },
                                                    "storage_mode": st_mode,
                                                    "git_ref": gref,
                                                });
                                                match tr.request_json("PATCH", &format!("/bff/v1/desk/projects/{pk}"), Some(body)).await {
                                                    Ok(_) => {
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success("Saved Git settings"));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Save Git Settings"
                                }
                                if pd.project.effective_storage_mode() == "git" && pd.project.has_bound_repo() {
                                    button {
                                        r#type: "button",
                                        class: "btn ghost",
                                        disabled: syncing_git(),
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                syncing_git.set(true);
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/git-sync"), None).await {
                                                        Ok(v) => {
                                                            syncing_git.set(false);
                                                            on_refresh.call(());
                                                            let exp = v["exported_tickets"].as_u64().unwrap_or(0);
                                                            let imp = v["imported_tickets"].as_u64().unwrap_or(0);
                                                            on_flash.call(Flash::success(format!("Synced .git ref ({exp} exported, {imp} imported)")));
                                                        }
                                                        Err(e) => {
                                                            syncing_git.set(false);
                                                            on_flash.call(Flash::error(e.message));
                                                        }
                                                    }
                                                });
                                            }
                                        },
                                        if syncing_git() { "Syncing…" } else { "Sync .git Now" }
                                    }
                                }
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 {
                        "Artifact Retention & Verification Policy"
                        if let Some(ref am) = artifacts_meta() {
                            if !am.storage_backend.is_empty() {
                                Badge { label: format!("storage: {}", am.storage_backend), tone: StatusTone::None }
                            }
                        }
                    }
                    div {
                        div { class: "desk-form",
                            div { class: "desk-form-row",
                                div { class: "desk-field",
                                    label { "Artifact retention (days, blank = forever)" }
                                    input {
                                        placeholder: "30 (blank = forever)",
                                        value: "{edit_retention_days}",
                                        oninput: move |e| edit_retention_days.set(e.value()),
                                    }
                                    small { "Pinned artifacts (plan_spec, walkthrough) are kept indefinitely regardless of TTL." }
                                }
                                div { class: "desk-field",
                                    label { "Close Gate Policy" }
                                    label { class: "jira-check-inline", style: "margin-top: 8px;",
                                        input {
                                            r#type: "checkbox",
                                            checked: edit_require_checks(),
                                            onchange: move |e| edit_require_checks.set(e.checked()),
                                        }
                                        span { "Require verification checks before closing tickets" }
                                    }
                                    small { "Blocks `desk ticket close` when required checks have not passed (unless `--force`)." }
                                }
                            }
                            if let Some(ref am) = artifacts_meta() {
                                {
                                    let active_cnt = am.stats["active_count"].as_u64().unwrap_or(0);
                                    let pinned_cnt = am.stats["pinned_count"].as_u64().unwrap_or(0);
                                    let expired_cnt = am.stats["expired_count"].as_u64().unwrap_or(0);
                                    let total_bytes = am.stats["total_bytes"].as_u64().unwrap_or(0);
                                    rsx! {
                                        div { class: "desk-plans-metrics",
                                            span { class: "desk-metric-pill", "Active " strong { "{active_cnt}" } }
                                            span { class: "desk-metric-pill ok", "Pinned " strong { "{pinned_cnt}" } }
                                            span { class: "desk-metric-pill", "Expired " strong { "{expired_cnt}" } }
                                            span { class: "desk-metric-pill", "Usage " strong { "{format_bytes(total_bytes)}" } }
                                        }
                                    }
                                }
                            }
                            div { class: "actions",
                                button {
                                    r#type: "button",
                                    class: "btn primary sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let pk = pkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let pk = pk.clone();
                                            let raw_days = edit_retention_days().trim().to_owned();
                                            let req_chk = edit_require_checks();
                                            let days_val: Result<Value, String> = if raw_days.is_empty() {
                                                Ok(Value::Null)
                                            } else {
                                                match raw_days.parse::<i64>() {
                                                    Ok(d) if d >= 1 => Ok(json!(d)),
                                                    _ => Err("Retention days must be a positive integer or blank".into()),
                                                }
                                            };
                                            let Ok(ret_json) = days_val else {
                                                on_flash.call(Flash::error(days_val.unwrap_err()));
                                                return;
                                            };
                                            spawn(async move {
                                                match tr
                                                    .request_json(
                                                        "PATCH",
                                                        &format!("/bff/v1/desk/projects/{pk}"),
                                                        Some(json!({
                                                            "artifact_retention_days": ret_json,
                                                            "require_checks_on_close": req_chk,
                                                        })),
                                                    )
                                                    .await
                                                {
                                                    Ok(_) => {
                                                        on_refresh.call(());
                                                        let next = *artifacts_tick.peek() + 1;
                                                        artifacts_tick.set(next);
                                                        on_flash.call(Flash::success("Saved retention & check policy"));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Save Policy"
                                }
                                button {
                                    r#type: "button",
                                    class: "btn ghost sm",
                                    disabled: sweeping(),
                                    onclick: {
                                        let tr = transport.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            sweeping.set(true);
                                            spawn(async move {
                                                match tr
                                                    .request_json("POST", "/bff/v1/desk/admin/artifacts/sweep", None)
                                                    .await
                                                {
                                                    Ok(v) => {
                                                        sweeping.set(false);
                                                        let exp = v["marked_expired"].as_u64().unwrap_or(0);
                                                        let del = v["deleted_blobs"].as_u64().unwrap_or(0);
                                                        let next = *artifacts_tick.peek() + 1;
                                                        artifacts_tick.set(next);
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success(format!(
                                                            "Swept expired artifacts: {exp} expired, {del} blobs deleted"
                                                        )));
                                                    }
                                                    Err(e) => {
                                                        sweeping.set(false);
                                                        on_flash.call(Flash::error(e.message));
                                                    }
                                                }
                                            });
                                        }
                                    },
                                    if sweeping() { "Sweeping…" } else { "Sweep Expired Artifacts" }
                                }
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 { "Workflow Policy & Import / Export" }
                    div {
                        div { class: "desk-form",
                            div { class: "tb",
                                button {
                                    r#type: "button",
                                    class: if enforce { "fpill on" } else { "fpill" },
                                    onclick: {
                                        let tr = transport.clone();
                                        let pk = pkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let pk = pk.clone();
                                            spawn(async move {
                                                let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/projects/{pk}"), Some(json!({ "enforce_transitions": !enforce }))).await;
                                                on_refresh.call(());
                                            });
                                        }
                                    },
                                    if enforce { "Strict Transitions: ON" } else { "Strict Transitions: OFF" }
                                }
                                a { class: "btn ghost sm", href: "/bff/v1/desk/projects/{pkey}/export?format=csv", "Export CSV" }
                                a { class: "btn ghost sm", href: "/bff/v1/desk/projects/{pkey}/export?format=json", "Export JSON" }
                            }
                            div { class: "desk-field",
                                label { "Import Tickets (CSV / Desk JSON / Jira JSON)" }
                                div { class: "tb",
                                    select {
                                        value: "{import_fmt}",
                                        onchange: move |e| import_fmt.set(e.value()),
                                        option { value: "csv", "CSV" }
                                        option { value: "json", "Desk JSON" }
                                        option { value: "jira", "Jira JSON" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                let fmt = import_fmt();
                                                let raw = import_text();
                                                let payload = if fmt == "csv" {
                                                    Value::String(raw)
                                                } else {
                                                    serde_json::from_str(&raw).unwrap_or(Value::Null)
                                                };
                                                spawn(async move {
                                                    match tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/import"), Some(json!({ "format": fmt, "payload": payload }))).await {
                                                        Ok(v) => {
                                                            import_text.set(String::new());
                                                            on_refresh.call(());
                                                            on_flash.call(Flash::success(format!("Imported {} tickets", v["imported_count"])));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            }
                                        },
                                        "Run Import"
                                    }
                                }
                                textarea {
                                    rows: 5,
                                    placeholder: "Paste CSV or JSON payload…",
                                    value: "{import_text}",
                                    oninput: move |e| import_text.set(e.value()),
                                }
                            }
                        }
                    }
                }
            }

            if subtab == "workflow" {
                section { class: "set",
                    h3 {
                        "Workflow States"
                        span { class: "note", "{pd.states.len()} states" }
                    }
                    div {
                        table { class: "record-table", style: "margin-bottom: var(--s3);",
                            thead {
                                tr {
                                    th { "Name" }
                                    th { "Category" }
                                    th { "Slug" }
                                }
                            }
                            tbody {
                                for ws in &pd.states {
                                    tr {
                                        td { "data-label": "Name",
                                            span { style: "display: inline-flex; align-items: center; gap: 8px;",
                                                span { class: "desk-col-dot", style: "background: {ws.color};" }
                                                strong { "{ws.name}" }
                                            }
                                        }
                                        td { "data-label": "Category", Badge { label: ws.category.clone(), tone: StatusTone::None } }
                                        td { "data-label": "Slug", code { "{ws.slug}" } }
                                    }
                                }
                            }
                        }
                        div { class: "tb",
                            input { placeholder: "New state name", value: "{state_name}", oninput: move |e| state_name.set(e.value()) }
                            select {
                                value: "{state_cat}",
                                onchange: move |e| state_cat.set(e.value()),
                                for c in ["triage", "backlog", "unstarted", "started", "completed", "canceled"] { option { value: "{c}", "{c}" } }
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let pk = pkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let pk = pk.clone();
                                        let sn = state_name();
                                        let sc = state_cat();
                                        if sn.trim().is_empty() { return; }
                                        spawn(async move {
                                            match tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/states"), Some(json!({ "name": sn, "category": sc }))).await {
                                                Ok(_) => { state_name.set(String::new()); on_refresh.call(()); }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Add State"
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 {
                        "Transition Rules"
                        span { class: "note", "{pd.transitions.len()} rules" }
                    }
                    div {
                        if !pd.transitions.is_empty() {
                            table { class: "record-table", style: "margin-bottom: var(--s3);",
                                thead {
                                    tr {
                                        th { "Rule" }
                                        th { "Validators" }
                                        th { style: "text-align: right;", "Actions" }
                                    }
                                }
                                tbody {
                                    for trule in &pd.transitions {
                                        {
                                            let tid = trule.id.clone();
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Rule", strong { "{trule.name}" } }
                                                    td { "data-label": "Validators", code { "{trule.validators_json}" } }
                                                    td { "data-label": "Actions", style: "text-align: right;",
                                                        button {
                                                            r#type: "button",
                                                            class: "btn ghost sm",
                                                            onclick: move |_| {
                                                                let tr = tr.clone();
                                                                let pk = pk.clone();
                                                                let tid = tid.clone();
                                                                spawn(async move {
                                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/transitions/{tid}"), None).await;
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
                        div { class: "tb",
                            select {
                                value: "{tr_from}",
                                onchange: move |e| tr_from.set(e.value()),
                                option { value: "", "From Any State" }
                                for s in &pd.states { option { value: "{s.id}", "{s.name}" } }
                            }
                            select {
                                value: "{tr_to}",
                                onchange: move |e| tr_to.set(e.value()),
                                option { value: "", "To State…" }
                                for s in &pd.states { option { value: "{s.id}", "{s.name}" } }
                            }
                            label { style: "display: inline-flex; align-items: center; gap: 6px; font-size: var(--site-font-small);",
                                input { r#type: "checkbox", checked: tr_req_res(), onchange: move |_| tr_req_res.set(!tr_req_res()) }
                                "Require resolution"
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let pk = pkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let pk = pk.clone();
                                        let fr = tr_from();
                                        let to = tr_to();
                                        let req_r = tr_req_res();
                                        if to.is_empty() { return; }
                                        spawn(async move {
                                            let validators = if req_r { json!({ "require_fields": ["resolution"] }) } else { json!({}) };
                                            let _ = tr.request_json(
                                                "POST",
                                                &format!("/bff/v1/desk/projects/{pk}/transitions"),
                                                Some(json!({ "from_state_id": if fr.is_empty() { Value::Null } else { json!(fr) }, "to_state_id": to, "name": "Rule", "validators": validators })),
                                            ).await;
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                "Add Rule"
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 { "Labels & Components" }
                    div {
                        div { class: "desk-form",
                            div { class: "desk-field",
                                label { "Labels ({pd.labels.len()})" }
                                div { class: "tb",
                                    for l in &pd.labels {
                                        {
                                            let lid = l.id.clone();
                                            let pk = pkey.clone();
                                            let tr = transport.clone();
                                            rsx! {
                                                span { class: "tag-chip", style: "border-color: {l.color};",
                                                    span { "{l.name}" }
                                                    button {
                                                        r#type: "button",
                                                        title: "Delete label",
                                                        onclick: move |_| {
                                                            let tr = tr.clone();
                                                            let pk = pk.clone();
                                                            let lid = lid.clone();
                                                            spawn(async move {
                                                                let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/labels/{lid}"), None).await;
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
                                div { class: "tb",
                                    input { placeholder: "Label name", value: "{label_name}", oninput: move |e| label_name.set(e.value()) }
                                    input { style: "max-width: 110px;", placeholder: "#6366f1", value: "{label_color}", oninput: move |e| label_color.set(e.value()) }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                let ln = label_name();
                                                let lc = label_color();
                                                if ln.trim().is_empty() { return; }
                                                spawn(async move {
                                                    let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/labels"), Some(json!({ "name": ln, "color": lc }))).await;
                                                    label_name.set(String::new());
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        "Add Label"
                                    }
                                }
                            }
                            div { class: "desk-field",
                                label { "Components ({pd.components.len()})" }
                                if !pd.components.is_empty() {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Component" }
                                                th { "Lead" }
                                                th { style: "text-align: right;", "Actions" }
                                            }
                                        }
                                        tbody {
                                            for c in &pd.components {
                                                {
                                                    let cid = c.id.clone();
                                                    let pk = pkey.clone();
                                                    let tr = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Component", strong { "{c.name}" } }
                                                            td { "data-label": "Lead", span { class: "mute", "{c.lead.clone().unwrap_or_else(|| \"—\".into())}" } }
                                                            td { "data-label": "Actions", style: "text-align: right;",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "btn ghost sm",
                                                                    onclick: move |_| {
                                                                        let tr = tr.clone();
                                                                        let pk = pk.clone();
                                                                        let cid = cid.clone();
                                                                        spawn(async move {
                                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/components/{cid}"), None).await;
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
                                div { class: "tb",
                                    input { placeholder: "Component name", value: "{comp_name}", oninput: move |e| comp_name.set(e.value()) }
                                    input { placeholder: "Lead username", value: "{comp_lead}", oninput: move |e| comp_lead.set(e.value()) }
                                    button {
                                        r#type: "button",
                                        class: "btn ghost sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                let cn = comp_name();
                                                let cl = comp_lead();
                                                if cn.trim().is_empty() { return; }
                                                spawn(async move {
                                                    let _ = tr.request_json(
                                                        "POST",
                                                        &format!("/bff/v1/desk/projects/{pk}/components"),
                                                        Some(json!({ "name": cn, "lead": if cl.is_empty() { Value::Null } else { json!(cl) }, "default_assignee_mode": "component_lead" })),
                                                    ).await;
                                                    comp_name.set(String::new());
                                                    comp_lead.set(String::new());
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        "Add Component"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if subtab == "automation" {
                section { class: "set",
                    h3 {
                        "Custom Fields"
                        span { class: "note", "{pd.fields.len()} fields" }
                    }
                    div {
                        if !pd.fields.is_empty() {
                            table { class: "record-table", style: "margin-bottom: var(--s3);",
                                thead {
                                    tr {
                                        th { "Field" }
                                        th { "Type" }
                                        th { "DQL Key" }
                                        th { style: "text-align: right;", "Actions" }
                                    }
                                }
                                tbody {
                                    for f in &pd.fields {
                                        {
                                            let fid = f.id.clone();
                                            let pk = pkey.clone();
                                            let tr = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Field", strong { "{f.name}" } }
                                                    td { "data-label": "Type", Badge { label: f.field_type.clone(), tone: StatusTone::None } }
                                                    td { "data-label": "DQL Key", code { "cf.{f.slug}" } }
                                                    td { "data-label": "Actions", style: "text-align: right;",
                                                        button {
                                                            r#type: "button",
                                                            class: "btn ghost sm",
                                                            onclick: move |_| {
                                                                let tr = tr.clone();
                                                                let pk = pk.clone();
                                                                let fid = fid.clone();
                                                                spawn(async move {
                                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/fields/{fid}"), None).await;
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
                        div { class: "tb",
                            input { placeholder: "Field name", value: "{cf_name}", oninput: move |e| cf_name.set(e.value()) }
                            select {
                                value: "{cf_type}",
                                onchange: move |e| cf_type.set(e.value()),
                                for t in ["text", "number", "select", "date", "bool", "user", "url"] { option { value: "{t}", "{t}" } }
                            }
                            input { placeholder: "Select options (comma sep)", value: "{cf_opts}", oninput: move |e| cf_opts.set(e.value()) }
                            label { style: "display: inline-flex; align-items: center; gap: 6px; font-size: var(--site-font-small);",
                                input { r#type: "checkbox", checked: cf_req(), onchange: move |_| cf_req.set(!cf_req()) }
                                "Required"
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let pk = pkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let pk = pk.clone();
                                        let n = cf_name();
                                        let ft = cf_type();
                                        let req = cf_req();
                                        if n.trim().is_empty() { return; }
                                        let opts: Vec<String> = cf_opts().split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
                                        spawn(async move {
                                            let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/fields"), Some(json!({ "name": n, "field_type": ft, "options": opts, "required": req }))).await;
                                            cf_name.set(String::new());
                                            cf_opts.set(String::new());
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                "Add Field"
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 {
                        "Ticket Templates"
                        span { class: "note", "{pd.templates.len()} templates" }
                    }
                    div {
                        if !pd.templates.is_empty() {
                            table { class: "record-table", style: "margin-bottom: var(--s3);",
                                thead {
                                    tr {
                                        th { "Template" }
                                        th { "Type" }
                                        th { style: "text-align: right;", "Actions" }
                                    }
                                }
                                tbody {
                                    for tpl in &pd.templates {
                                        {
                                            let tid = tpl.id.clone();
                                            let pk = pkey.clone();
                                            let tr = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Template", strong { "{tpl.name}" } }
                                                    td { "data-label": "Type", Badge { label: tpl.kind.clone(), tone: StatusTone::None } }
                                                    td { "data-label": "Actions", style: "text-align: right;",
                                                        button {
                                                            r#type: "button",
                                                            class: "btn ghost sm",
                                                            onclick: move |_| {
                                                                let tr = tr.clone();
                                                                let pk = pk.clone();
                                                                let tid = tid.clone();
                                                                spawn(async move {
                                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/templates/{tid}"), None).await;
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
                        div { class: "tb",
                            input { placeholder: "Template name", value: "{tpl_name}", oninput: move |e| tpl_name.set(e.value()) }
                            select {
                                value: "{tpl_kind}",
                                onchange: move |e| tpl_kind.set(e.value()),
                                for k in ["task", "todo", "gap", "bug", "story", "epic", "incident", "chore"] { option { value: "{k}", "{k}" } }
                            }
                            input { placeholder: "Default body Markdown", value: "{tpl_body}", oninput: move |e| tpl_body.set(e.value()) }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let pk = pkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let pk = pk.clone();
                                        let n = tpl_name();
                                        let k = tpl_kind();
                                        let b = tpl_body();
                                        if n.trim().is_empty() { return; }
                                        spawn(async move {
                                            let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/templates"), Some(json!({ "name": n, "kind": k, "body_md": b }))).await;
                                            tpl_name.set(String::new());
                                            tpl_body.set(String::new());
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                "Add Template"
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 {
                        "Automations & SLA Policies"
                        span { class: "note", "{pd.automations.len()} rules · {pd.sla_policies.len()} SLAs" }
                    }
                    div {
                        div { class: "desk-form",
                            div { class: "desk-field",
                                label { "Automation Rules" }
                                if !pd.automations.is_empty() {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Rule" }
                                                th { "Trigger → Action" }
                                                th { style: "text-align: right;", "Actions" }
                                            }
                                        }
                                        tbody {
                                            for r in &pd.automations {
                                                {
                                                    let rid = r.id.clone();
                                                    let pk = pkey.clone();
                                                    let tr = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Rule", strong { "{r.name}" } }
                                                            td { "data-label": "Trigger", code { "{r.trigger_event} → {r.action_type}" } }
                                                            td { "data-label": "Actions", style: "text-align: right;",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "btn ghost sm",
                                                                    onclick: move |_| {
                                                                        let tr = tr.clone();
                                                                        let pk = pk.clone();
                                                                        let rid = rid.clone();
                                                                        spawn(async move {
                                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/automations/{rid}"), None).await;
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
                                div { class: "tb",
                                    input { placeholder: "Rule name", value: "{auto_name}", oninput: move |e| auto_name.set(e.value()) }
                                    select {
                                        value: "{auto_trig}",
                                        onchange: move |e| auto_trig.set(e.value()),
                                        for t in ["ticket.created", "ticket.updated", "ticket.moved", "comment.created", "webhook.git", "webhook.cast"] { option { value: "{t}", "{t}" } }
                                    }
                                    select {
                                        value: "{auto_act}",
                                        onchange: move |e| auto_act.set(e.value()),
                                        for a in ["add_label", "set_assignee", "set_priority", "transition_state"] { option { value: "{a}", "{a}" } }
                                    }
                                    input { placeholder: "Value (label/user/state)", value: "{auto_val}", oninput: move |e| auto_val.set(e.value()) }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                let n = auto_name();
                                                let trig = auto_trig();
                                                let act = auto_act();
                                                let val = auto_val();
                                                if n.trim().is_empty() { return; }
                                                let act_obj = match act.as_str() {
                                                    "set_assignee" => json!({ "assignee": val }),
                                                    "set_priority" => json!({ "priority": val }),
                                                    "transition_state" => json!({ "state": val }),
                                                    _ => json!({ "label": val }),
                                                };
                                                spawn(async move {
                                                    let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/automations"), Some(json!({ "name": n, "trigger_event": trig, "condition": {}, "action_type": act, "action": act_obj }))).await;
                                                    auto_name.set(String::new());
                                                    auto_val.set(String::new());
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        "Add Rule"
                                    }
                                }
                            }

                            div { class: "desk-field",
                                label { "SLA Policies" }
                                if !pd.sla_policies.is_empty() {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Policy" }
                                                th { "Match DQL" }
                                                th { "Resolution Target" }
                                                th { style: "text-align: right;", "Actions" }
                                            }
                                        }
                                        tbody {
                                            for s in &pd.sla_policies {
                                                {
                                                    let sid = s.id.clone();
                                                    let pk = pkey.clone();
                                                    let tr = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Policy", strong { "{s.name}" } }
                                                            td { "data-label": "Match", code { "{s.match_dql}" } }
                                                            td { "data-label": "Target", span { class: "mute", "{s.resolution_mins.unwrap_or(0)}m" } }
                                                            td { "data-label": "Actions", style: "text-align: right;",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "btn ghost sm",
                                                                    onclick: move |_| {
                                                                        let tr = tr.clone();
                                                                        let pk = pk.clone();
                                                                        let sid = sid.clone();
                                                                        spawn(async move {
                                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/projects/{pk}/sla-policies/{sid}"), None).await;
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
                                div { class: "tb",
                                    input { placeholder: "Policy name", value: "{sla_name}", oninput: move |e| sla_name.set(e.value()) }
                                    input { placeholder: "Match (e.g. kind:bug)", value: "{sla_dql}", oninput: move |e| sla_dql.set(e.value()) }
                                    input { style: "max-width: 100px;", placeholder: "Res mins", value: "{sla_res_mins}", oninput: move |e| sla_res_mins.set(e.value()) }
                                    button {
                                        r#type: "button",
                                        class: "btn primary sm",
                                        onclick: {
                                            let tr = transport.clone();
                                            let pk = pkey.clone();
                                            move |_| {
                                                let tr = tr.clone();
                                                let pk = pk.clone();
                                                let n = sla_name();
                                                let d = sla_dql();
                                                let mins: i64 = sla_res_mins().parse().unwrap_or(240);
                                                if n.trim().is_empty() { return; }
                                                spawn(async move {
                                                    let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/sla-policies"), Some(json!({ "name": n, "match_dql": d, "resolution_mins": mins }))).await;
                                                    sla_name.set(String::new());
                                                    on_refresh.call(());
                                                });
                                            }
                                        },
                                        "Add SLA"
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

//! List (bulk actions), Triage, Inbox, and complete Project Settings views (workflows, transitions, labels, components, custom fields, templates, automations, SLA, RBAC members, intake forms, export/import).

use crate::protocol::{NotificationItem, ProjectDetail, TicketSummary, WorkflowState};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::web::BrowserTransport;
use halo_protocol::Flash;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[component]
pub fn ListView(
    transport: BrowserTransport,
    tickets: Vec<TicketSummary>,
    states: Vec<WorkflowState>,
    mut selected_keys: Signal<BTreeSet<String>>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut bulk_state = use_signal(String::new);
    let mut bulk_prio = use_signal(String::new);
    let sel_count = selected_keys().len();

    rsx! {
        div { class: "card",
            if sel_count > 0 {
                div { class: "tb",
                    b { "{sel_count} selected" }
                    select {
                        value: "{bulk_state}",
                        onchange: move |e| bulk_state.set(e.value()),
                        option { value: "", "Set state..." }
                        for s in &states { option { value: "{s.slug}", "{s.name}" } }
                    }
                    select {
                        value: "{bulk_prio}",
                        onchange: move |e| bulk_prio.set(e.value()),
                        option { value: "", "Set priority..." }
                        for p in ["urgent", "high", "medium", "low", "none"] { option { value: "{p}", "{p}" } }
                    }
                    button {
                        class: "btn primary sm",
                        onclick: {
                            let tr = transport.clone();
                            move |_| {
                                let tr = tr.clone();
                                let keys: Vec<String> = selected_keys().into_iter().collect();
                                let st = bulk_state();
                                let pr = bulk_prio();
                                spawn(async move {
                                    let mut body = serde_json::Map::new();
                                    body.insert("tickets".into(), json!(keys));
                                    if !st.is_empty() { body.insert("state".into(), json!(st)); }
                                    if !pr.is_empty() { body.insert("priority".into(), json!(pr)); }
                                    match tr.request_json("POST", "/bff/v1/desk/tickets/bulk", Some(Value::Object(body))).await {
                                        Ok(_) => {
                                            selected_keys.set(BTreeSet::new());
                                            on_refresh.call(());
                                            on_flash.call(Flash::success("Bulk update applied"));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Apply Bulk Update"
                    }
                }
            }
            table {
                thead {
                    tr {
                        th { "" }
                        th { "Key" }
                        th { "Title" }
                        th { "State" }
                        th { "Priority" }
                        th { "Kind" }
                        th { "Assignee" }
                        th { "Due" }
                        th { "Dev / SLA" }
                    }
                }
                tbody {
                    for t in tickets {
                        {
                            let k_chk = t.key_text.clone();
                            let k_open = t.key_text.clone();
                            let checked = selected_keys().contains(&t.key_text);
                            rsx! {
                                tr {
                                    td {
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
                                    td { button { class: "btn ghost sm", onclick: move |_| on_open.call(k_open.clone()), "{t.key_text}" } }
                                    td { "{t.title}" }
                                    td { span { class: "chip", "{t.state_name}" } }
                                    td { span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" } }
                                    td { "{t.kind}" }
                                    td { "{t.assignee.clone().unwrap_or_else(|| \"-\".into())}" }
                                    td { "{t.due_at.clone().unwrap_or_else(|| \"-\".into())}" }
                                    td {
                                        for dl in t.dev_links.iter().take(2) {
                                            span { class: "desk-dev-pill", "{dl.provider}:{dl.status}" }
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
pub fn TriageView(
    transport: BrowserTransport,
    items: Vec<TicketSummary>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    rsx! {
        div { class: "card",
            h3 { "Triage Queue ({items.len()})" }
            if items.is_empty() { p { class: "mute", "Inbox zero — no incoming items awaiting triage." } }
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
                        div { class: "desk-card",
                            div { class: "desk-card-top",
                                span { class: "desk-card-key", "{t.key_text}" }
                                span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                span { class: "mute", "reported by {t.reporter}" }
                            }
                            div { class: "desk-card-title", onclick: move |_| on_open.call(k_open.clone()), "{t.title}" }
                            div { class: "tb",
                                button {
                                    class: "btn primary sm",
                                    onclick: move |_| {
                                        let tr = tr1.clone();
                                        let k = k_acc.clone();
                                        spawn(async move {
                                            match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/accept"), Some(json!({}))).await {
                                                Ok(_) => { on_refresh.call(()); on_flash.call(Flash::success(format!("Accepted {k}"))); }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    },
                                    "Accept"
                                }
                                button {
                                    class: "btn ghost sm",
                                    onclick: move |_| {
                                        let tr = tr2.clone();
                                        let k = k_snz.clone();
                                        spawn(async move {
                                            let _ = tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/snooze"), Some(json!({}))).await;
                                            on_refresh.call(());
                                        });
                                    },
                                    "Snooze 3d"
                                }
                                button {
                                    class: "btn ghost sm",
                                    onclick: move |_| {
                                        let tr = tr3.clone();
                                        let k = k_dec.clone();
                                        spawn(async move {
                                            let _ = tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/triage/decline"), Some(json!({}))).await;
                                            on_refresh.call(());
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
        div { class: "card",
            div { class: "tb",
                h3 { "Inbox ({unread_count} unread)" }
                if unread_count > 0 {
                    button {
                        class: "btn ghost sm",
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
            if items.is_empty() { p { class: "mute", "No notifications." } }
            for n in items {
                {
                    let nid = n.id.clone();
                    let tkey = n.ticket_key.clone();
                    let tr = transport.clone();
                    let unread = n.read_at.is_none();
                    rsx! {
                        div { class: "desk-card",
                            div { class: "desk-card-top",
                                span { class: if unread { "pill ok" } else { "pill none" }, "{n.kind}" }
                                span { "{n.actor}" }
                                span { class: "mute", "{n.created_at}" }
                            }
                            div { class: "desk-card-title", "{n.title}" }
                            if !n.body.is_empty() { div { class: "mute", "{n.body}" } }
                            div { class: "tb",
                                if let Some(tk) = tkey {
                                    button { class: "btn ghost sm", onclick: move |_| on_open.call(tk.clone()), "Open {tk}" }
                                }
                                if unread {
                                    button {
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

#[component]
pub fn SettingsView(
    transport: BrowserTransport,
    detail: Option<ProjectDetail>,
    subtab: String,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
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
    let mut edit_repo_for = use_signal(String::new);
    let mut edit_provider = use_signal(|| "veco".to_owned());
    let mut edit_binding = use_signal(String::new);
    let mut edit_repo_url = use_signal(String::new);
    let mut edit_storage = use_signal(|| "local".to_owned());
    let mut edit_git_ref = use_signal(|| "refs/desk/state".to_owned());
    let mut syncing_git = use_signal(|| false);

    let Some(pd) = detail else {
        return rsx! { div { class: "card", "Select a project to configure." } };
    };
    if edit_repo_for() != pd.project.id {
        edit_repo_for.set(pd.project.id.clone());
        edit_provider.set(if pd.project.git_provider.is_empty() {
            "veco".to_owned()
        } else {
            pd.project.git_provider.clone()
        });
        edit_binding.set(pd.project.repo_binding.clone().unwrap_or_default());
        edit_repo_url.set(pd.project.repo_url.clone().unwrap_or_default());
        edit_storage.set(pd.project.effective_storage_mode().to_owned());
        edit_git_ref.set(if pd.project.git_ref.is_empty() {
            "refs/desk/state".to_owned()
        } else {
            pd.project.git_ref.clone()
        });
    }
    let pkey = pd.project.key.clone();
    let enforce = pd.project.enforce_transitions != 0;

    rsx! {
        if subtab == "general" || subtab.is_empty() {
            // Overview, Git Binding & Storage Mode, Export/Import
            div { class: "card",
                h3 { "Project Settings — {pd.project.key}" }
                div { class: "tb",
                    span { class: "mute", "Git Repo: " b { "{pd.project.repo_binding.clone().unwrap_or_else(|| \"(unbound)\".into())}" } }
                    span { class: "chip", "storage: {pd.project.effective_storage_mode()}" }
                    button {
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
            }
            div { class: "card",
                h3 { "Git Repository & Ticket Storage" }
                div { class: "fields",
                    div { class: "tb",
                        select {
                            value: "{edit_provider}",
                            onchange: move |e| edit_provider.set(e.value()),
                            option { value: "veco", "veco" }
                            option { value: "github", "github" }
                            option { value: "gitlab", "gitlab" }
                            option { value: "gitea", "gitea" }
                            option { value: "git", "git" }
                        }
                        input {
                            placeholder: "owner/repo",
                            value: "{edit_binding}",
                            oninput: move |e| edit_binding.set(e.value()),
                        }
                        input {
                            style: "min-width: 260px;",
                            placeholder: "Clone URL (auto-filled for Veco)",
                            value: "{edit_repo_url}",
                            oninput: move |e| edit_repo_url.set(e.value()),
                        }
                    }
                    div { class: "tb",
                        select {
                            value: "{edit_storage}",
                            onchange: move |e| edit_storage.set(e.value()),
                            option { value: "local", "Local Desk DB only" }
                            option { value: "git", "In .git (orphan ref)" }
                        }
                        if edit_storage() == "git" {
                            input {
                                placeholder: "refs/desk/state",
                                value: "{edit_git_ref}",
                                oninput: move |e| edit_git_ref.set(e.value()),
                            }
                        }
                        button {
                            class: "btn primary sm",
                            onclick: {
                                let tr = transport.clone();
                                let pk = pkey.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let pk = pk.clone();
                                    let prov = edit_provider();
                                    let bind = edit_binding();
                                    let url = edit_repo_url();
                                    let st_mode = edit_storage();
                                    let gref = edit_git_ref();
                                    spawn(async move {
                                        let body = json!({
                                            "git_provider": prov,
                                            "repo_binding": if bind.trim().is_empty() { Value::Null } else { json!(bind) },
                                            "repo_url": if url.trim().is_empty() { Value::Null } else { json!(url) },
                                            "storage_mode": st_mode,
                                            "git_ref": gref,
                                        });
                                        match tr.request_json("PATCH", &format!("/bff/v1/desk/projects/{pk}"), Some(body)).await {
                                            Ok(_) => {
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Saved Git repository and storage settings"));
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
                                class: "btn ghost sm",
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
                                if syncing_git() { "Syncing..." } else { "Sync .git Now" }
                            }
                        }
                    }
                    if let Some(ref sha) = pd.project.last_git_sync_sha {
                        p { class: "mute", "Last .git commit: {sha} ({pd.project.last_git_sync_at.clone().unwrap_or_default()})" }
                    }
                    if let Some(ref err) = pd.project.last_git_sync_error {
                        p { style: "color: var(--err, #ef4444);", "Last sync note: {err}" }
                    }
                }
            }
            div { class: "card",
                h3 { "Import Tickets (CSV / Desk JSON / Jira JSON)" }
                div { class: "tb",
                    select {
                        value: "{import_fmt}",
                        onchange: move |e| import_fmt.set(e.value()),
                        option { value: "csv", "CSV" }
                        option { value: "json", "Desk JSON" }
                        option { value: "jira", "Jira JSON" }
                    }
                    button {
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
                    placeholder: "Paste CSV or JSON payload here...",
                    value: "{import_text}",
                    oninput: move |e| import_text.set(e.value()),
                }
            }
        }

        if subtab == "workflow" {
        // Workflow States & Transitions
        div { class: "card",
            h3 { "Workflow States & Transition Rules" }
            for ws in &pd.states {
                div { class: "tb",
                    span { class: "desk-col-dot", style: "background: {ws.color};" }
                    b { "{ws.name}" }
                    span { class: "chip", "{ws.category}" }
                    span { class: "mute", "{ws.slug}" }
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
                    class: "btn primary sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let sn = state_name();
                            let sc = state_cat();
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
            h4 { "Transition Rules ({pd.transitions.len()})" }
            for trule in &pd.transitions {
                {
                    let tid = trule.id.clone();
                    let tr = transport.clone();
                    let pk = pkey.clone();
                    rsx! {
                        div { class: "tb",
                            span { class: "chip", "{trule.name}" }
                            span { class: "mute", "validators: {trule.validators_json}" }
                            button {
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
                                "×"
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
                    option { value: "", "To State..." }
                    for s in &pd.states { option { value: "{s.id}", "{s.name}" } }
                }
                label {
                    input { r#type: "checkbox", checked: tr_req_res(), onchange: move |_| tr_req_res.set(!tr_req_res()) }
                    " Require resolution"
                }
                button {
                    class: "btn ghost sm",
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

        // Labels & Components
        div { class: "card",
            h3 { "Labels & Components" }
            div { class: "tb",
                for l in &pd.labels { span { class: "chip", style: "border-color: {l.color};", "{l.name}" } }
            }
            div { class: "tb",
                input { placeholder: "Label name", value: "{label_name}", oninput: move |e| label_name.set(e.value()) }
                input { placeholder: "#6366f1", value: "{label_color}", oninput: move |e| label_color.set(e.value()) }
                button {
                    class: "btn primary sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let ln = label_name();
                            let lc = label_color();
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
            h4 { "Components ({pd.components.len()})" }
            for c in &pd.components {
                div { class: "tb",
                    b { "{c.name}" }
                    span { class: "mute", "lead: {c.lead.clone().unwrap_or_else(|| \"-\".into())} ({c.default_assignee_mode})" }
                }
            }
            div { class: "tb",
                input { placeholder: "Component name", value: "{comp_name}", oninput: move |e| comp_name.set(e.value()) }
                input { placeholder: "Lead username", value: "{comp_lead}", oninput: move |e| comp_lead.set(e.value()) }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let cn = comp_name();
                            let cl = comp_lead();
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

        if subtab == "automation" {
        // Custom Fields & Templates
        div { class: "card",
            h3 { "Custom Fields & Ticket Templates" }
            for f in &pd.fields {
                div { class: "tb",
                    b { "{f.name}" }
                    span { class: "chip", "{f.field_type}" }
                    span { class: "mute", "cf.{f.slug}" }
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
                label {
                    input { r#type: "checkbox", checked: cf_req(), onchange: move |_| cf_req.set(!cf_req()) }
                    " Required"
                }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let n = cf_name();
                            let ft = cf_type();
                            let req = cf_req();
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
            h4 { "Templates ({pd.templates.len()})" }
            for tpl in &pd.templates {
                div { class: "tb", b { "{tpl.name}" } span { class: "chip", "{tpl.kind}" } }
            }
            div { class: "tb",
                input { placeholder: "Template name", value: "{tpl_name}", oninput: move |e| tpl_name.set(e.value()) }
                select {
                    value: "{tpl_kind}",
                    onchange: move |e| tpl_kind.set(e.value()),
                    for k in ["bug", "task", "story", "epic", "incident"] { option { value: "{k}", "{k}" } }
                }
                input { placeholder: "Default body Markdown", value: "{tpl_body}", oninput: move |e| tpl_body.set(e.value()) }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let n = tpl_name();
                            let k = tpl_kind();
                            let b = tpl_body();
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

        // Automations & SLA Policies
        div { class: "card",
            h3 { "Automations & SLA Policies" }
            h4 { "Automation Rules ({pd.automations.len()})" }
            for r in &pd.automations {
                div { class: "tb", b { "{r.name}" } span { class: "chip", "{r.trigger_event} → {r.action_type}" } }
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
                input { placeholder: "Action value (label/user/state)", value: "{auto_val}", oninput: move |e| auto_val.set(e.value()) }
                button {
                    class: "btn ghost sm",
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
                    "Add Automation"
                }
            }

            h4 { "SLA Policies ({pd.sla_policies.len()})" }
            for s in &pd.sla_policies {
                div { class: "tb", b { "{s.name}" } span { class: "chip", "{s.match_dql}" } span { class: "mute", "res: {s.resolution_mins.unwrap_or(0)}m" } }
            }
            div { class: "tb",
                input { placeholder: "Policy name", value: "{sla_name}", oninput: move |e| sla_name.set(e.value()) }
                input { placeholder: "Match (e.g. kind:bug)", value: "{sla_dql}", oninput: move |e| sla_dql.set(e.value()) }
                input { style: "width: 90px;", placeholder: "Res mins", value: "{sla_res_mins}", oninput: move |e| sla_res_mins.set(e.value()) }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let n = sla_name();
                            let d = sla_dql();
                            let mins: i64 = sla_res_mins().parse().unwrap_or(240);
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

        if subtab == "access" {
        div { class: "card",
            h3 { "Project Members (RBAC) & Intake Forms" }
            h4 { "Project Members / RBAC ({pd.members.len()})" }
            for m in &pd.members {
                div { class: "tb", b { "{m.principal}" } span { class: "chip", "{m.role}" } }
            }
            div { class: "tb",
                input { placeholder: "Username", value: "{mem_sub}", oninput: move |e| mem_sub.set(e.value()) }
                select {
                    value: "{mem_role}",
                    onchange: move |e| mem_role.set(e.value()),
                    for r in ["viewer", "reporter", "member", "maintainer", "admin"] { option { value: "{r}", "{r}" } }
                }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let s = mem_sub();
                            let r = mem_role();
                            spawn(async move {
                                let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/members"), Some(json!({ "principal": s, "role": r }))).await;
                                mem_sub.set(String::new());
                                on_refresh.call(());
                            });
                        }
                    },
                    "Add Member"
                }
            }

            h4 { "Intake Forms ({pd.intake_forms.len()})" }
            for f in &pd.intake_forms {
                div { class: "tb", b { "{f.title}" } code { "/api/v1/intake/{f.slug}" } }
            }
            div { class: "tb",
                input { placeholder: "slug (e.g. support)", value: "{intake_slug}", oninput: move |e| intake_slug.set(e.value()) }
                input { placeholder: "Form title", value: "{intake_title}", oninput: move |e| intake_title.set(e.value()) }
                button {
                    class: "btn ghost sm",
                    onclick: {
                        let tr = transport.clone();
                        let pk = pkey.clone();
                        move |_| {
                            let tr = tr.clone();
                            let pk = pk.clone();
                            let sl = intake_slug();
                            let ti = intake_title();
                            spawn(async move {
                                let _ = tr.request_json("POST", &format!("/bff/v1/desk/projects/{pk}/intake-forms"), Some(json!({ "slug": sl, "title": ti, "public_enabled": true, "require_auth": false }))).await;
                                intake_slug.set(String::new());
                                intake_title.set(String::new());
                                on_refresh.call(());
                            });
                        }
                    },
                    "Create Intake Form"
                }
            }
        }
        }
    }
}

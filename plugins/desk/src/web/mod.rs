//! Dioxus 0.7 WASM web plugin entry point and workspace shell for `desk`.

mod admin;
mod board;
mod drawer;
mod markdown;
mod planning;
mod reports;

use crate::{
    protocol::{
        CycleWithMetrics, GitRepoListResponse, GitRepoOption, MilestoneWithMetrics,
        NotificationItem, Project, ProjectDetail, SavedView, TicketDetail, TicketSummary,
    },
    web::{
        admin::{InboxView, ListView, SettingsView, TriageView},
        board::BoardView,
        drawer::TicketDrawer,
        planning::{BacklogView, CalendarView, CyclesView, RoadmapView},
        reports::{DashboardView, ReportsView},
    },
};
use dioxus::prelude::*;
use halo_core::{HaloTransport, PaletteItem, PaletteKind};
use halo_plugin::{
    kit::{
        Icon, PageBand, ShortcutHint, SseHandle, SshKeysPanel, bind_window_keydown, open_sse,
        set_palette_items, set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub struct DeskWebPlugin;

impl HaloWebPlugin for DeskWebPlugin {
    fn id(&self) -> &'static str {
        "desk"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn nav_tabs(&self) -> Vec<(String, String)> {
        crate::manifest()
            .nav
            .into_iter()
            .map(|n| (n.id, n.label))
            .collect()
    }

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab.split(':').next().unwrap_or(tab) {
            "work" | "board" | "backlog" | "list" | "new-ticket" | "new-project" => "work",
            "plan" | "cycles" | "roadmap" | "calendar" => "plan",
            "insights" | "dashboard" | "reports" => "insights",
            "inbox" | "triage" => "inbox",
            "settings" => "settings",
            other => other,
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(session)
    }

    fn create_tabs(&self) -> Vec<(String, String, String)> {
        vec![
            (
                "new-ticket".to_owned(),
                "New ticket".to_owned(),
                "plus".to_owned(),
            ),
            (
                "new-project".to_owned(),
                "New project".to_owned(),
                "folder".to_owned(),
            ),
        ]
    }

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![
            ("settings".to_owned(), "Settings".to_owned()),
            ("ssh".to_owned(), "SSH Keys".to_owned()),
        ]
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let user = host
            .session
            .as_ref()
            .and_then(|s| s.identity.user.clone())
            .unwrap_or_default();
        rsx! {
            DeskView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_section: host.on_section,
                nav_seq: host.nav_seq,
                user,
                on_flash,
            }
        }
    }
}

fn storage_get(key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(key).ok().flatten())
        .filter(|v| !v.trim().is_empty())
}

fn storage_set(key: &str, val: &str) {
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = s.set_item(key, val);
    }
}

fn current_intake_slug(active_tab: &str) -> Option<String> {
    if let Some(slug) = active_tab.strip_prefix("intake:")
        && !slug.trim().is_empty()
    {
        return Some(slug.trim().to_owned());
    }
    let path = web_sys::window()?.location().pathname().ok()?;
    let slug = path.strip_prefix("/intake/")?.trim_matches('/');
    if slug.is_empty() || slug.contains('/') {
        None
    } else {
        Some(slug.to_owned())
    }
}

#[component]
fn DeskView(
    transport: BrowserTransport,
    active_tab: String,
    on_section: EventHandler<String>,
    nav_seq: u64,
    user: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut projects = use_signal(Vec::<Project>::new);
    let mut active_project = use_signal(|| storage_get("desk_active_project").unwrap_or_default());
    let mut project_detail = use_signal(|| Option::<ProjectDetail>::None);
    let mut tickets = use_signal(Vec::<TicketSummary>::new);
    let mut cycles = use_signal(Vec::<CycleWithMetrics>::new);
    let mut milestones = use_signal(Vec::<MilestoneWithMetrics>::new);
    let mut triage = use_signal(Vec::<TicketSummary>::new);
    let mut inbox = use_signal(Vec::<NotificationItem>::new);
    let mut saved_views = use_signal(Vec::<SavedView>::new);

    let mut dql_query = use_signal(String::new);
    let mut save_view_name = use_signal(String::new);
    let swimlane = use_signal(|| storage_get("desk_swimlane").unwrap_or_else(|| "none".to_owned()));
    let mut selected_keys = use_signal(BTreeSet::<String>::new);
    let mut open_ticket_key = use_signal(|| Option::<String>::None);
    let mut ticket_detail = use_signal(|| Option::<TicketDetail>::None);
    let mut changelog_md = use_signal(|| Option::<String>::None);
    let mut reload_seq = use_signal(|| 0u64);
    let mut sse_live = use_signal(|| false);
    let mut _sse_handle = use_signal(|| Option::<SseHandle>::None);
    let mut loading = use_signal(|| true);

    // New project / new ticket form state.
    let mut new_proj_key = use_signal(String::new);
    let mut new_proj_name = use_signal(String::new);
    let mut new_proj_provider = use_signal(|| "veco".to_owned());
    let mut new_proj_repo = use_signal(String::new);
    let mut new_proj_url = use_signal(String::new);
    let mut new_proj_storage = use_signal(|| "local".to_owned());
    let mut new_proj_git_ref = use_signal(|| "refs/desk/state".to_owned());
    let mut veco_repos = use_signal(Vec::<GitRepoOption>::new);
    let mut veco_repo_filter = use_signal(String::new);
    let mut veco_repos_loading = use_signal(|| false);

    let mut new_t_tpl = use_signal(String::new);
    let mut new_t_title = use_signal(String::new);
    let mut new_t_kind = use_signal(|| "task".to_owned());
    let mut new_t_prio = use_signal(|| "medium".to_owned());
    let mut new_t_desc = use_signal(String::new);
    let mut new_t_labels = use_signal(String::new);

    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "c".into(),
                label: "New ticket".into(),
            },
            ShortcutHint {
                keys: "r".into(),
                label: "Refresh data".into(),
            },
            ShortcutHint {
                keys: "Esc".into(),
                label: "Close drawer".into(),
            },
        ]);
        bind_window_keydown(move |k| match k {
            "c" => {
                on_section.call("new-ticket".to_owned());
                true
            }
            "r" => {
                let n = *reload_seq.peek() + 1;
                reload_seq.set(n);
                true
            }
            "Escape" => {
                if open_ticket_key.peek().is_some() {
                    open_ticket_key.set(None);
                    ticket_detail.set(None);
                    return true;
                }
                if changelog_md.peek().is_some() {
                    changelog_md.set(None);
                    return true;
                }
                false
            }
            _ => false,
        });
    });

    use_effect(move || {
        let p = active_project();
        if !p.is_empty() {
            storage_set("desk_active_project", &p);
        }
    });

    use_effect(move || {
        let sw = swimlane();
        if !sw.is_empty() {
            storage_set("desk_swimlane", &sw);
        }
    });

    use_effect(move || {
        let proj = active_project();
        let url = if proj.is_empty() {
            "/bff/v1/desk/events".to_owned()
        } else {
            format!("/bff/v1/desk/events?project={proj}")
        };
        let handle = open_sse(
            &url,
            &["desk"],
            move || sse_live.set(true),
            move || sse_live.set(false),
            move |_ev, _id, _data| {
                let n = *reload_seq.peek() + 1;
                reload_seq.set(n);
            },
        );
        _sse_handle.set(handle);
    });

    let tr_proj = transport.clone();
    use_effect(move || {
        let _tick = reload_seq();
        let _n = nav_seq;
        let tr = tr_proj.clone();
        spawn(async move {
            if let Ok(v) = tr.request_json("GET", "/bff/v1/desk/views", None).await
                && let Ok(list) = serde_json::from_value::<Vec<SavedView>>(v)
            {
                saved_views.set(list);
            }
            match tr.request_json("GET", "/bff/v1/desk/projects", None).await {
                Ok(val) => {
                    if let Ok(list) = serde_json::from_value::<Vec<Project>>(val) {
                        let items: Vec<PaletteItem> = list
                            .iter()
                            .map(|p| PaletteItem {
                                id: format!("proj:{}", p.key),
                                label: format!("{} — {}", p.key, p.name),
                                description: p
                                    .repo_binding
                                    .clone()
                                    .unwrap_or_else(|| "Desk project".into()),
                                icon: "kanban".into(),
                                kind: PaletteKind::Entity,
                                target: "tab:work:board".into(),
                                is_current: false,
                            })
                            .collect();
                        set_palette_items(items);
                        let cur = active_project.peek().clone();
                        let cur_exists = !cur.is_empty() && list.iter().any(|p| p.key == cur);
                        if !cur_exists && let Some(first) = list.first() {
                            active_project.set(first.key.clone());
                        }
                        projects.set(list);
                    }
                    loading.set(false);
                }
                Err(e) => {
                    loading.set(false);
                    on_flash.call(Flash::error(format!(
                        "Failed to load projects: {}",
                        e.message
                    )));
                }
            }
        });
    });

    let tr_repos = transport.clone();
    use_effect(move || {
        let _tick = reload_seq();
        let tr = tr_repos.clone();
        spawn(async move {
            veco_repos_loading.set(true);
            if let Ok(v) = tr
                .request_json(
                    "GET",
                    "/bff/v1/desk/integrations/git/repos?provider=veco",
                    None,
                )
                .await
                && let Ok(resp) = serde_json::from_value::<GitRepoListResponse>(v)
            {
                veco_repos.set(resp.repos);
            }
            veco_repos_loading.set(false);
        });
    });

    let tr_data = transport.clone();
    use_effect(move || {
        let _tick = reload_seq();
        let proj = active_project();
        let q = dql_query();
        let tr = tr_data.clone();
        spawn(async move {
            if let Ok(v) = tr.request_json("GET", "/bff/v1/desk/inbox", None).await
                && let Ok(list) = serde_json::from_value::<Vec<NotificationItem>>(v)
            {
                inbox.set(list);
            }
            if proj.is_empty() {
                return;
            }
            if let Ok(v) = tr
                .request_json("GET", &format!("/bff/v1/desk/projects/{proj}"), None)
                .await
                && let Ok(pd) = serde_json::from_value::<ProjectDetail>(v)
            {
                project_detail.set(Some(pd));
            }
            let ticket_url = if q.trim().is_empty() {
                format!("/bff/v1/desk/tickets?project={proj}")
            } else {
                let enc: String = q
                    .bytes()
                    .flat_map(|b| {
                        if b.is_ascii_alphanumeric()
                            || matches!(b, b'-' | b'_' | b'.' | b':' | b'@')
                        {
                            vec![b as char]
                        } else if b == b' ' {
                            vec!['+']
                        } else {
                            format!("%{b:02X}").chars().collect()
                        }
                    })
                    .collect();
                format!("/bff/v1/desk/tickets?project={proj}&q={enc}")
            };
            if let Ok(v) = tr.request_json("GET", &ticket_url, None).await
                && let Ok(list) = serde_json::from_value::<Vec<TicketSummary>>(v)
            {
                tickets.set(list);
            }
            if let Ok(v) = tr
                .request_json("GET", &format!("/bff/v1/desk/projects/{proj}/cycles"), None)
                .await
                && let Ok(list) = serde_json::from_value::<Vec<CycleWithMetrics>>(v)
            {
                cycles.set(list);
            }
            if let Ok(v) = tr
                .request_json(
                    "GET",
                    &format!("/bff/v1/desk/projects/{proj}/milestones"),
                    None,
                )
                .await
                && let Ok(list) = serde_json::from_value::<Vec<MilestoneWithMetrics>>(v)
            {
                milestones.set(list);
            }
            if let Ok(v) = tr
                .request_json("GET", &format!("/bff/v1/desk/projects/{proj}/triage"), None)
                .await
                && let Ok(list) = serde_json::from_value::<Vec<TicketSummary>>(v)
            {
                triage.set(list);
            }
        });
    });

    let tr_detail = transport.clone();
    use_effect(move || {
        let _tick = reload_seq();
        let maybe_key = open_ticket_key();
        let tr = tr_detail.clone();
        spawn(async move {
            let Some(k) = maybe_key else {
                ticket_detail.set(None);
                return;
            };
            if let Ok(v) = tr
                .request_json("GET", &format!("/bff/v1/desk/tickets/{k}"), None)
                .await
                && let Ok(td) = serde_json::from_value::<TicketDetail>(v)
            {
                ticket_detail.set(Some(td));
            }
        });
    });

    if let Some(slug) = current_intake_slug(&active_tab) {
        return rsx! {
            IntakePublicView {
                transport: transport.clone(),
                slug,
                on_flash,
            }
        };
    }

    if active_tab == "ssh" {
        return rsx! {
            div { class: "desk-shell",
                PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
                SshKeysPanel { transport: transport.clone(), on_flash }
            }
        };
    }

    let states = project_detail().map(|d| d.states).unwrap_or_default();
    let templates = project_detail().map(|d| d.templates).unwrap_or_default();
    let unread_count = inbox().iter().filter(|n| n.read_at.is_none()).count();
    let triage_count = triage().len();
    let ticket_count = tickets().len();
    let bump_reload = move |_| {
        let n = *reload_seq.peek() + 1;
        reload_seq.set(n);
    };

    // Resolve top-level group + active sub-tab (supports direct aliases like `backlog` or `work:backlog`).
    let (group, subtab) = match active_tab.as_str() {
        "new-project" => ("new-project", ""),
        "new-ticket" => ("new-ticket", ""),
        "work" | "work:board" | "board" | "" => ("work", "board"),
        "work:backlog" | "backlog" => ("work", "backlog"),
        "work:list" | "list" => ("work", "list"),
        "plan" | "plan:cycles" | "cycles" => ("plan", "cycles"),
        "plan:roadmap" | "roadmap" => ("plan", "roadmap"),
        "plan:calendar" | "calendar" => ("plan", "calendar"),
        "insights" | "insights:dashboard" | "dashboard" => ("insights", "dashboard"),
        "insights:reports" | "reports" => ("insights", "reports"),
        "inbox" | "inbox:notifications" => ("inbox", "notifications"),
        "inbox:triage" | "triage" => ("inbox", "triage"),
        "settings" | "settings:general" => ("settings", "general"),
        "settings:workflow" => ("settings", "workflow"),
        "settings:automation" => ("settings", "automation"),
        "settings:access" => ("settings", "access"),
        _ => ("work", "board"),
    };

    rsx! {
        div { class: "desk-shell",
            // Compact workspace bar + inline sub-group switcher
            div { class: "desk-bar",
                select {
                    value: "{active_project}",
                    onchange: move |e| {
                        active_project.set(e.value());
                        selected_keys.set(BTreeSet::new());
                    },
                    if projects().is_empty() { option { value: "", "No projects yet" } }
                    for p in projects() { option { value: "{p.key}", "{p.key} — {p.name}" } }
                }
                if group == "work" {
                    div { class: "desk-subnav",
                        button {
                            class: if subtab == "board" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("work:board".to_owned()),
                            "Board"
                            span { class: "desk-subcount", "{ticket_count}" }
                        }
                        button {
                            class: if subtab == "backlog" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("work:backlog".to_owned()),
                            "Backlog"
                        }
                        button {
                            class: if subtab == "list" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("work:list".to_owned()),
                            "List"
                        }
                    }
                } else if group == "plan" {
                    div { class: "desk-subnav",
                        button {
                            class: if subtab == "cycles" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("plan:cycles".to_owned()),
                            "Cycles"
                        }
                        button {
                            class: if subtab == "roadmap" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("plan:roadmap".to_owned()),
                            "Roadmap"
                        }
                        button {
                            class: if subtab == "calendar" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("plan:calendar".to_owned()),
                            "Calendar"
                        }
                    }
                } else if group == "insights" {
                    div { class: "desk-subnav",
                        button {
                            class: if subtab == "dashboard" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("insights:dashboard".to_owned()),
                            "Dashboard"
                        }
                        button {
                            class: if subtab == "reports" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("insights:reports".to_owned()),
                            "Reports"
                        }
                    }
                } else if group == "inbox" {
                    div { class: "desk-subnav",
                        button {
                            class: if subtab == "notifications" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("inbox:notifications".to_owned()),
                            "Notifications"
                            if unread_count > 0 { span { class: "desk-subcount", "{unread_count}" } }
                        }
                        button {
                            class: if subtab == "triage" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("inbox:triage".to_owned()),
                            "Triage"
                            if triage_count > 0 { span { class: "desk-subcount", "{triage_count}" } }
                        }
                    }
                } else if group == "settings" {
                    div { class: "desk-subnav",
                        button {
                            class: if subtab == "general" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("settings:general".to_owned()),
                            "General"
                        }
                        button {
                            class: if subtab == "workflow" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("settings:workflow".to_owned()),
                            "Workflow"
                        }
                        button {
                            class: if subtab == "automation" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("settings:automation".to_owned()),
                            "Automation & Fields"
                        }
                        button {
                            class: if subtab == "access" { "desk-subtab on" } else { "desk-subtab" },
                            onclick: move |_| on_section.call("settings:access".to_owned()),
                            "Access & Intake"
                        }
                    }
                }
                div { style: "margin-left: auto; display: flex; align-items: center; gap: var(--s2);",
                    if let Some(pd) = project_detail() {
                        if let Some(ref rb) = pd.project.repo_binding {
                            span { class: "chip",
                                "{rb} · "
                                if pd.project.effective_storage_mode() == "git" { ".git" } else { "local" }
                            }
                        }
                    }
                    span { class: if sse_live() { "pill ok" } else { "pill none" },
                        if sse_live() { "LIVE" } else { "OFFLINE" }
                    }
                    button {
                        class: "btn primary sm",
                        onclick: move |_| on_section.call("new-ticket".to_owned()),
                        Icon { name: "plus".to_owned(), size: 13 }
                        " New Ticket"
                    }
                    button { class: "btn ghost sm", onclick: move |_| on_section.call("new-project".to_owned()), "New Project" }
                }
            }

            if let Some(pd) = project_detail() {
                if !pd.project.has_bound_repo() && active_tab != "new-project" && group != "settings" {
                    div { class: "card", style: "border-color: var(--err, #ef4444);",
                        div { class: "tb",
                            b { "Git repository required for {pd.project.key}" }
                            span { class: "mute", "Creating and editing tickets is blocked until a Git repository is bound." }
                            button {
                                class: "btn primary sm",
                                onclick: move |_| on_section.call("settings:general".to_owned()),
                                "Bind Git Repository"
                            }
                        }
                    }
                }
            }

            // DQL Filter & Saved Views bar (shown only on Work views)
            if group == "work" && !projects().is_empty() {
                div { class: "desk-filter-bar",
                    input {
                        class: "desk-dql",
                        placeholder: "Filter DQL: priority>=high assignee:@me cf.env:prod component:api",
                        value: "{dql_query}",
                        oninput: move |e| dql_query.set(e.value()),
                    }
                    button { class: "fpill", onclick: move |_| dql_query.set("assignee:@me status:open".into()), "My Open" }
                    button { class: "fpill", onclick: move |_| dql_query.set("watcher:@me status:open".into()), "Watching" }
                    button { class: "fpill", onclick: move |_| dql_query.set("has:veco".into()), "Veco" }
                    button { class: "fpill", onclick: move |_| dql_query.set("has:cast".into()), "Cast CI" }
                    if !dql_query().is_empty() {
                        button { class: "btn ghost sm", onclick: move |_| dql_query.set(String::new()), "Clear" }
                    }
                    for sv in saved_views() {
                        {
                            let qv = sv.query.clone();
                            let vid = sv.id.clone();
                            let tr = transport.clone();
                            rsx! {
                                span { class: "desk-view-chip",
                                    button {
                                        class: if dql_query() == sv.query && !sv.query.is_empty() { "fpill on" } else { "fpill" },
                                        onclick: move |_| dql_query.set(qv.clone()),
                                        "{sv.name}"
                                    }
                                    button {
                                        class: "btn ghost sm",
                                        onclick: move |_| {
                                            let tr = tr.clone();
                                            let vid = vid.clone();
                                            spawn(async move {
                                                let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/views/{vid}"), None).await;
                                                let n = *reload_seq.peek() + 1;
                                                reload_seq.set(n);
                                            });
                                        },
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                    if !dql_query().is_empty() {
                        input {
                            style: "width: 130px;",
                            placeholder: "Save view as...",
                            value: "{save_view_name}",
                            oninput: move |e| save_view_name.set(e.value()),
                        }
                        button {
                            class: "btn ghost sm",
                            onclick: {
                                let tr = transport.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let n = save_view_name();
                                    let q = dql_query();
                                    let pk = active_project();
                                    if n.trim().is_empty() { return; }
                                    spawn(async move {
                                        let _ = tr.request_json(
                                            "POST",
                                            "/bff/v1/desk/views",
                                            Some(json!({ "project_key": pk, "name": n, "query": q, "shared": true })),
                                        ).await;
                                        save_view_name.set(String::new());
                                        let nxt = *reload_seq.peek() + 1;
                                        reload_seq.set(nxt);
                                    });
                                }
                            },
                            "Save"
                        }
                    }
                }
            }

            if loading() {
                div { class: "card", "Loading Desk workspace..." }
            } else if active_tab == "new-project" || projects().is_empty() {
                {
                    let filter_lc = veco_repo_filter().trim().to_ascii_lowercase();
                    let filtered_repos: Vec<GitRepoOption> = veco_repos()
                        .into_iter()
                        .filter(|r| {
                            filter_lc.is_empty()
                                || r.full_name.to_ascii_lowercase().contains(&filter_lc)
                                || r.description.to_ascii_lowercase().contains(&filter_lc)
                        })
                        .collect();
                    let provider_now = new_proj_provider();
                    let has_repo = !new_proj_repo().trim().is_empty() || !new_proj_url().trim().is_empty();
                    let can_create = !new_proj_key().trim().is_empty()
                        && !new_proj_name().trim().is_empty()
                        && has_repo;
                    rsx! {
                        div { class: "card",
                            h3 { "Create Git-Backed Desk Project" }
                            p { class: "mute", "Every Desk project must be bound to a Git repository. Choose whether tickets stay local to Desk SQLite or are persisted inside the repository under an orphan Git ref (refs/desk/state)." }
                            div { class: "fields",
                                label { "Git Provider (required)" }
                                div { class: "tb",
                                    button {
                                        class: if provider_now == "veco" { "fpill on" } else { "fpill" },
                                        onclick: move |_| new_proj_provider.set("veco".into()),
                                        "Veco (veco.bresilla.com)"
                                    }
                                    button {
                                        class: if provider_now != "veco" { "fpill on" } else { "fpill" },
                                        onclick: move |_| {
                                            if new_proj_provider() == "veco" {
                                                new_proj_provider.set("git".into());
                                            }
                                        },
                                        "Custom Git Remote (GitHub / GitLab / Gitea / Git)"
                                    }
                                }

                                if provider_now == "veco" {
                                    label { "Select Veco Repository *" }
                                    if !veco_repos().is_empty() {
                                        input {
                                            value: "{veco_repo_filter}",
                                            placeholder: "Filter Veco repositories...",
                                            oninput: move |e| veco_repo_filter.set(e.value()),
                                        }
                                        select {
                                            value: "{new_proj_repo}",
                                            onchange: move |e| {
                                                let chosen = e.value();
                                                new_proj_repo.set(chosen.clone());
                                                if let Some(opt) = veco_repos().into_iter().find(|r| r.full_name == chosen) {
                                                    new_proj_url.set(opt.clone_url);
                                                    let repo_short = opt.name.trim();
                                                    if new_proj_name().trim().is_empty() && !repo_short.is_empty() {
                                                        new_proj_name.set(repo_short.to_owned());
                                                    }
                                                    if new_proj_key().trim().is_empty() {
                                                        let suggested: String = repo_short
                                                            .chars()
                                                            .filter(|c| c.is_ascii_alphanumeric())
                                                            .take(6)
                                                            .collect::<String>()
                                                            .to_ascii_uppercase();
                                                        if suggested.len() >= 2 {
                                                            new_proj_key.set(suggested);
                                                        }
                                                    }
                                                }
                                            },
                                            option { value: "", "-- Choose a repository from Veco --" }
                                            for r in filtered_repos {
                                                option { value: "{r.full_name}", "{r.full_name}" }
                                            }
                                        }
                                    } else if veco_repos_loading() {
                                        p { class: "mute", "Loading repositories from Veco..." }
                                    }
                                    label { "Repository Slug (owner/repo) *" }
                                    input {
                                        value: "{new_proj_repo}",
                                        placeholder: "servworks/desk",
                                        oninput: move |e| new_proj_repo.set(e.value()),
                                    }
                                } else {
                                    label { "Remote Provider" }
                                    select {
                                        value: "{new_proj_provider}",
                                        onchange: move |e| new_proj_provider.set(e.value()),
                                        option { value: "git", "Generic Git" }
                                        option { value: "github", "GitHub" }
                                        option { value: "gitlab", "GitLab" }
                                        option { value: "gitea", "Gitea" }
                                    }
                                    label { "Git Clone URL *" }
                                    input {
                                        value: "{new_proj_url}",
                                        placeholder: "https://github.com/org/repo.git or ssh://git@host/org/repo.git",
                                        oninput: move |e| new_proj_url.set(e.value()),
                                    }
                                    label { "Repository Slug (optional, inferred from URL)" }
                                    input {
                                        value: "{new_proj_repo}",
                                        placeholder: "org/repo",
                                        oninput: move |e| new_proj_repo.set(e.value()),
                                    }
                                }

                                label { "Project Key (2-10 letters, e.g. DESK) *" }
                                input { value: "{new_proj_key}", placeholder: "DESK", oninput: move |e| new_proj_key.set(e.value()) }
                                label { "Project Name *" }
                                input { value: "{new_proj_name}", placeholder: "Desk Issue Tracker", oninput: move |e| new_proj_name.set(e.value()) }

                                label { "Ticket Storage Mode" }
                                div { class: "tb",
                                    button {
                                        class: if new_proj_storage() == "local" { "fpill on" } else { "fpill" },
                                        onclick: move |_| new_proj_storage.set("local".into()),
                                        "Local Desk DB only"
                                    }
                                    button {
                                        class: if new_proj_storage() == "git" { "fpill on" } else { "fpill" },
                                        onclick: move |_| new_proj_storage.set("git".into()),
                                        "Store in .git (refs/desk/state)"
                                    }
                                }
                                if new_proj_storage() == "git" {
                                    label { "Orphan Git Ref" }
                                    input {
                                        value: "{new_proj_git_ref}",
                                        placeholder: "refs/desk/state",
                                        oninput: move |e| new_proj_git_ref.set(e.value()),
                                    }
                                    p { class: "mute", "Tickets and comments are committed as JSON trees under this orphan Git ref — never touching main or working branches." }
                                } else {
                                    p { class: "mute", "Tickets stay in Desk SQLite and link to commits, PRs, CI runs, and releases without writing to .git." }
                                }

                                if !has_repo {
                                    p { class: "mute", "Select or enter a Git repository to enable project creation." }
                                }
                                button {
                                    class: "btn primary",
                                    disabled: !can_create,
                                    onclick: {
                                        let tr = transport.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = new_proj_key();
                                            let n = new_proj_name();
                                            let prov = new_proj_provider();
                                            let r = new_proj_repo();
                                            let u = new_proj_url();
                                            let st_mode = new_proj_storage();
                                            let gref = new_proj_git_ref();
                                            spawn(async move {
                                                let body = json!({
                                                    "key": k,
                                                    "name": n,
                                                    "git_provider": prov,
                                                    "repo_binding": if r.trim().is_empty() { Value::Null } else { json!(r) },
                                                    "repo_url": if u.trim().is_empty() { Value::Null } else { json!(u) },
                                                    "storage_mode": st_mode,
                                                    "git_ref": gref,
                                                });
                                                match tr.request_json("POST", "/bff/v1/desk/projects", Some(body)).await {
                                                    Ok(v) => {
                                                        let created_key = v["key"].as_str().unwrap_or("").to_owned();
                                                        new_proj_key.set(String::new());
                                                        new_proj_name.set(String::new());
                                                        new_proj_repo.set(String::new());
                                                        new_proj_url.set(String::new());
                                                        new_proj_storage.set("local".into());
                                                        new_proj_git_ref.set("refs/desk/state".into());
                                                        active_project.set(created_key.clone());
                                                        let nxt = *reload_seq.peek() + 1;
                                                        reload_seq.set(nxt);
                                                        on_flash.call(Flash::success(format!("Created project {created_key}")));
                                                        on_section.call("work:board".to_owned());
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Create Project"
                                }
                            }
                        }
                    }
                }
            } else if active_tab == "new-ticket" {
                div { class: "card",
                    h3 { "Create Ticket in {active_project}" }
                    div { class: "fields",
                        if !templates.is_empty() {
                            label { "Apply Template" }
                            select {
                                value: "{new_t_tpl}",
                                onchange: move |e| new_t_tpl.set(e.value()),
                                option { value: "", "(No template)" }
                                for tpl in &templates { option { value: "{tpl.id}", "{tpl.name} ({tpl.kind})" } }
                            }
                        }
                        label { "Title" }
                        input { value: "{new_t_title}", placeholder: "Short summary of the work", oninput: move |e| new_t_title.set(e.value()) }
                        div { class: "tb",
                            select {
                                value: "{new_t_kind}",
                                onchange: move |e| new_t_kind.set(e.value()),
                                for k in ["task", "bug", "story", "epic", "chore", "incident"] { option { value: "{k}", "{k}" } }
                            }
                            select {
                                value: "{new_t_prio}",
                                onchange: move |e| new_t_prio.set(e.value()),
                                for p in ["urgent", "high", "medium", "low", "none"] { option { value: "{p}", "{p}" } }
                            }
                            input { value: "{new_t_labels}", placeholder: "Labels (comma separated)", oninput: move |e| new_t_labels.set(e.value()) }
                        }
                        label { "Description (Markdown)" }
                        textarea { rows: 6, value: "{new_t_desc}", placeholder: "Details, acceptance criteria, @mentions...", oninput: move |e| new_t_desc.set(e.value()) }
                        div { class: "tb",
                            button {
                                class: "btn primary",
                                onclick: {
                                    let tr = transport.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let proj = active_project();
                                        let title = new_t_title();
                                        let kind = new_t_kind();
                                        let prio = new_t_prio();
                                        let desc = new_t_desc();
                                        let tpl = new_t_tpl();
                                        let labels: Vec<String> = new_t_labels()
                                            .split(',')
                                            .map(|s| s.trim().to_owned())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        spawn(async move {
                                            let body = json!({
                                                "project": proj,
                                                "title": title,
                                                "kind": kind,
                                                "priority": prio,
                                                "description_md": desc,
                                                "labels": labels,
                                                "template_id": if tpl.is_empty() { Value::Null } else { json!(tpl) },
                                            });
                                            match tr.request_json("POST", "/bff/v1/desk/tickets", Some(body)).await {
                                                Ok(v) => {
                                                    let key = v["key_text"].as_str().unwrap_or("").to_owned();
                                                    new_t_title.set(String::new());
                                                    new_t_desc.set(String::new());
                                                    new_t_labels.set(String::new());
                                                    new_t_tpl.set(String::new());
                                                    let nxt = *reload_seq.peek() + 1;
                                                    reload_seq.set(nxt);
                                                    on_flash.call(Flash::success(format!("Created {key}")));
                                                    on_section.call("work:board".to_owned());
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Create Ticket"
                            }
                            button { class: "btn ghost", onclick: move |_| on_section.call("work:board".to_owned()), "Cancel" }
                        }
                    }
                }
            } else if group == "work" && subtab == "backlog" {
                BacklogView {
                    transport: transport.clone(),
                    project: active_project(),
                    cycles: cycles(),
                    tickets: tickets(),
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "work" && subtab == "list" {
                ListView {
                    transport: transport.clone(),
                    tickets: tickets(),
                    states: states.clone(),
                    selected_keys,
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "plan" && subtab == "cycles" {
                CyclesView {
                    transport: transport.clone(),
                    project: active_project(),
                    cycles: cycles(),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "plan" && subtab == "roadmap" {
                RoadmapView {
                    transport: transport.clone(),
                    project: active_project(),
                    milestones: milestones(),
                    tickets: tickets(),
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_changelog: move |md: String| changelog_md.set(Some(md)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "plan" && subtab == "calendar" {
                CalendarView {
                    tickets: tickets(),
                    milestones: milestones(),
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                }
            } else if group == "insights" && subtab == "reports" {
                ReportsView {
                    transport: transport.clone(),
                    project: active_project(),
                }
            } else if group == "insights" {
                DashboardView {
                    transport: transport.clone(),
                    project: active_project(),
                }
            } else if group == "inbox" && subtab == "triage" {
                TriageView {
                    transport: transport.clone(),
                    items: triage(),
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "inbox" {
                InboxView {
                    transport: transport.clone(),
                    items: inbox(),
                    unread_count,
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if group == "settings" {
                SettingsView {
                    transport: transport.clone(),
                    detail: project_detail(),
                    subtab: subtab.to_owned(),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else {
                BoardView {
                    transport: transport.clone(),
                    active_project: active_project(),
                    states: states.clone(),
                    tickets: tickets(),
                    swimlane,
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            }

            if let Some(detail) = ticket_detail() {
                TicketDrawer {
                    transport: transport.clone(),
                    detail,
                    project_detail: project_detail(),
                    all_projects: projects(),
                    cycles: cycles(),
                    milestones: milestones(),
                    user: user.clone(),
                    on_close: move |_| {
                        open_ticket_key.set(None);
                        ticket_detail.set(None);
                    },
                    on_open_key: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            }

            if let Some(md) = changelog_md() {
                div {
                    class: "modal-backdrop",
                    onclick: move |_| changelog_md.set(None),
                    div {
                        class: "modal-card",
                        onclick: move |e| e.stop_propagation(),
                        h3 { "Generated Release Changelog" }
                        pre { "{md}" }
                        button { class: "btn primary sm", onclick: move |_| changelog_md.set(None), "Close" }
                    }
                }
            }
        }
    }
}

#[component]
fn IntakePublicView(
    transport: BrowserTransport,
    slug: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut form_meta = use_signal(|| Option::<Value>::None);
    let mut title = use_signal(String::new);
    let mut description_md = use_signal(String::new);
    let mut reporter_name = use_signal(String::new);
    let mut submitted_key = use_signal(|| Option::<String>::None);
    let mut err_msg = use_signal(|| Option::<String>::None);

    let tr_load = transport.clone();
    let slug_load = slug.clone();
    use_effect(move || {
        let tr = tr_load.clone();
        let sl = slug_load.clone();
        spawn(async move {
            match tr
                .request_json("GET", &format!("/bff/v1/desk/intake/{sl}"), None)
                .await
            {
                Ok(v) => form_meta.set(Some(v)),
                Err(e) => err_msg.set(Some(e.message)),
            }
        });
    });

    let heading = form_meta()
        .as_ref()
        .and_then(|v| v["title"].as_str())
        .unwrap_or("Intake Request")
        .to_owned();
    let desc = form_meta()
        .as_ref()
        .and_then(|v| v["description"].as_str())
        .unwrap_or("")
        .to_owned();

    rsx! {
        div { class: "desk-shell",
            PageBand { title: heading, icon: "inbox".to_owned() }
            if let Some(err) = err_msg() {
                div { class: "card", p { class: "muted", "{err}" } }
            } else if let Some(key) = submitted_key() {
                div { class: "card",
                    h3 { "Request Submitted" }
                    p { "Tracked as " strong { "{key}" } " in project triage." }
                    button {
                        class: "btn ghost sm",
                        onclick: move |_| {
                            submitted_key.set(None);
                            title.set(String::new());
                            description_md.set(String::new());
                        },
                        "Submit Another"
                    }
                }
            } else {
                div { class: "card fields",
                    if !desc.is_empty() { p { class: "muted", "{desc}" } }
                    label { "Summary" }
                    input {
                        value: "{title}",
                        placeholder: "Short summary of your request",
                        oninput: move |e| title.set(e.value()),
                    }
                    label { "Your Name / Contact" }
                    input {
                        value: "{reporter_name}",
                        placeholder: "Optional name or handle",
                        oninput: move |e| reporter_name.set(e.value()),
                    }
                    label { "Details (Markdown)" }
                    textarea {
                        rows: 6,
                        value: "{description_md}",
                        placeholder: "Describe steps, context, or desired outcome...",
                        oninput: move |e| description_md.set(e.value()),
                    }
                    button {
                        class: "btn primary",
                        onclick: {
                            let tr = transport.clone();
                            let sl = slug.clone();
                            move |_| {
                                let tr = tr.clone();
                                let sl = sl.clone();
                                let t = title();
                                let d = description_md();
                                let r = reporter_name();
                                if t.trim().is_empty() {
                                    on_flash.call(Flash::error("Summary is required"));
                                    return;
                                }
                                spawn(async move {
                                    let body = json!({
                                        "title": t,
                                        "description_md": d,
                                        "reporter_name": if r.trim().is_empty() { Value::Null } else { json!(r) },
                                    });
                                    match tr
                                        .request_json("POST", &format!("/bff/v1/desk/intake/{sl}"), Some(body))
                                        .await
                                    {
                                        Ok(v) => {
                                            let key = v["key_text"].as_str().unwrap_or("submitted").to_owned();
                                            submitted_key.set(Some(key));
                                            on_flash.call(Flash::success("Request submitted"));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Submit Request"
                    }
                }
            }
        }
    }
}

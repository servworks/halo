//! Complete Jira Software workspace shell for `desk` (Halo Dioxus 0.7 WASM plugin).

mod admin;
mod agents;
mod board;
mod drawer;
mod jira;
mod markdown;
mod planning;
mod plans;
mod reports;

use crate::{
    protocol::{
        CycleWithMetrics, GitAccount, GitRepoListResponse, GitRepoOption, MilestoneWithMetrics,
        NotificationItem, Project, ProjectDetail, SavedView, ServerSshKeyInfo, TicketDetail,
        TicketSummary,
    },
    web::{
        admin::{InboxView, ListView, SettingsView, TriageView},
        agents::AgentsView,
        board::BoardView,
        drawer::{IssueViewMode, TicketDrawer},
        jira::{CreateIssueModal, IssueTypeIcon, PriorityIcon, ProjectAvatar, StatusLozenge},
        planning::{BacklogView, CalendarView, CodeView, ReleasesView, RoadmapView},
        plans::PlansView,
        reports::{DashboardView, ReportsView},
    },
};
use dioxus::prelude::*;
use halo_core::{HaloTransport, PaletteItem, PaletteKind};
use halo_plugin::{
    kit::{
        Badge, EmptyState, FilterField, Icon, LiveStatusPill, ModalLayer, PageBand, ShortcutHint,
        SkeletonRows, SseHandle, SshKeysPanel, bind_window_keydown, open_sse, set_palette_items,
        set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone};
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
            "your-work" | "inbox" | "triage" => "your-work",
            "filters" => "filters",
            "dashboards" => "dashboards",
            "settings" => "settings",
            "ssh" => "ssh",
            _ => "projects",
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(session)
    }

    fn create_tabs(&self, _is_admin: bool) -> Vec<(String, String, String)> {
        vec![
            (
                "new-ticket".to_owned(),
                "Create issue".to_owned(),
                "plus".to_owned(),
            ),
            (
                "new-project".to_owned(),
                "Create project".to_owned(),
                "folder".to_owned(),
            ),
        ]
    }

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![
            ("settings:general".to_owned(), "Project settings".to_owned()),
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

fn project_display_name(project: Option<&Project>, fallback_key: &str) -> String {
    if let Some(p) = project {
        let trimmed = p.name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
        return p.key.clone();
    }
    fallback_key.to_owned()
}

fn suggest_project_from_repo(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    let repo = trimmed.rsplit(['/', ':']).next()?.trim();
    if repo.is_empty() {
        return None;
    }
    let key: String = repo
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect::<String>()
        .to_ascii_uppercase();
    let mut name = String::new();
    let mut cap = true;
    for ch in repo.chars() {
        if ch == '-' || ch == '_' {
            name.push(' ');
            cap = true;
        } else if cap {
            name.push(ch.to_ascii_uppercase());
            cap = false;
        } else {
            name.push(ch);
        }
    }
    Some((key, name.trim().to_owned()))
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
    let mut git_accounts = use_signal(Vec::<GitAccount>::new);
    let mut server_ssh_key = use_signal(ServerSshKeyInfo::default);

    let mut dql_query = use_signal(String::new);
    let mut save_view_name = use_signal(String::new);
    let swimlane = use_signal(|| storage_get("desk_swimlane").unwrap_or_else(|| "none".to_owned()));
    let mut sidebar_open = use_signal(|| true);
    let mut selected_keys = use_signal(BTreeSet::<String>::new);
    let mut open_ticket_key = use_signal(|| Option::<String>::None);
    let mut ticket_detail = use_signal(|| Option::<TicketDetail>::None);
    let mut show_create_modal = use_signal(|| false);
    let mut changelog_md = use_signal(|| Option::<String>::None);
    let mut reload_seq = use_signal(|| 0u64);
    let mut sse_live = use_signal(|| false);
    let mut live_enabled = use_signal(|| true);
    let mut _sse_handle = use_signal(|| Option::<SseHandle>::None);
    let mut loading = use_signal(|| true);

    // New project form state
    let mut new_proj_key = use_signal(String::new);
    let mut new_proj_name = use_signal(String::new);
    let mut new_proj_provider = use_signal(|| "veco".to_owned());
    let mut new_proj_account = use_signal(String::new);
    let mut new_proj_repo = use_signal(String::new);
    let mut new_proj_url = use_signal(String::new);
    let mut new_proj_storage = use_signal(|| "git".to_owned());
    let mut new_proj_git_ref = use_signal(|| "refs/desk/state".to_owned());
    let mut discovered_repos = use_signal(Vec::<GitRepoOption>::new);
    let mut discovery_auth = use_signal(|| false);
    let mut repo_filter = use_signal(String::new);
    let mut repos_loading = use_signal(|| false);

    // Your Work / Dashboards sub-tabs
    let mut your_work_tab = use_signal(|| "assigned".to_owned());
    let mut dash_tab = use_signal(|| "summary".to_owned());

    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "c".into(),
                label: "Create issue".into(),
            },
            ShortcutHint {
                keys: "r".into(),
                label: "Refresh".into(),
            },
            ShortcutHint {
                keys: "[".into(),
                label: "Toggle sidebar".into(),
            },
            ShortcutHint {
                keys: "Esc".into(),
                label: "Close modal / pane".into(),
            },
        ]);
        bind_window_keydown(move |k| match k {
            "c" => {
                show_create_modal.set(true);
                true
            }
            "[" => {
                let next = !*sidebar_open.peek();
                sidebar_open.set(next);
                true
            }
            "r" => {
                let n = *reload_seq.peek() + 1;
                reload_seq.set(n);
                true
            }
            "Escape" => {
                if *show_create_modal.peek() {
                    show_create_modal.set(false);
                    return true;
                }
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
        if !live_enabled() {
            _sse_handle.set(None);
            sse_live.set(false);
            return;
        }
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
    use_effect(use_reactive((&nav_seq,), move |(_n,)| {
        let _tick = reload_seq();
        let tr = tr_proj.clone();
        spawn(async move {
            if let Ok(v) = tr.request_json("GET", "/bff/v1/desk/views", None).await
                && let Ok(list) = serde_json::from_value::<Vec<SavedView>>(v)
            {
                saved_views.set(list);
            }
            if let Ok(v) = tr
                .request_json("GET", "/bff/v1/desk/integrations/git/accounts", None)
                .await
                && let Ok(list) = serde_json::from_value::<Vec<GitAccount>>(v)
            {
                git_accounts.set(list);
            }
            if let Ok(v) = tr
                .request_json("GET", "/bff/v1/desk/integrations/git/ssh-key", None)
                .await
                && let Ok(info) = serde_json::from_value::<ServerSshKeyInfo>(v)
            {
                server_ssh_key.set(info);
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
                                    .unwrap_or_else(|| "Unbound project".into()),
                                icon: "kanban".into(),
                                kind: PaletteKind::Entity,
                                target: format!("tab:project:{}", p.key),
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
    }));

    let tr_repos = transport.clone();
    let on_new_project_tab = active_tab == "new-project";
    use_effect(use_reactive((&on_new_project_tab,), move |(on_new_tab,)| {
        let need_repos = on_new_tab || projects().is_empty();
        let prov = new_proj_provider();
        let acct = new_proj_account();
        if !need_repos {
            return;
        }
        let tr = tr_repos.clone();
        spawn(async move {
            if prov == "git" {
                discovered_repos.set(Vec::new());
                discovery_auth.set(false);
                repos_loading.set(false);
                return;
            }
            repos_loading.set(true);
            let url = if acct.trim().is_empty() {
                format!("/bff/v1/desk/integrations/git/repos?provider={prov}")
            } else {
                format!("/bff/v1/desk/integrations/git/repos?provider={prov}&account_id={acct}")
            };
            match tr.request_json("GET", &url, None).await {
                Ok(v) => {
                    if let Ok(resp) = serde_json::from_value::<GitRepoListResponse>(v) {
                        discovery_auth.set(resp.auth_configured);
                        discovered_repos.set(resp.repos);
                    } else {
                        discovered_repos.set(Vec::new());
                    }
                }
                Err(_) => discovered_repos.set(Vec::new()),
            }
            repos_loading.set(false);
        });
    }));

    let tr_data = transport.clone();
    let apply_dql = matches!(active_tab.as_str(), "filters" | "issues");
    use_effect(use_reactive((&apply_dql,), move |(use_dql,)| {
        let _tick = reload_seq();
        let proj = active_project();
        let q = if use_dql { dql_query() } else { String::new() };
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
    }));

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

    let raw_tab = active_tab.clone();
    use_effect(use_reactive((&raw_tab,), move |(tab,)| {
        if let Some(proj_key) = tab.strip_prefix("project:")
            && !proj_key.is_empty()
        {
            active_project.set(proj_key.to_owned());
            on_section.call("board".to_owned());
        } else if tab == "new-ticket" {
            show_create_modal.set(true);
            on_section.call("board".to_owned());
        }
    }));

    if let Some(slug) = current_intake_slug(&active_tab) {
        return rsx! {
            IntakePublicView { transport: transport.clone(), slug, on_flash }
        };
    }

    if active_tab == "ssh" {
        return rsx! {
            PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    let states = project_detail().map(|d| d.states).unwrap_or_default();
    let templates = project_detail().map(|d| d.templates).unwrap_or_default();
    let unread_count = inbox().iter().filter(|n| n.read_at.is_none()).count();
    let triage_count = triage().len();
    let active_leases_count = tickets()
        .iter()
        .filter(|t| jira::is_lease_active(t.claim_expires_at.as_deref()))
        .count();
    let bump_reload = move |_| {
        let n = *reload_seq.peek() + 1;
        reload_seq.set(n);
    };

    // Route resolution: map legacy & new Jira routes cleanly
    let (top_view, proj_view, settings_sub) = match active_tab.as_str() {
        "your-work" => ("your-work", "", ""),
        "projects" => ("projects", "", ""),
        "new-project" => ("new-project", "", ""),
        "filters" => ("filters", "", ""),
        "dashboards" => ("dashboards", "", ""),
        "summary" | "insights" | "insights:dashboard" | "dashboard" => ("workspace", "summary", ""),
        "plans" => ("workspace", "plans", ""),
        "agents" => ("workspace", "agents", ""),
        "timeline" | "plan" | "plan:roadmap" | "roadmap" => ("workspace", "timeline", ""),
        "backlog" | "work:backlog" | "plan:cycles" | "cycles" => ("workspace", "backlog", ""),
        "board" | "work" | "work:board" | "" => ("workspace", "board", ""),
        "calendar" | "plan:calendar" => ("workspace", "calendar", ""),
        "list" | "work:list" => ("workspace", "list", ""),
        "issues" => ("workspace", "issues", ""),
        "releases" => ("workspace", "releases", ""),
        "code" => ("workspace", "code", ""),
        "reports" | "insights:reports" => ("workspace", "reports", ""),
        "triage" | "inbox:triage" => ("workspace", "triage", ""),
        "inbox" | "inbox:notifications" => ("workspace", "inbox", ""),
        "settings" | "settings:general" => ("workspace", "settings", "general"),
        "settings:workflow" => ("workspace", "settings", "workflow"),
        "settings:automation" => ("workspace", "settings", "automation"),
        "settings:access" => ("workspace", "settings", "access"),
        _ => ("workspace", "board", ""),
    };

    let active_proj_obj = projects().into_iter().find(|p| p.key == active_project());
    let active_proj_name = project_display_name(active_proj_obj.as_ref(), &active_project());
    let use_split_pane = matches!(top_view, "filters")
        || (top_view == "workspace" && matches!(proj_view, "backlog" | "issues"));

    let view_crumb_label = match (top_view, proj_view) {
        ("workspace", "summary") => "Summary",
        ("workspace", "plans") => "Plans",
        ("workspace", "agents") => "Agents",
        ("workspace", "timeline") => "Timeline",
        ("workspace", "backlog") => "Backlog",
        ("workspace", "board") => "Board",
        ("workspace", "calendar") => "Calendar",
        ("workspace", "list") => "List",
        ("workspace", "issues") => "Issues",
        ("workspace", "releases") => "Releases",
        ("workspace", "code") => "Code",
        ("workspace", "reports") => "Reports",
        ("workspace", "triage") => "Triage",
        ("workspace", "inbox") => "Notifications",
        ("workspace", "settings") => "Project settings",
        _ => "Desk",
    };

    let view_heading = match (top_view, proj_view) {
        ("workspace", "board") if !active_proj_name.is_empty() => {
            format!("{active_proj_name} board")
        }
        _ => view_crumb_label.to_owned(),
    };

    rsx! {
        if loading() {
            div { class: "jira-page",
                section { class: "set",
                    h3 { "Loading Jira Workspace" }
                    div { SkeletonRows { count: 6 } }
                }
            }
        } else if top_view == "new-project"
            || (projects().is_empty() && top_view != "projects" && proj_view != "settings")
        {
            div { class: "jira-page",
                div { class: "jira-page-head",
                    div {
                        div { class: "jira-crumbs",
                            button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("projects".into()), "Projects" }
                            span { "/" }
                            span { "Create project" }
                        }
                        h1 { class: "jira-h1", "Create project" }
                    }
                }
                {
                    let filter_lc = repo_filter().trim().to_ascii_lowercase();
                    let filtered_repos: Vec<GitRepoOption> = discovered_repos()
                        .into_iter()
                        .filter(|r| {
                            filter_lc.is_empty()
                                || r.full_name.to_ascii_lowercase().contains(&filter_lc)
                                || r.description.to_ascii_lowercase().contains(&filter_lc)
                        })
                        .collect();
                    let provider_now = new_proj_provider();
                    let matching_accounts: Vec<GitAccount> = git_accounts()
                        .into_iter()
                        .filter(|a| a.provider == provider_now || provider_now == "git")
                        .collect();
                    let has_repo = !new_proj_repo().trim().is_empty() || !new_proj_url().trim().is_empty();
                    let can_create = !new_proj_key().trim().is_empty()
                        && !new_proj_name().trim().is_empty()
                        && has_repo;
                    rsx! {
                        section { class: "set",
                            h3 {
                                "Create Git-Backed Software Project"
                                span { class: "note", "Every Desk project is anchored to a code repository" }
                            }
                            div {
                                div { class: "desk-form",
                                    div { class: "desk-field",
                                        label { "1. Git Provider" }
                                        div { class: "seg",
                                            for (pid, plbl) in [
                                                ("veco", "Veco"),
                                                ("github", "GitHub"),
                                                ("gitlab", "GitLab"),
                                                ("gitea", "Gitea"),
                                                ("git", "Custom Git URL"),
                                            ] {
                                                button {
                                                    r#type: "button",
                                                    class: if provider_now == pid { "on" } else { "" },
                                                    onclick: move |_| {
                                                        new_proj_provider.set(pid.to_owned());
                                                        new_proj_account.set(String::new());
                                                    },
                                                    "{plbl}"
                                                }
                                            }
                                        }
                                    }

                                    if !matching_accounts.is_empty() {
                                        div { class: "desk-field",
                                            label { "Git Account (for private repos & .git push)" }
                                            select {
                                                value: "{new_proj_account}",
                                                onchange: move |e| new_proj_account.set(e.value()),
                                                option { value: "", "Default server credential" }
                                                for a in &matching_accounts {
                                                    option { value: "{a.id}", "{a.name} ({a.base_url})" }
                                                }
                                            }
                                        }
                                    } else if !discovery_auth() && !server_ssh_key().configured && provider_now != "git" {
                                        div { class: "flash warn",
                                            span { "No SSH key or token configured for {provider_now}. Add an SSH deploy key or token in Project settings → Access & Accounts to push .git state." }
                                            button {
                                                r#type: "button",
                                                class: "btn ghost sm",
                                                onclick: move |_| on_section.call("settings:access".to_owned()),
                                                "Configure Git Auth"
                                            }
                                        }
                                    }

                                    if provider_now != "git" {
                                        div { class: "desk-field",
                                            label { "2. Select Repository" }
                                            if repos_loading() {
                                                p { class: "mute", "Discovering repositories from {provider_now}…" }
                                            } else if !discovered_repos().is_empty() {
                                                FilterField {
                                                    placeholder: format!("Filter {} repositories…", discovered_repos().len()),
                                                    value: repo_filter(),
                                                    on_filter: move |v| repo_filter.set(v),
                                                }
                                                div { class: "desk-repo-picker",
                                                    for r in filtered_repos {
                                                        {
                                                            let full = r.full_name.clone();
                                                            let clone_u = r.clone_url.clone();
                                                            let rname = r.name.clone();
                                                            let selected = new_proj_repo() == full;
                                                            rsx! {
                                                                button {
                                                                    r#type: "button",
                                                                    class: if selected { "desk-repo-opt on" } else { "desk-repo-opt" },
                                                                    onclick: move |_| {
                                                                        new_proj_repo.set(full.clone());
                                                                        new_proj_url.set(clone_u.clone());
                                                                        if new_proj_name().trim().is_empty() && !rname.trim().is_empty() {
                                                                            new_proj_name.set(rname.clone());
                                                                        }
                                                                        if new_proj_key().trim().is_empty() {
                                                                            let sug: String = rname
                                                                                .chars()
                                                                                .filter(|c| c.is_ascii_alphanumeric())
                                                                                .take(6)
                                                                                .collect::<String>()
                                                                                .to_ascii_uppercase();
                                                                            if sug.len() >= 2 {
                                                                                new_proj_key.set(sug);
                                                                            }
                                                                        }
                                                                    },
                                                                    span { class: "desk-repo-opt-name",
                                                                        Icon { name: "branch".to_owned(), size: 13 }
                                                                        "{r.full_name}"
                                                                    }
                                                                    span { class: "mute", if r.private { "private" } else { "public" } }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            div { class: "desk-form-row",
                                                div { class: "desk-field",
                                                    label { "Repository Slug (owner/repo) *" }
                                                    input {
                                                        value: "{new_proj_repo}",
                                                        placeholder: "servworks/desk",
                                                        oninput: move |e| {
                                                            let v = e.value();
                                                            if let Some((sug_key, sug_name)) = suggest_project_from_repo(&v) {
                                                                if new_proj_name().trim().is_empty() && !sug_name.is_empty() {
                                                                    new_proj_name.set(sug_name);
                                                                }
                                                                if new_proj_key().trim().is_empty() && sug_key.len() >= 2 {
                                                                    new_proj_key.set(sug_key);
                                                                }
                                                            }
                                                            new_proj_repo.set(v);
                                                        },
                                                    }
                                                }
                                                div { class: "desk-field",
                                                    label { "Clone URL" }
                                                    input { value: "{new_proj_url}", placeholder: "https://veco.bresilla.com/servworks/desk.git", oninput: move |e| new_proj_url.set(e.value()) }
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "desk-form-row",
                                            div { class: "desk-field",
                                                label { "Git Clone URL *" }
                                                input {
                                                    value: "{new_proj_url}",
                                                    placeholder: "https://host/org/repo.git",
                                                    oninput: move |e| {
                                                        let v = e.value();
                                                        if let Some((sug_key, sug_name)) = suggest_project_from_repo(&v) {
                                                            if new_proj_name().trim().is_empty() && !sug_name.is_empty() {
                                                                new_proj_name.set(sug_name);
                                                            }
                                                            if new_proj_key().trim().is_empty() && sug_key.len() >= 2 {
                                                                new_proj_key.set(sug_key);
                                                            }
                                                        }
                                                        new_proj_url.set(v);
                                                    },
                                                }
                                            }
                                            div { class: "desk-field",
                                                label { "Repository Slug (optional)" }
                                                input { value: "{new_proj_repo}", placeholder: "org/repo", oninput: move |e| new_proj_repo.set(e.value()) }
                                            }
                                        }
                                    }

                                    div { class: "desk-form-row",
                                        div { class: "desk-field",
                                            label { "Project Key (2–10 uppercase letters) *" }
                                            input { value: "{new_proj_key}", placeholder: "DESK", oninput: move |e| new_proj_key.set(e.value()) }
                                        }
                                        div { class: "desk-field",
                                            label { "Project Name *" }
                                            input { value: "{new_proj_name}", placeholder: "Desk", oninput: move |e| new_proj_name.set(e.value()) }
                                        }
                                    }

                                    div { class: "desk-field",
                                        label { "3. Issue Storage Mode" }
                                        div { class: "desk-choices",
                                            button {
                                                r#type: "button",
                                                class: if new_proj_storage() == "git" { "desk-choice on" } else { "desk-choice" },
                                                onclick: move |_| new_proj_storage.set("git".into()),
                                                span { class: "desk-choice-head",
                                                    Icon { name: "branch".to_owned(), size: 15 }
                                                    "Store inside .git (refs/desk/state)"
                                                }
                                                span { class: "desk-choice-desc", "Default: commits issues as JSON onto an orphan Git ref inside the repo without touching main." }
                                            }
                                            button {
                                                r#type: "button",
                                                class: if new_proj_storage() == "local" { "desk-choice on" } else { "desk-choice" },
                                                onclick: move |_| new_proj_storage.set("local".into()),
                                                span { class: "desk-choice-head",
                                                    Icon { name: "database".to_owned(), size: 15 }
                                                    "Local Desk Database Only"
                                                }
                                                span { class: "desk-choice-desc", "Issues live in Desk SQLite only and link to Veco commits, PRs, Cast builds, and Bank releases." }
                                            }
                                        }
                                    }

                                    if new_proj_storage() == "git" {
                                        div { class: "desk-field",
                                            label { "Orphan Git Ref" }
                                            input { value: "{new_proj_git_ref}", placeholder: "refs/desk/state", oninput: move |e| new_proj_git_ref.set(e.value()) }
                                        }
                                    }

                                    div { class: "actions",
                                        button {
                                            r#type: "button",
                                            class: "btn primary",
                                            disabled: !can_create,
                                            onclick: {
                                                let tr = transport.clone();
                                                move |_| {
                                                    let tr = tr.clone();
                                                    let k = new_proj_key();
                                                    let n = new_proj_name();
                                                    let prov = new_proj_provider();
                                                    let acct = new_proj_account();
                                                    let r = new_proj_repo();
                                                    let u = new_proj_url();
                                                    let st_mode = new_proj_storage();
                                                    let gref = new_proj_git_ref();
                                                    spawn(async move {
                                                        let body = json!({
                                                            "key": k,
                                                            "name": n,
                                                            "git_provider": prov,
                                                            "git_account_id": if acct.trim().is_empty() { Value::Null } else { json!(acct) },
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
                                                                active_project.set(created_key.clone());
                                                                let nxt = *reload_seq.peek() + 1;
                                                                reload_seq.set(nxt);
                                                                on_flash.call(Flash::success(format!("Created project {created_key}")));
                                                                on_section.call("board".to_owned());
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                }
                                            },
                                            "Create project"
                                        }
                                        if !projects().is_empty() {
                                            button { r#type: "button", class: "btn ghost", onclick: move |_| on_section.call("projects".to_owned()), "Cancel" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if top_view == "projects" {
            // Jira Projects Directory Table
            ProjectsDirectoryView {
                projects: projects(),
                on_open_board: move |k: String| {
                    active_project.set(k);
                    on_section.call("board".to_owned());
                },
                on_open_settings: move |k: String| {
                    active_project.set(k);
                    on_section.call("settings:general".to_owned());
                },
                on_new: move |_| on_section.call("new-project".to_owned()),
            }
        } else if top_view == "your-work" {
            // Jira "Your work" Home
            div { class: "jira-page",
                div { class: "jira-page-head",
                    h1 { class: "jira-h1", "Your work" }
                    div { class: "jira-head-actions",
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            onclick: move |_| show_create_modal.set(true),
                            Icon { name: "plus".to_owned(), size: 13 }
                            "Create"
                        }
                    }
                }

                // Recent Projects strip (classic Jira colored left-accent cards)
                div { class: "jira-yw-section",
                    div { class: "jira-yw-head",
                        strong { "Recent projects" }
                        button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("projects".into()), "View all projects" }
                    }
                    div { class: "jira-recent-proj-grid",
                        for p in projects().into_iter().take(4) {
                            {
                                let k_board = p.key.clone();
                                let k_back = p.key.clone();
                                let k_sum = p.key.clone();
                                let hue = jira::deterministic_hue(&p.key);
                                rsx! {
                                    div {
                                        class: "jira-proj-tile",
                                        style: "--pt-hue: {hue};",
                                        div { class: "jira-proj-tile-top",
                                            ProjectAvatar { project_key: p.key.clone(), size: 28 }
                                            div { class: "jira-proj-tile-info",
                                                button {
                                                    r#type: "button",
                                                    class: "jira-proj-tile-name",
                                                    onclick: move |_| {
                                                        active_project.set(k_board.clone());
                                                        on_section.call("board".into());
                                                    },
                                                    "{p.name}"
                                                }
                                                span { class: "mute", "{p.key} · {p.repo_binding.clone().unwrap_or_else(|| \"Software project\".into())}" }
                                            }
                                        }
                                        div { class: "jira-proj-tile-links",
                                            button {
                                                r#type: "button",
                                                class: "jira-tile-qlink",
                                                onclick: move |_| {
                                                    active_project.set(k_sum.clone());
                                                    on_section.call("summary".into());
                                                },
                                                span { "Summary" }
                                                span { class: "jira-col-count", "{p.next_issue_number.saturating_sub(1)}" }
                                            }
                                            button {
                                                r#type: "button",
                                                class: "jira-tile-qlink",
                                                onclick: move |_| {
                                                    active_project.set(k_back.clone());
                                                    on_section.call("backlog".into());
                                                },
                                                span { "Backlog" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Your Work Tabs: Assigned to me | Notifications | Triage
                div { class: "tabs",
                    button {
                        r#type: "button",
                        class: if your_work_tab() == "assigned" { "on" } else { "" },
                        onclick: move |_| your_work_tab.set("assigned".into()),
                        "Assigned to me"
                        span { class: "count", "{tickets().iter().filter(|t| t.assignee.as_deref() == Some(user.as_str())).count()}" }
                    }
                    button {
                        r#type: "button",
                        class: if your_work_tab() == "inbox" { "on" } else { "" },
                        onclick: move |_| your_work_tab.set("inbox".into()),
                        "Notifications"
                        if unread_count > 0 { span { class: "count warn", "{unread_count}" } }
                    }
                    button {
                        r#type: "button",
                        class: if your_work_tab() == "triage" { "on" } else { "" },
                        onclick: move |_| your_work_tab.set("triage".into()),
                        "Triage"
                        if triage_count > 0 { span { class: "count warn", "{triage_count}" } }
                    }
                }

                if your_work_tab() == "inbox" {
                    InboxView {
                        transport: transport.clone(),
                        items: inbox(),
                        unread_count,
                        on_open: move |k: String| open_ticket_key.set(Some(k)),
                        on_refresh: bump_reload,
                        on_flash,
                    }
                } else if your_work_tab() == "triage" {
                    TriageView {
                        transport: transport.clone(),
                        items: triage(),
                        on_open: move |k: String| open_ticket_key.set(Some(k)),
                        on_refresh: bump_reload,
                        on_flash,
                    }
                } else {
                    {
                        let mine: Vec<TicketSummary> = tickets()
                            .into_iter()
                            .filter(|t| t.assignee.as_deref() == Some(user.as_str()) || user.is_empty())
                            .collect();
                        rsx! {
                            div { class: "jira-list-box",
                                if mine.is_empty() {
                                    div { style: "padding: var(--s5);",
                                        EmptyState {
                                            icon: "check".to_owned(),
                                            title: "No issues assigned to you".to_owned(),
                                            hint: "Pick up work from a project board or backlog.".to_owned(),
                                        }
                                    }
                                } else {
                                    for t in mine {
                                        {
                                            let ko = t.key_text.clone();
                                            rsx! {
                                                div {
                                                    class: "jira-backlog-row",
                                                    onclick: move |_| open_ticket_key.set(Some(ko.clone())),
                                                    IssueTypeIcon { kind: t.kind.clone(), size: 16 }
                                                    span { class: "jira-row-key", "{t.key_text}" }
                                                    span { class: "jira-row-title", "{t.title}" }
                                                    StatusLozenge { name: t.state_name.clone(), category: t.state_category.clone() }
                                                    PriorityIcon { priority: t.priority.clone(), size: 15 }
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
        } else if top_view == "filters" {
            // Jira 3-Pane Issue Navigator (Saved Filters | Issue List + JQL | Split Issue Detail)
            div { class: "jira-nav-shell",
                aside { class: "jira-nav-filters",
                    div { class: "jira-sb-group-lbl", "DEFAULT FILTERS" }
                    for (lbl, q) in [
                        ("All issues", ""),
                        ("My open issues", "assignee:@me status:open"),
                        ("Todos", "kind:todo status:open"),
                        ("Gaps", "kind:gap status:open"),
                        ("Active agent claims", "is:claimed"),
                        ("Long-term plans", "kind:plan horizon:long_term"),
                        ("Reported by me", "reporter:@me"),
                        ("Open issues", "status:open"),
                        ("Done issues", "status:done"),
                        ("Watching", "watcher:@me"),
                        ("Linked to Veco", "has:veco"),
                        ("Linked to Cast CI", "has:cast"),
                    ] {
                        button {
                            r#type: "button",
                            class: if dql_query() == q { "jira-sb-item on" } else { "jira-sb-item" },
                            onclick: move |_| dql_query.set(q.to_owned()),
                            span { "{lbl}" }
                        }
                    }
                    if !saved_views().is_empty() {
                        div { class: "jira-sb-group-lbl", style: "margin-top: 12px;", "SAVED FILTERS" }
                        for sv in saved_views() {
                            {
                                let qv = sv.query.clone();
                                let vid = sv.id.clone();
                                let tr = transport.clone();
                                let active = dql_query() == sv.query;
                                rsx! {
                                    div { class: "jira-saved-row",
                                        button {
                                            r#type: "button",
                                            class: if active { "jira-sb-item on" } else { "jira-sb-item" },
                                            style: "flex: 1;",
                                            onclick: move |_| dql_query.set(qv.clone()),
                                            span { "{sv.name}" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "jira-row-move-btn",
                                            title: "Delete filter",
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
                    }
                }

                div { class: "jira-nav-main",
                    div { class: "jira-filter-bar",
                        select {
                            class: "jira-filter-sel",
                            aria_label: "Project",
                            value: "{active_project}",
                            onchange: move |e| active_project.set(e.value()),
                            for p in projects() {
                                option { value: "{p.key}", selected: p.key == active_project(), "{p.key} — {p.name}" }
                            }
                        }
                        label { class: "jira-search-box", style: "flex: 1;",
                            Icon { name: "search".to_owned(), size: 14 }
                            input {
                                r#type: "search",
                                placeholder: "JQL / DQL: priority>=high assignee:@me label:bug…",
                                value: "{dql_query}",
                                oninput: move |e| dql_query.set(e.value()),
                            }
                        }
                        if !dql_query().is_empty() {
                            input {
                                style: "width: 130px; height: var(--control-compact); padding: 0 8px;",
                                placeholder: "Filter name…",
                                value: "{save_view_name}",
                                oninput: move |e| save_view_name.set(e.value()),
                            }
                            button {
                                r#type: "button",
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
                                "Save as"
                            }
                            button { r#type: "button", class: "jira-clear-btn", onclick: move |_| dql_query.set(String::new()), "Clear" }
                        }
                        button {
                            r#type: "button",
                            class: "btn primary sm",
                            onclick: move |_| show_create_modal.set(true),
                            Icon { name: "plus".to_owned(), size: 13 }
                            "Create"
                        }
                    }

                    div { class: if ticket_detail().is_some() { "jira-split-body has-pane" } else { "jira-split-body" },
                        div { class: "jira-nav-list",
                            if tickets().is_empty() {
                                div { style: "padding: var(--s5);",
                                    EmptyState { icon: "search".to_owned(), title: "No matching issues".to_owned() }
                                }
                            } else {
                                for t in tickets() {
                                    {
                                        let ko = t.key_text.clone();
                                        let is_sel = open_ticket_key().as_deref() == Some(t.key_text.as_str());
                                        rsx! {
                                            div {
                                                class: if is_sel { "jira-nav-item on" } else { "jira-nav-item" },
                                                onclick: move |_| open_ticket_key.set(Some(ko.clone())),
                                                div { class: "jira-nav-item-top",
                                                    IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                    span { class: "jira-row-key", "{t.key_text}" }
                                                    PriorityIcon { priority: t.priority.clone(), size: 14 }
                                                    span { style: "margin-left: auto;",
                                                        StatusLozenge { name: t.state_name.clone(), category: t.state_category.clone() }
                                                    }
                                                }
                                                div { class: "jira-nav-item-title", "{t.title}" }
                                            }
                                        }
                                    }
                                }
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
                                mode: IssueViewMode::SplitPane,
                                on_close: move |_| {
                                    open_ticket_key.set(None);
                                    ticket_detail.set(None);
                                },
                                on_open_key: move |k: String| open_ticket_key.set(Some(k)),
                                on_refresh: bump_reload,
                                on_flash,
                            }
                        }
                    }
                }
            }
        } else if top_view == "dashboards" {
            // Jira Dashboards View
            div { class: "jira-page",
                div { class: "jira-page-head",
                    div {
                        div { class: "jira-crumbs",
                            button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("projects".into()), "Projects" }
                            if !active_proj_name.is_empty() {
                                span { "/" }
                                button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("board".into()), "{active_proj_name}" }
                            }
                            span { "/" }
                            span { "Dashboards" }
                        }
                        h1 { class: "jira-h1",
                            if active_proj_name.is_empty() {
                                "Dashboards"
                            } else {
                                "{active_proj_name} — Dashboards"
                            }
                        }
                    }
                    div { class: "jira-head-actions",
                        select {
                            class: "jira-filter-sel",
                            aria_label: "Switch project",
                            value: "{active_project}",
                            onchange: move |e| active_project.set(e.value()),
                            for p in projects() {
                                option { value: "{p.key}", selected: p.key == active_project(), "{p.name} ({p.key})" }
                            }
                        }
                        div { class: "seg",
                            button {
                                r#type: "button",
                                class: if dash_tab() == "summary" { "on" } else { "" },
                                onclick: move |_| dash_tab.set("summary".into()),
                                "Project Summary"
                            }
                            button {
                                r#type: "button",
                                class: if dash_tab() == "reports" { "on" } else { "" },
                                onclick: move |_| dash_tab.set("reports".into()),
                                "Agile Reports"
                            }
                        }
                    }
                }
                if dash_tab() == "reports" {
                    ReportsView { transport: transport.clone(), project: active_project() }
                } else {
                    DashboardView {
                        transport: transport.clone(),
                        project: active_project(),
                        project_info: active_proj_obj.clone(),
                        tickets: tickets(),
                        on_open: move |k: String| open_ticket_key.set(Some(k)),
                    }
                }
            }
        } else {
            // =========================================================================
            // ICONIC JIRA PROJECT WORKSPACE (Persistent Project Sidebar + Main Canvas)
            // =========================================================================
            div { class: if sidebar_open() { "jira-shell" } else { "jira-shell collapsed" },
                // Jira Project Sidebar
                aside { class: "jira-sidebar",
                    div { class: "jira-sb-proj",
                        if let Some(ref p) = active_proj_obj {
                            ProjectAvatar { project_key: p.key.clone(), size: 30 }
                            div { class: "jira-sb-proj-meta",
                                strong { class: "jira-sb-proj-name", "{p.name}" }
                                span { class: "jira-sb-proj-sub", "{p.key} · Software" }
                            }
                        }
                        button {
                            r#type: "button",
                            class: "iconbtn jira-sb-toggle",
                            title: "Toggle project sidebar ([)",
                            onclick: move |_| sidebar_open.set(!sidebar_open()),
                            Icon { name: "sidebar".to_owned(), size: 15 }
                        }
                    }

                    // Quick Project Switcher right under header
                    if projects().len() > 1 {
                        div { class: "jira-sb-switch",
                            select {
                                aria_label: "Switch project",
                                value: "{active_project}",
                                onchange: move |e| {
                                    active_project.set(e.value());
                                    selected_keys.set(BTreeSet::new());
                                    open_ticket_key.set(None);
                                    ticket_detail.set(None);
                                },
                                for p in projects() {
                                    option { value: "{p.key}", selected: p.key == active_project(), "{p.key} — {p.name}" }
                                }
                            }
                        }
                    }

                    nav { class: "jira-sb-nav",
                        div { class: "jira-sb-group-lbl", "PLANNING" }
                        for (id, lbl, ico) in [
                            ("summary", "Summary", "overview"),
                            ("plans", "Plans", "milestone"),
                            ("timeline", "Timeline", "calendar"),
                            ("backlog", "Backlog", "attrs"),
                            ("board", "Board", "kanban"),
                            ("calendar", "Calendar", "clock"),
                            ("list", "List", "filter"),
                            ("issues", "Issues", "search"),
                        ] {
                            button {
                                r#type: "button",
                                class: if proj_view == id { "jira-sb-item on" } else { "jira-sb-item" },
                                onclick: move |_| on_section.call(id.to_owned()),
                                Icon { name: ico.to_owned(), size: 15 }
                                span { "{lbl}" }
                            }
                        }

                        div { class: "jira-sb-group-lbl", "DEVELOPMENT" }
                        for (id, lbl, ico) in [
                            ("code", "Code", "branch"),
                            ("releases", "Releases", "tag"),
                            ("reports", "Reports", "builds"),
                        ] {
                            button {
                                r#type: "button",
                                class: if proj_view == id { "jira-sb-item on" } else { "jira-sb-item" },
                                onclick: move |_| on_section.call(id.to_owned()),
                                Icon { name: ico.to_owned(), size: 15 }
                                span { "{lbl}" }
                            }
                        }

                        div { class: "jira-sb-group-lbl", "OPERATIONS" }
                        button {
                            r#type: "button",
                            class: if proj_view == "agents" { "jira-sb-item on" } else { "jira-sb-item" },
                            onclick: move |_| on_section.call("agents".to_owned()),
                            Icon { name: "user".to_owned(), size: 15 }
                            span { "Agents" }
                            if active_leases_count > 0 { span { class: "jira-sb-badge", "{active_leases_count}" } }
                        }
                        button {
                            r#type: "button",
                            class: if proj_view == "triage" { "jira-sb-item on" } else { "jira-sb-item" },
                            onclick: move |_| on_section.call("triage".to_owned()),
                            Icon { name: "filter".to_owned(), size: 15 }
                            span { "Triage" }
                            if triage_count > 0 { span { class: "jira-sb-badge warn", "{triage_count}" } }
                        }
                        button {
                            r#type: "button",
                            class: if proj_view == "inbox" { "jira-sb-item on" } else { "jira-sb-item" },
                            onclick: move |_| on_section.call("inbox".to_owned()),
                            Icon { name: "comment".to_owned(), size: 15 }
                            span { "Notifications" }
                            if unread_count > 0 { span { class: "jira-sb-badge warn", "{unread_count}" } }
                        }
                    }

                    div { class: "jira-sb-foot",
                        button {
                            r#type: "button",
                            class: if proj_view == "settings" { "jira-sb-item on" } else { "jira-sb-item" },
                            onclick: move |_| on_section.call("settings:general".to_owned()),
                            Icon { name: "settings".to_owned(), size: 15 }
                            span { "Project settings" }
                        }
                        button {
                            r#type: "button",
                            class: "jira-sb-item",
                            onclick: move |_| on_section.call("projects".to_owned()),
                            Icon { name: "folder".to_owned(), size: 15 }
                            span { "All projects" }
                        }
                    }
                }

                // Jira Main Canvas
                div { class: "jira-canvas",
                    // Breadcrumb + View Heading + Action Bar
                    div { class: "jira-canvas-head",
                        div { class: "jira-canvas-title-col",
                            div { class: "jira-crumbs",
                                if !sidebar_open() {
                                    button {
                                        r#type: "button",
                                        class: "iconbtn",
                                        title: "Show project sidebar ([)",
                                        onclick: move |_| sidebar_open.set(true),
                                        Icon { name: "sidebar".to_owned(), size: 15 }
                                    }
                                }
                                button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("projects".into()), "Projects" }
                                span { "/" }
                                if !active_proj_name.is_empty() {
                                    button { r#type: "button", class: "jira-link-btn", onclick: move |_| on_section.call("board".into()), "{active_proj_name}" }
                                    span { "/" }
                                }
                                span { "{view_crumb_label}" }
                            }
                            h1 { class: "jira-h1", "{view_heading}" }
                        }

                        div { class: "jira-head-actions",
                            if let Some(ref p) = active_proj_obj {
                                if let Some(ref rb) = p.repo_binding {
                                    button {
                                        r#type: "button",
                                        class: "jira-repo-chip",
                                        title: "View connected repository",
                                        onclick: move |_| on_section.call("code".into()),
                                        Icon { name: "branch".to_owned(), size: 12 }
                                        strong { "{rb}" }
                                        span { class: "mute", if p.effective_storage_mode() == "git" { "· .git" } else { "· local" } }
                                    }
                                }
                            }
                            LiveStatusPill {
                                label: if sse_live() { "Live".to_owned() } else if live_enabled() { "Syncing".to_owned() } else { "Paused".to_owned() },
                                active: sse_live(),
                                tone: if sse_live() { StatusTone::Ok } else { StatusTone::None },
                                on_toggle: move |_| live_enabled.set(!live_enabled()),
                                on_refresh: move |_| {
                                    let n = *reload_seq.peek() + 1;
                                    reload_seq.set(n);
                                },
                            }
                            button {
                                r#type: "button",
                                class: "btn primary sm",
                                onclick: move |_| show_create_modal.set(true),
                                Icon { name: "plus".to_owned(), size: 13 }
                                "Create"
                            }
                        }
                    }

                    // Warning banners if Git binding or sync needs attention
                    if let Some(ref p) = active_proj_obj {
                        if !p.has_bound_repo() && proj_view != "settings" {
                            div { class: "flash warn", role: "alert",
                                span { strong { "Git repository required for {p.key}. " } "Bind a repository to enable ticket creation and sync." }
                                button { r#type: "button", class: "btn primary sm", onclick: move |_| on_section.call("settings:general".into()), "Bind repository" }
                            }
                        }
                        if p.effective_storage_mode() == "git"
                            && let Some(ref sync_err) = p.last_git_sync_error
                            && proj_view != "settings"
                        {
                            div { class: "flash fail", role: "alert",
                                span { strong { ".git push needs credentials: " } "{sync_err}" }
                                button { r#type: "button", class: "btn ghost sm", onclick: move |_| on_section.call("settings:access".into()), "Configure Git Auth" }
                            }
                        }
                    }

                    // Settings subtabs bar when inside Project Settings
                    if proj_view == "settings" {
                        div { class: "tabs", style: "margin-top: 0;",
                            for (sid, slbl) in [
                                ("general", "General & Git"),
                                ("workflow", "Workflow"),
                                ("automation", "Automation & Fields"),
                                ("access", "Access & Accounts"),
                            ] {
                                button {
                                    r#type: "button",
                                    class: if settings_sub == sid { "on" } else { "" },
                                    onclick: move |_| on_section.call(format!("settings:{sid}")),
                                    "{slbl}"
                                }
                            }
                        }
                    }

                    // View Content Area
                    if proj_view == "board" {
                        BoardView {
                            transport: transport.clone(),
                            active_project: active_project(),
                            states: states.clone(),
                            tickets: tickets(),
                            cycles: cycles(),
                            user: user.clone(),
                            swimlane,
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "backlog" {
                        div { class: if ticket_detail().is_some() { "jira-split-body has-pane" } else { "jira-split-body" },
                            div { class: "jira-split-left",
                                BacklogView {
                                    transport: transport.clone(),
                                    project: active_project(),
                                    states: states.clone(),
                                    cycles: cycles(),
                                    tickets: tickets(),
                                    selected_key: open_ticket_key(),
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
                                    mode: IssueViewMode::SplitPane,
                                    on_close: move |_| {
                                        open_ticket_key.set(None);
                                        ticket_detail.set(None);
                                    },
                                    on_open_key: move |k: String| open_ticket_key.set(Some(k)),
                                    on_refresh: bump_reload,
                                    on_flash,
                                }
                            }
                        }
                    } else if proj_view == "issues" {
                        div { class: "jira-filter-bar",
                            label { class: "jira-search-box", style: "flex: 1;",
                                Icon { name: "search".to_owned(), size: 14 }
                                input {
                                    r#type: "search",
                                    placeholder: "Filter DQL: priority>=high assignee:@me status:open…",
                                    value: "{dql_query}",
                                    oninput: move |e| dql_query.set(e.value()),
                                }
                            }
                            for (lbl, q) in [
                                ("My Open", "assignee:@me status:open"),
                                ("Todos", "kind:todo status:open"),
                                ("Gaps", "kind:gap status:open"),
                                ("Claimed", "is:claimed"),
                                ("Veco", "has:veco"),
                                ("Cast CI", "has:cast"),
                            ] {
                                button {
                                    r#type: "button",
                                    class: if dql_query() == q { "jira-qfilter on" } else { "jira-qfilter" },
                                    onclick: move |_| dql_query.set(q.to_owned()),
                                    "{lbl}"
                                }
                            }
                            if !dql_query().is_empty() {
                                button { r#type: "button", class: "jira-clear-btn", onclick: move |_| dql_query.set(String::new()), "Clear" }
                            }
                        }
                        div { class: if ticket_detail().is_some() { "jira-split-body has-pane" } else { "jira-split-body" },
                            div { class: "jira-nav-list",
                                if tickets().is_empty() {
                                    div { style: "padding: var(--s5);",
                                        EmptyState { icon: "search".to_owned(), title: "No issues match".to_owned() }
                                    }
                                } else {
                                    for t in tickets() {
                                        {
                                            let ko = t.key_text.clone();
                                            let is_sel = open_ticket_key().as_deref() == Some(t.key_text.as_str());
                                            rsx! {
                                                div {
                                                    class: if is_sel { "jira-nav-item on" } else { "jira-nav-item" },
                                                    onclick: move |_| open_ticket_key.set(Some(ko.clone())),
                                                    div { class: "jira-nav-item-top",
                                                        IssueTypeIcon { kind: t.kind.clone(), size: 15 }
                                                        span { class: "jira-row-key", "{t.key_text}" }
                                                        PriorityIcon { priority: t.priority.clone(), size: 14 }
                                                        span { style: "margin-left: auto;",
                                                            StatusLozenge { name: t.state_name.clone(), category: t.state_category.clone() }
                                                        }
                                                    }
                                                    div { class: "jira-nav-item-title", "{t.title}" }
                                                }
                                            }
                                        }
                                    }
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
                                    mode: IssueViewMode::SplitPane,
                                    on_close: move |_| {
                                        open_ticket_key.set(None);
                                        ticket_detail.set(None);
                                    },
                                    on_open_key: move |k: String| open_ticket_key.set(Some(k)),
                                    on_refresh: bump_reload,
                                    on_flash,
                                }
                            }
                        }
                    } else if proj_view == "list" {
                        ListView {
                            transport: transport.clone(),
                            project: active_project(),
                            tickets: tickets(),
                            states: states.clone(),
                            selected_keys,
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "summary" {
                        DashboardView {
                            transport: transport.clone(),
                            project: active_project(),
                            project_info: active_proj_obj.clone(),
                            tickets: tickets(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                        }
                    } else if proj_view == "plans" {
                        PlansView {
                            transport: transport.clone(),
                            project: active_project(),
                            reload_seq: reload_seq(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "agents" {
                        AgentsView {
                            transport: transport.clone(),
                            project: active_project(),
                            tickets: tickets(),
                            reload_seq: reload_seq(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "timeline" {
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
                    } else if proj_view == "releases" {
                        ReleasesView {
                            transport: transport.clone(),
                            project: active_project(),
                            milestones: milestones(),
                            on_changelog: move |md: String| changelog_md.set(Some(md)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "code" {
                        CodeView {
                            transport: transport.clone(),
                            project: active_proj_obj.clone(),
                            tickets: tickets(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_settings: move |_| on_section.call("settings:general".into()),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "calendar" {
                        CalendarView {
                            tickets: tickets(),
                            milestones: milestones(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                        }
                    } else if proj_view == "reports" {
                        ReportsView {
                            transport: transport.clone(),
                            project: active_project(),
                        }
                    } else if proj_view == "triage" {
                        TriageView {
                            transport: transport.clone(),
                            items: triage(),
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "inbox" {
                        InboxView {
                            transport: transport.clone(),
                            items: inbox(),
                            unread_count,
                            on_open: move |k: String| open_ticket_key.set(Some(k)),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    } else if proj_view == "settings" {
                        SettingsView {
                            transport: transport.clone(),
                            detail: project_detail(),
                            git_accounts: git_accounts(),
                            server_ssh_key: server_ssh_key(),
                            subtab: settings_sub.to_owned(),
                            on_refresh: bump_reload,
                            on_flash,
                        }
                    }
                }
            }
        }

        // Centered Jira Issue Modal for non-split views
        if !use_split_pane {
            if let Some(detail) = ticket_detail() {
                TicketDrawer {
                    transport: transport.clone(),
                    detail,
                    project_detail: project_detail(),
                    all_projects: projects(),
                    cycles: cycles(),
                    milestones: milestones(),
                    user: user.clone(),
                    mode: IssueViewMode::Modal,
                    on_close: move |_| {
                        open_ticket_key.set(None);
                        ticket_detail.set(None);
                    },
                    on_open_key: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            }
        }

        // Jira Floating Create Issue Modal
        if show_create_modal() && !projects().is_empty() {
            CreateIssueModal {
                transport: transport.clone(),
                projects: projects(),
                default_project: active_project(),
                states: states.clone(),
                cycles: cycles(),
                milestones: milestones(),
                templates,
                user: user.clone(),
                on_close: move |_| show_create_modal.set(false),
                on_created: move |_key: String| {
                    let nxt = *reload_seq.peek() + 1;
                    reload_seq.set(nxt);
                },
                on_flash,
            }
        }

        if let Some(md) = changelog_md() {
            ModalLayer {
                label: "Release Notes".to_owned(),
                on_close: move |_| changelog_md.set(None),
                div {
                    class: "modal-card modal-wide",
                    onclick: move |e| e.stop_propagation(),
                    div { class: "tb",
                        h3 { style: "margin: 0;", "Release Notes" }
                        button {
                            r#type: "button",
                            class: "btn ghost sm",
                            style: "margin-left: auto;",
                            onclick: move |_| changelog_md.set(None),
                            "Close"
                        }
                    }
                    pre { "{md}" }
                }
            }
        }
    }
}

#[component]
fn ProjectsDirectoryView(
    projects: Vec<Project>,
    on_open_board: EventHandler<String>,
    on_open_settings: EventHandler<String>,
    on_new: EventHandler<()>,
) -> Element {
    let mut search = use_signal(String::new);
    let q_lc = search().trim().to_ascii_lowercase();
    let filtered: Vec<Project> = projects
        .into_iter()
        .filter(|p| {
            q_lc.is_empty()
                || p.name.to_ascii_lowercase().contains(&q_lc)
                || p.key.to_ascii_lowercase().contains(&q_lc)
                || p.repo_binding
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&q_lc)
        })
        .collect();

    rsx! {
        div { class: "jira-page",
            div { class: "jira-page-head",
                h1 { class: "jira-h1", "Projects" }
                div { class: "jira-head-actions",
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: move |_| on_new.call(()),
                        Icon { name: "plus".to_owned(), size: 13 }
                        "Create project"
                    }
                }
            }

            div { class: "jira-filter-bar",
                label { class: "jira-search-box",
                    Icon { name: "search".to_owned(), size: 14 }
                    input {
                        r#type: "search",
                        placeholder: "Search projects",
                        value: "{search}",
                        oninput: move |e| search.set(e.value()),
                    }
                }
            }

            if filtered.is_empty() {
                section { class: "set",
                    div {
                        EmptyState {
                            icon: "folder".to_owned(),
                            title: "No projects found".to_owned(),
                            hint: "Create a Git-backed project to start tracking issues.".to_owned(),
                        }
                    }
                }
            } else {
                div { class: "jira-list-box",
                    div { style: "overflow-x: auto;",
                        table { class: "record-table jira-table",
                            thead {
                                tr {
                                    th { "Name" }
                                    th { style: "width: 96px;", "Key" }
                                    th { "Repository" }
                                    th { style: "width: 140px;", "Storage" }
                                    th { style: "width: 90px;", "Issues" }
                                    th { style: "width: 110px;", "" }
                                }
                            }
                            tbody {
                                for p in filtered {
                                    {
                                        let kb = p.key.clone();
                                        let ks = p.key.clone();
                                        let storage = p.effective_storage_mode().to_owned();
                                        let sync_tone = if !p.has_bound_repo() || p.last_git_sync_error.is_some() {
                                            StatusTone::Fail
                                        } else if storage == "git" {
                                            StatusTone::Ok
                                        } else {
                                            StatusTone::None
                                        };
                                        let storage_lbl = if storage == "git" { p.git_ref.clone() } else { "Local DB".to_owned() };
                                        rsx! {
                                            tr {
                                                class: "open-row",
                                                onclick: move |_| on_open_board.call(kb.clone()),
                                                td { "data-label": "Name",
                                                    div { class: "jira-inline-field",
                                                        ProjectAvatar { project_key: p.key.clone(), size: 24 }
                                                        strong { "{p.name}" }
                                                    }
                                                }
                                                td { "data-label": "Key", span { class: "jira-row-key", "{p.key}" } }
                                                td { "data-label": "Repository",
                                                    span { class: "jira-inline-field", style: "font-family: var(--site-code-font); font-size: var(--site-font-tiny);",
                                                        Icon { name: "branch".to_owned(), size: 12 }
                                                        "{p.repo_binding.clone().unwrap_or_else(|| \"(unbound)\".into())}"
                                                    }
                                                }
                                                td { "data-label": "Storage", Badge { label: storage_lbl, tone: sync_tone } }
                                                td { "data-label": "Issues", span { class: "jira-pts-pill", "{p.next_issue_number.saturating_sub(1)}" } }
                                                td { "data-label": "",
                                                    onclick: move |e| e.stop_propagation(),
                                                    button {
                                                        r#type: "button",
                                                        class: "btn ghost sm",
                                                        onclick: move |_| on_open_settings.call(ks.clone()),
                                                        "Settings"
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
        PageBand { title: heading, icon: "comment".to_owned() }
        if let Some(err) = err_msg() {
            div { class: "flash fail", "{err}" }
        } else if let Some(key) = submitted_key() {
            section { class: "set",
                h3 { "Request Submitted" }
                div {
                    p { "Tracked as " strong { "{key}" } " in project triage." }
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: move |_| {
                            submitted_key.set(None);
                            title.set(String::new());
                            description_md.set(String::new());
                        },
                        "Submit Another"
                    }
                }
            }
        } else {
            section { class: "set",
                h3 { "Submit Request" }
                div {
                    div { class: "desk-form",
                        if !desc.is_empty() { p { class: "mute", "{desc}" } }
                        div { class: "desk-field",
                            label { "Summary *" }
                            input { value: "{title}", placeholder: "Short summary of your request", oninput: move |e| title.set(e.value()) }
                        }
                        div { class: "desk-field",
                            label { "Your Name / Contact" }
                            input { value: "{reporter_name}", placeholder: "Optional name or handle", oninput: move |e| reporter_name.set(e.value()) }
                        }
                        div { class: "desk-field",
                            label { "Details (Markdown)" }
                            textarea { rows: 6, value: "{description_md}", placeholder: "Describe steps, context, or desired outcome…", oninput: move |e| description_md.set(e.value()) }
                        }
                        div { class: "actions",
                            button {
                                r#type: "button",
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
                                            match tr.request_json("POST", &format!("/bff/v1/desk/intake/{sl}"), Some(body)).await {
                                                Ok(v) => {
                                                    let key = v["ticket_key"].as_str().unwrap_or("submitted").to_owned();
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
    }
}

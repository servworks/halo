//! Dioxus 0.7 WASM web plugin entry point and native Halo PageBand workspace shell for `desk`.

mod admin;
mod board;
mod drawer;
mod markdown;
mod planning;
mod reports;

use crate::{
    protocol::{
        CycleWithMetrics, GitAccount, GitRepoListResponse, GitRepoOption, MilestoneWithMetrics,
        NotificationItem, Project, ProjectDetail, SavedView, ServerSshKeyInfo, TicketDetail,
        TicketSummary,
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
        Badge, BandTab, EmptyState, FilterField, Icon, LiveStatusPill, ModalLayer, PageBand,
        ShortcutHint, SkeletonRows, SseHandle, SshKeysPanel, bind_window_keydown, open_sse,
        set_palette_items, set_plugin_shortcuts,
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
            "work" | "board" | "backlog" | "list" | "projects" | "new-ticket" | "new-project" => {
                "work"
            }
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

    fn create_tabs(&self, _is_admin: bool) -> Vec<(String, String, String)> {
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
    let mut git_accounts = use_signal(Vec::<GitAccount>::new);
    let mut server_ssh_key = use_signal(ServerSshKeyInfo::default);

    let mut dql_query = use_signal(String::new);
    let mut save_view_name = use_signal(String::new);
    let swimlane = use_signal(|| storage_get("desk_swimlane").unwrap_or_else(|| "none".to_owned()));
    let mut selected_keys = use_signal(BTreeSet::<String>::new);
    let mut open_ticket_key = use_signal(|| Option::<String>::None);
    let mut ticket_detail = use_signal(|| Option::<TicketDetail>::None);
    let mut changelog_md = use_signal(|| Option::<String>::None);
    let mut reload_seq = use_signal(|| 0u64);
    let mut sse_live = use_signal(|| false);
    let mut live_enabled = use_signal(|| true);
    let mut _sse_handle = use_signal(|| Option::<SseHandle>::None);
    let mut loading = use_signal(|| true);

    // New project form state.
    let mut new_proj_key = use_signal(String::new);
    let mut new_proj_name = use_signal(String::new);
    let mut new_proj_provider = use_signal(|| "veco".to_owned());
    let mut new_proj_account = use_signal(String::new);
    let mut new_proj_repo = use_signal(String::new);
    let mut new_proj_url = use_signal(String::new);
    let mut new_proj_storage = use_signal(|| "local".to_owned());
    let mut new_proj_git_ref = use_signal(|| "refs/desk/state".to_owned());
    let mut discovered_repos = use_signal(Vec::<GitRepoOption>::new);
    let mut discovery_auth = use_signal(|| false);
    let mut repo_filter = use_signal(String::new);
    let mut repos_loading = use_signal(|| false);

    // New ticket form state.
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
    });

    let tr_repos = transport.clone();
    use_effect(move || {
        let _tick = reload_seq();
        let prov = new_proj_provider();
        let acct = new_proj_account();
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
                Err(_) => {
                    discovered_repos.set(Vec::new());
                }
            }
            repos_loading.set(false);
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
            PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
            SshKeysPanel { transport: transport.clone(), on_flash }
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

    let (group, subtab) = match active_tab.as_str() {
        "projects" => ("projects", ""),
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

    let raw_tab = active_tab.clone();
    use_effect(use_reactive((&raw_tab,), move |(tab,)| {
        if let Some(proj_key) = tab.strip_prefix("project:")
            && !proj_key.is_empty()
            && *active_project.peek() != proj_key
        {
            active_project.set(proj_key.to_owned());
            on_section.call("work:board".to_owned());
        }
    }));

    let active_proj_obj = projects().into_iter().find(|p| p.key == active_project());
    let (band_title, band_icon, band_crumbs) = match group {
        "projects" => ("Projects".to_owned(), "folder".to_owned(), Vec::new()),
        "new-project" => (
            "New Project".to_owned(),
            "folder".to_owned(),
            vec![("projects".to_owned(), "Projects".to_owned())],
        ),
        "new-ticket" => (
            format!("New Ticket — {}", active_project()),
            "plus".to_owned(),
            vec![
                ("projects".to_owned(), "Projects".to_owned()),
                ("work:board".to_owned(), active_project()),
            ],
        ),
        "settings" => (
            active_proj_obj
                .as_ref()
                .map(|p| format!("{} Settings", p.key))
                .unwrap_or_else(|| "Settings".to_owned()),
            "settings".to_owned(),
            vec![("projects".to_owned(), "Projects".to_owned())],
        ),
        _ => (
            active_proj_obj
                .as_ref()
                .map(|p| format!("{} — {}", p.key, p.name))
                .unwrap_or_else(|| "Desk".to_owned()),
            match group {
                "plan" => "milestone",
                "insights" => "overview",
                "inbox" => "comment",
                _ => "kanban",
            }
            .to_owned(),
            if active_proj_obj.is_some() {
                vec![("projects".to_owned(), "Projects".to_owned())]
            } else {
                Vec::new()
            },
        ),
    };

    let band_tabs: Vec<BandTab> = match group {
        "work" if !projects().is_empty() => {
            let mut t = BandTab::sections(
                subtab,
                &[
                    ("board", "Board", "kanban"),
                    ("backlog", "Backlog", "attrs"),
                    ("list", "List", "filter"),
                ],
            );
            t[0].count = Some(ticket_count.to_string());
            t
        }
        "plan" if !projects().is_empty() => BandTab::sections(
            subtab,
            &[
                ("cycles", "Cycles", "clock"),
                ("roadmap", "Roadmap", "milestone"),
                ("calendar", "Calendar", "clock"),
            ],
        ),
        "insights" if !projects().is_empty() => BandTab::sections(
            subtab,
            &[
                ("dashboard", "Dashboard", "overview"),
                ("reports", "Reports", "builds"),
            ],
        ),
        "inbox" => {
            let mut t = BandTab::sections(
                subtab,
                &[
                    ("notifications", "Notifications", "comment"),
                    ("triage", "Triage", "filter"),
                ],
            );
            if unread_count > 0 {
                t[0].count = Some(unread_count.to_string());
                t[0].tone = StatusTone::Warn;
            }
            if triage_count > 0 {
                t[1].count = Some(triage_count.to_string());
                t[1].tone = StatusTone::Warn;
            }
            t
        }
        "settings" => BandTab::sections(
            subtab,
            &[
                ("general", "General & Git", "branch"),
                ("workflow", "Workflow", "kanban"),
                ("automation", "Automation & Fields", "settings"),
                ("access", "Access & Accounts", "key"),
            ],
        ),
        _ => Vec::new(),
    };

    let tab_group = group.to_owned();
    rsx! {
        PageBand {
            title: band_title,
            icon: band_icon,
            crumbs: band_crumbs,
            tabs: band_tabs,
            on_crumb: move |id: String| on_section.call(id),
            on_tab: move |id: String| on_section.call(format!("{tab_group}:{id}")),
            summary: rsx! {
                if !projects().is_empty() && !matches!(group, "projects" | "new-project") {
                    select {
                        class: "desk-proj-select",
                        aria_label: "Switch project",
                        value: "{active_project}",
                        onchange: move |e| {
                            active_project.set(e.value());
                            selected_keys.set(BTreeSet::new());
                        },
                        for p in projects() {
                            option { value: "{p.key}", "{p.key} — {p.name}" }
                        }
                    }
                    if let Some(ref p) = active_proj_obj {
                        if let Some(ref rb) = p.repo_binding {
                            span { class: "desk-repo-badge",
                                Icon { name: "branch".to_owned(), size: 12 }
                                strong { "{rb}" }
                                span { "·" }
                                span { if p.effective_storage_mode() == "git" { ".git" } else { "local" } }
                            }
                        }
                    }
                }
                LiveStatusPill {
                    label: if sse_live() { "Live".to_owned() } else if live_enabled() { "Connecting".to_owned() } else { "Paused".to_owned() },
                    active: sse_live(),
                    tone: if sse_live() { StatusTone::Ok } else { StatusTone::None },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| {
                        let n = *reload_seq.peek() + 1;
                        reload_seq.set(n);
                    },
                }
                if group == "projects" || projects().is_empty() {
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: move |_| on_section.call("new-project".to_owned()),
                        Icon { name: "plus".to_owned(), size: 13 }
                        "New Project"
                    }
                } else if group != "new-ticket" && group != "new-project" {
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: move |_| on_section.call("new-ticket".to_owned()),
                        Icon { name: "plus".to_owned(), size: 13 }
                        "New Ticket"
                    }
                }
            },
        }

        if let Some(ref p) = active_proj_obj {
            if !p.has_bound_repo() && !matches!(group, "projects" | "new-project" | "settings") {
                div { class: "flash warn", role: "alert",
                    span {
                        strong { "Git repository required for {p.key}. " }
                        "Creating and editing tickets is disabled until a repository is bound."
                    }
                    button {
                        r#type: "button",
                        class: "btn primary sm",
                        onclick: move |_| on_section.call("settings:general".to_owned()),
                        "Bind Repository"
                    }
                }
            }
            if p.effective_storage_mode() == "git"
                && let Some(ref sync_err) = p.last_git_sync_error
                && !matches!(group, "projects" | "new-project" | "settings")
            {
                div { class: "flash fail", role: "alert",
                    span {
                        strong { ".git push needs credentials: " }
                        "{sync_err}"
                    }
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: move |_| on_section.call("settings:access".to_owned()),
                        "Configure Git Account"
                    }
                }
            }
        }

        if loading() {
            section { class: "set",
                h3 { "Loading Desk" }
                div { SkeletonRows { count: 5 } }
            }
        } else if group == "projects" {
            ProjectsDirectoryView {
                projects: projects(),
                on_select: move |k: String| {
                    active_project.set(k);
                    on_section.call("work:board".to_owned());
                },
                on_new: move |_| on_section.call("new-project".to_owned()),
            }
        } else if group == "new-project" || projects().is_empty() {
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
                            "Create Git-Backed Project"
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
                                        span { "No SSH key or token configured for {provider_now}. Add an SSH deploy key or access token in Settings → Access & Accounts to push .git state." }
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
                                                                span { class: "mute",
                                                                    if r.private { "private" } else { "public" }
                                                                }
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
                                                    oninput: move |e| new_proj_repo.set(e.value()),
                                                }
                                            }
                                            div { class: "desk-field",
                                                label { "Clone URL (auto-filled for Veco)" }
                                                input {
                                                    value: "{new_proj_url}",
                                                    placeholder: "https://veco.bresilla.com/servworks/desk.git",
                                                    oninput: move |e| new_proj_url.set(e.value()),
                                                }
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
                                                oninput: move |e| new_proj_url.set(e.value()),
                                            }
                                        }
                                        div { class: "desk-field",
                                            label { "Repository Slug (optional)" }
                                            input {
                                                value: "{new_proj_repo}",
                                                placeholder: "org/repo",
                                                oninput: move |e| new_proj_repo.set(e.value()),
                                            }
                                        }
                                    }
                                }

                                div { class: "desk-form-row",
                                    div { class: "desk-field",
                                        label { "Project Key (2–10 uppercase letters) *" }
                                        input {
                                            value: "{new_proj_key}",
                                            placeholder: "DESK",
                                            oninput: move |e| new_proj_key.set(e.value()),
                                        }
                                    }
                                    div { class: "desk-field",
                                        label { "Project Name *" }
                                        input {
                                            value: "{new_proj_name}",
                                            placeholder: "Servworks Desk",
                                            oninput: move |e| new_proj_name.set(e.value()),
                                        }
                                    }
                                }

                                div { class: "desk-field",
                                    label { "3. Ticket Storage Mode" }
                                    div { class: "desk-choices",
                                        button {
                                            r#type: "button",
                                            class: if new_proj_storage() == "local" { "desk-choice on" } else { "desk-choice" },
                                            onclick: move |_| new_proj_storage.set("local".into()),
                                            span { class: "desk-choice-head",
                                                Icon { name: "database".to_owned(), size: 15 }
                                                "Local Desk Database"
                                            }
                                            span { class: "desk-choice-desc",
                                                "Tickets live in Desk SQLite and link to commits, PRs, CI runs, and Bank releases without writing to .git."
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: if new_proj_storage() == "git" { "desk-choice on" } else { "desk-choice" },
                                            onclick: move |_| new_proj_storage.set("git".into()),
                                            span { class: "desk-choice-head",
                                                Icon { name: "branch".to_owned(), size: 15 }
                                                "Store inside .git (refs/desk/state)"
                                            }
                                            span { class: "desk-choice-desc",
                                                "Commits tickets and comments as JSON onto an orphan Git ref inside the repo. Never touches main."
                                            }
                                        }
                                    }
                                }

                                if new_proj_storage() == "git" {
                                    div { class: "desk-field",
                                        label { "Orphan Git Ref" }
                                        input {
                                            value: "{new_proj_git_ref}",
                                            placeholder: "refs/desk/state",
                                            oninput: move |e| new_proj_git_ref.set(e.value()),
                                        }
                                        small { "Must start with refs/desk/. Auto-pushed on ticket changes using the selected Git account or server Veco token." }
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
                                    if !projects().is_empty() {
                                        button {
                                            r#type: "button",
                                            class: "btn ghost",
                                            onclick: move |_| on_section.call("work:board".to_owned()),
                                            "Cancel"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if group == "new-ticket" {
            section { class: "set",
                h3 {
                    "New Ticket"
                    span { class: "note", "Project {active_project}" }
                }
                div {
                    div { class: "desk-form",
                        if !templates.is_empty() {
                            div { class: "desk-field",
                                label { "Template" }
                                select {
                                    value: "{new_t_tpl}",
                                    onchange: move |e| new_t_tpl.set(e.value()),
                                    option { value: "", "No template" }
                                    for tpl in &templates {
                                        option { value: "{tpl.id}", "{tpl.name} ({tpl.kind})" }
                                    }
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Title *" }
                            input {
                                value: "{new_t_title}",
                                placeholder: "Concise summary of the issue or task",
                                oninput: move |e| new_t_title.set(e.value()),
                            }
                        }
                        div { class: "desk-form-row-3",
                            div { class: "desk-field",
                                label { "Type" }
                                select {
                                    value: "{new_t_kind}",
                                    onchange: move |e| new_t_kind.set(e.value()),
                                    for k in ["task", "bug", "story", "epic", "chore", "incident"] {
                                        option { value: "{k}", "{k}" }
                                    }
                                }
                            }
                            div { class: "desk-field",
                                label { "Priority" }
                                select {
                                    value: "{new_t_prio}",
                                    onchange: move |e| new_t_prio.set(e.value()),
                                    for p in ["urgent", "high", "medium", "low", "none"] {
                                        option { value: "{p}", "{p}" }
                                    }
                                }
                            }
                            div { class: "desk-field",
                                label { "Labels" }
                                input {
                                    value: "{new_t_labels}",
                                    placeholder: "backend, security",
                                    oninput: move |e| new_t_labels.set(e.value()),
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Description (Markdown)" }
                            textarea {
                                rows: 7,
                                value: "{new_t_desc}",
                                placeholder: "Context, reproduction steps, acceptance criteria, @mentions…",
                                oninput: move |e| new_t_desc.set(e.value()),
                            }
                        }
                        div { class: "actions",
                            button {
                                r#type: "button",
                                class: "btn primary",
                                disabled: new_t_title().trim().is_empty(),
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
                            button {
                                r#type: "button",
                                class: "btn ghost",
                                onclick: move |_| on_section.call("work:board".to_owned()),
                                "Cancel"
                            }
                        }
                    }
                }
            }
        } else if group == "work" {
            // Single sleek DQL filter toolbar shared by Board / Backlog / List
            div { class: "desk-toolbar",
                FilterField {
                    placeholder: "Filter DQL: priority>=high assignee:@me label:bug…".to_owned(),
                    value: dql_query(),
                    on_filter: move |v| dql_query.set(v),
                }
                button {
                    r#type: "button",
                    class: if dql_query() == "assignee:@me status:open" { "fpill on" } else { "fpill" },
                    onclick: move |_| dql_query.set("assignee:@me status:open".into()),
                    "My Open"
                }
                button {
                    r#type: "button",
                    class: if dql_query() == "watcher:@me status:open" { "fpill on" } else { "fpill" },
                    onclick: move |_| dql_query.set("watcher:@me status:open".into()),
                    "Watching"
                }
                button {
                    r#type: "button",
                    class: if dql_query() == "has:veco" { "fpill on" } else { "fpill" },
                    onclick: move |_| dql_query.set("has:veco".into()),
                    "Veco"
                }
                button {
                    r#type: "button",
                    class: if dql_query() == "has:cast" { "fpill on" } else { "fpill" },
                    onclick: move |_| dql_query.set("has:cast".into()),
                    "Cast CI"
                }
                for sv in saved_views() {
                    {
                        let qv = sv.query.clone();
                        let vid = sv.id.clone();
                        let tr = transport.clone();
                        rsx! {
                            span { class: "tag-chip",
                                button {
                                    r#type: "button",
                                    onclick: move |_| dql_query.set(qv.clone()),
                                    "{sv.name}"
                                }
                                button {
                                    r#type: "button",
                                    title: "Delete view",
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
                    button {
                        r#type: "button",
                        class: "btn ghost sm",
                        onclick: move |_| dql_query.set(String::new()),
                        "Clear"
                    }
                    input {
                        style: "width: 130px; height: var(--control-compact); padding: 0 8px; font-size: var(--site-font-small);",
                        placeholder: "Save view…",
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
                        "Save"
                    }
                }
            }

            if subtab == "backlog" {
                BacklogView {
                    transport: transport.clone(),
                    project: active_project(),
                    cycles: cycles(),
                    tickets: tickets(),
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
                    on_refresh: bump_reload,
                    on_flash,
                }
            } else if subtab == "list" {
                ListView {
                    transport: transport.clone(),
                    tickets: tickets(),
                    states: states.clone(),
                    selected_keys,
                    on_open: move |k: String| open_ticket_key.set(Some(k)),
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
                git_accounts: git_accounts(),
                server_ssh_key: server_ssh_key(),
                subtab: subtab.to_owned(),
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
            ModalLayer {
                label: "Release Changelog".to_owned(),
                on_close: move |_| changelog_md.set(None),
                div {
                    class: "modal-card modal-wide",
                    onclick: move |e| e.stop_propagation(),
                    div { class: "tb",
                        h3 { style: "margin: 0;", "Release Changelog" }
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
    on_select: EventHandler<String>,
    on_new: EventHandler<()>,
) -> Element {
    if projects.is_empty() {
        return rsx! {
            section { class: "set",
                div {
                    EmptyState {
                        icon: "folder".to_owned(),
                        title: "No Git-backed projects yet".to_owned(),
                        hint: "Bind a repository from Veco or another Git remote to start tracking issues.".to_owned(),
                    }
                    div { style: "display: flex; justify-content: center; padding-bottom: var(--s4);",
                        button {
                            r#type: "button",
                            class: "btn primary",
                            onclick: move |_| on_new.call(()),
                            "Create First Project"
                        }
                    }
                }
            }
        };
    }

    rsx! {
        div { class: "desk-project-grid",
            for p in projects {
                {
                    let key = p.key.clone();
                    let storage = p.effective_storage_mode().to_owned();
                    let has_repo = p.has_bound_repo();
                    let sync_tone = if !has_repo || p.last_git_sync_error.is_some() {
                        StatusTone::Fail
                    } else if storage == "git" {
                        StatusTone::Ok
                    } else {
                        StatusTone::None
                    };
                    let storage_label = if storage == "git" {
                        p.git_ref.clone()
                    } else {
                        "local db".to_owned()
                    };
                    rsx! {
                        button {
                            r#type: "button",
                            class: "desk-project-card",
                            onclick: move |_| on_select.call(key.clone()),
                            div { class: "desk-project-top",
                                span { class: "desk-key-badge", "{p.key}" }
                                strong { style: "font-size: 15px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", "{p.name}" }
                                span { style: "margin-left: auto;",
                                    Badge { label: storage_label, tone: sync_tone }
                                }
                            }
                            if !p.description.trim().is_empty() {
                                span { class: "mute", style: "font-size: var(--site-font-small);", "{p.description}" }
                            }
                            div { class: "desk-project-meta",
                                span { style: "display: inline-flex; align-items: center; gap: 6px; font-family: var(--site-code-font);",
                                    Icon { name: "branch".to_owned(), size: 12 }
                                    "{p.repo_binding.clone().unwrap_or_else(|| \"(unbound)\".into())}"
                                }
                                span { "{p.next_issue_number.saturating_sub(1)} issues" }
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
                            input {
                                value: "{title}",
                                placeholder: "Short summary of your request",
                                oninput: move |e| title.set(e.value()),
                            }
                        }
                        div { class: "desk-field",
                            label { "Your Name / Contact" }
                            input {
                                value: "{reporter_name}",
                                placeholder: "Optional name or handle",
                                oninput: move |e| reporter_name.set(e.value()),
                            }
                        }
                        div { class: "desk-field",
                            label { "Details (Markdown)" }
                            textarea {
                                rows: 6,
                                value: "{description_md}",
                                placeholder: "Describe steps, context, or desired outcome…",
                                oninput: move |e| description_md.set(e.value()),
                            }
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
                                            match tr
                                                .request_json("POST", &format!("/bff/v1/desk/intake/{sl}"), Some(body))
                                                .await
                                            {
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

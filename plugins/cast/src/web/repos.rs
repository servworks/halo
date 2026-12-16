//! Repositories Home, Owner, and Repo Detail views.

use crate::protocol::{
    AddRepoReq, DispatchRunReq, RepoSummary, RunSummary, TriggerRefReq, TriggerRunReq,
    is_active_status,
};
use crate::state::{CastStore, Folder, LoadState};
use crate::web::{
    LogStreamSlot, RepoRoute, RepoTab, build, duration_sec, fmt_secs_compact, fmt_took, fmt_when,
    plural, repo_band_tabs, repo_runs_for, rules, run_label, run_target, status_tone,
};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{
        Badge, ConfirmButton, CopyButton, Icon, LiveStatusPill, PageBand, SparkPoint, Sparkline,
        StatusDot,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone, routes::encode_segment};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq)]
struct WorkflowInputSpec {
    name: String,
    description: String,
    default: String,
    options: Vec<String>,
    required: bool,
}

fn extract_effective_inputs(effective: Option<&serde_json::Value>) -> Vec<WorkflowInputSpec> {
    let Some(inputs) = effective.and_then(|v| v.get("inputs")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(map) = inputs.as_object() {
        for (name, spec) in map {
            let description = spec
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let default = spec
                .get("default")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_bool().map(|b| b.to_string()))
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            let options = spec
                .get("options")
                .or_else(|| spec.get("choices"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let required = spec
                .get("required")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            out.push(WorkflowInputSpec {
                name: name.clone(),
                description,
                default,
                options,
                required,
            });
        }
    } else if let Some(arr) = inputs.as_array() {
        for spec in arr {
            let Some(name) = spec.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let description = spec
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let default = spec
                .get("default")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let options = spec
                .get("options")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let required = spec
                .get("required")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            out.push(WorkflowInputSpec {
                name: name.to_owned(),
                description,
                default,
                options,
                required,
            });
        }
    }
    out
}

#[component]
pub fn ReposRouter(
    store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    live_enabled: Signal<bool>,
    auto_open_add_repo: bool,
    log_stream: LogStreamSlot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! {
            PageBand { title: "Repositories".to_owned(), icon: "overview".to_owned() }
            match &current.overview {
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                _ => rsx! { div { class: "card mute", "Loading repositories…" } },
            }
        };
    };

    match route() {
        RepoRoute::Home | RepoRoute::Owner { .. } => rsx! {
            RepoBrowser {
                store,
                repos: ov.repos,
                runs: ov.runs,
                transport,
                is_admin,
                route,
                live_enabled,
                auto_open_add_repo,
                on_flash,
            }
        },
        RepoRoute::Repo {
            forge: _,
            owner,
            name,
            tab,
        } => {
            let full_name = format!("{owner}/{name}");
            let Some(repo) = ov.repos.iter().find(|r| r.full_name == full_name).cloned() else {
                return rsx! {
                    PageBand {
                        title: "Not found".to_owned(),
                        icon: "paths".to_owned(),
                        crumbs: vec![("home".to_owned(), "Repositories".to_owned())],
                        on_crumb: move |_| route.set(RepoRoute::Home),
                    }
                    div { class: "card empty", "repository not found" }
                };
            };
            match tab {
                RepoTab::Builds => rsx! {
                    RepoDetailView {
                        key: "{full_name}",
                        store,
                        repo,
                        all_runs: ov.runs,
                        transport,
                        is_admin,
                        route,
                        live_enabled,
                        on_flash,
                    }
                },
                RepoTab::Rules => rsx! {
                    rules::RepoRulesView {
                        store,
                        repo,
                        all_runs: ov.runs,
                        transport,
                        is_admin,
                        route,
                        on_flash,
                    }
                },
            }
        }
        RepoRoute::Build {
            forge,
            owner,
            name,
            run_id,
        } => rsx! {
            build::BuildDetailView {
                key: "{run_id}",
                store,
                forge,
                owner,
                name,
                run_id,
                transport,
                is_admin,
                route,
                live_enabled,
                log_stream,
                on_flash,
            }
        },
        RepoRoute::Log {
            forge,
            owner,
            name,
            run_id,
            attr,
            job_id,
            is_eval,
        } => rsx! {
            build::LogView {
                store,
                forge,
                owner,
                name,
                run_id,
                attr,
                job_id,
                is_eval,
                transport,
                is_admin,
                route,
                log_stream,
                on_flash,
            }
        },
    }
}

#[component]
fn AddRepoDrawer(
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    #[props(default = false)] initial_open: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut url = use_signal(String::new);
    let mut branch = use_signal(|| "main".to_owned());
    let mut interval = use_signal(|| "60".to_owned());

    let submit = move |e: Event<FormData>| {
        e.prevent_default();
        let client = transport.clone();
        let parsed_interval = interval().trim().parse::<u64>().unwrap_or(0);
        let req = AddRepoReq {
            url: url().trim().to_owned(),
            branch: branch().trim().to_owned(),
            poll_interval: parsed_interval,
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.add_repo(&client, req).await {
                Ok(res) => {
                    url.set(String::new());
                    branch.set("main".to_owned());
                    interval.set("60".to_owned());
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    rsx! {
        details { class: "reveal", open: initial_open,
            summary {
                Icon { name: "plus".to_owned(), size: 15 }
                "Add repository"
            }
            div { class: "panel",
                p { class: "mute",
                    "Any git URL this server can fetch. Its "
                    code { "flake.nix" }
                    " is built from the "
                    code { "checks" }
                    " output, for every system it lists; new commits on the branch are picked up within the interval."
                }
                form { class: "fields", onsubmit: submit,
                    label { r#for: "add-url", "git URL" }
                    input {
                        id: "add-url",
                        required: true,
                        placeholder: "https://veco.bresilla.com/user/folder/repo.git",
                        value: "{url}",
                        oninput: move |e| url.set(e.value()),
                    }
                    label { r#for: "add-branch", "branch" }
                    input {
                        id: "add-branch",
                        value: "{branch}",
                        oninput: move |e| branch.set(e.value()),
                    }
                    label { r#for: "add-interval", "check every" }
                    input {
                        id: "add-interval",
                        title: "seconds between checks, 30 to 86400",
                        value: "{interval}",
                        oninput: move |e| interval.set(e.value()),
                    }
                    span {}
                    button { r#type: "submit", "Add repository" }
                }
            }
        }
    }
}

fn folder_rows(
    folder: &Folder,
    parent: &str,
    forge: &str,
    selected: &str,
    mut route: Signal<RepoRoute>,
    mut expanded: Signal<bool>,
) -> Element {
    rsx! {
        for (name, child) in &folder.children {
            {
                let path = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
                let active = path == selected;
                let target = RepoRoute::Owner { forge: forge.to_owned(), owner: path.clone() };
                let row = rsx! {
                    a {
                        class: if active { "cast-folder on" } else { "cast-folder" },
                        aria_current: if active { "page" } else { "false" },
                        href: "#",
                        title: "{path}",
                        onclick: move |e| {
                            e.prevent_default();
                            expanded.set(false);
                            route.set(target.clone());
                        },
                        Icon { name: if active { "folder-open".to_owned() } else { "folder".to_owned() }, size: 16 }
                        span { "{name}" }
                        small { "{child.count}" }
                    }
                };
                if child.children.is_empty() {
                    row
                } else {
                    rsx! {
                        details { class: "cast-dir", open: parent.is_empty() || Folder::contains(&path, selected),
                            summary {
                                Icon { name: "chevron-right".to_owned(), size: 14, class: "cast-chevron".to_owned() }
                                {row}
                            }
                            div { class: "cast-subtree", {folder_rows(child, &path, forge, selected, route, expanded)} }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RepoBrowser(
    mut store: Signal<CastStore>,
    mut repos: Vec<RepoSummary>,
    runs: Vec<RunSummary>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    mut live_enabled: Signal<bool>,
    auto_open_add_repo: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut filter = use_signal(String::new);
    let mut recent = use_signal(|| false);
    let mut expanded = use_signal(|| false);
    let (forge, path) = match route() {
        RepoRoute::Owner { forge, owner } => (forge, owner),
        _ => (String::new(), String::new()),
    };
    let mut roots = BTreeMap::<String, Folder>::new();
    repos.sort_by_cached_key(|r| r.full_name.to_lowercase());
    for r in &repos {
        roots.entry(r.forge.clone()).or_default().insert(&r.owner);
    }
    let search = query().trim().to_lowercase();
    let status = filter();
    let scoped: Vec<_> = repos
        .iter()
        .filter(|r| {
            (path.is_empty() || (r.forge == forge && Folder::contains(&path, &r.owner)))
                && r.full_name.to_lowercase().contains(&search)
        })
        .collect();
    let mut rows = vec![];
    let mut active = 0;
    for repo in &scoped {
        let history = repo_runs_for(repo, &runs);
        let latest = history.first().copied();
        if latest.is_some_and(|r| is_active_status(&r.status)) {
            active += 1;
        }
        if recent() {
            rows.extend(history.into_iter().map(|run| (*repo, Some(run))));
        } else {
            rows.push((*repo, latest));
        }
    }
    rows.retain(|(_, run)| match status.as_str() {
        "active" => run.is_some_and(|r| is_active_status(&r.status)),
        "failed" => run.is_some_and(|r| status_tone(&r.status) == StatusTone::Fail),
        "passed" => run.is_some_and(|r| status_tone(&r.status) == StatusTone::Ok),
        "idle" => run.is_none(),
        _ => true,
    });
    if recent() {
        rows.sort_by(|a, b| b.1.map(|r| &r.created_at).cmp(&a.1.map(|r| &r.created_at)));
        rows.truncate(30);
    }
    let title = path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("Repositories")
        .to_owned();
    let mut crumbs = super::folder_crumbs(&path);
    crumbs.pop();
    let f = forge.clone();
    let refresh = transport.clone();
    rsx! {
        PageBand {
            title,
            icon: if path.is_empty() { "repo".to_owned() } else { "folder-open".to_owned() },
            crumbs,
            on_crumb: move |target: String| {
                route.set(match target.strip_prefix("folder:") {
                    Some(owner) => RepoRoute::Owner { forge: f.clone(), owner: owner.to_owned() },
                    None => RepoRoute::Home,
                });
            },
            summary: rsx! {
                LiveStatusPill {
                    label: if live_enabled() { "Live".to_owned() } else { "Paused".to_owned() },
                    active: live_enabled(),
                    tone: if active > 0 { StatusTone::Warn } else { StatusTone::Ok },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| {
                        let client = refresh.clone();
                        spawn(async move {
                            let mut st = CastStore::default();
                            st.load_overview(&client).await;
                            store.write().overview = st.overview;
                        });
                    },
                }
                if active > 0 { Badge { label: format!("{active} active"), tone: StatusTone::Warn } }
            },
        }
        div { class: "cast-browser",
            nav { class: "cast-tree", aria_label: "Repository folders",
                halo_plugin::kit::TreeToggle { expanded, label: "Folders", current: path.clone() }
                h3 { "Folders" }
                a {
                    class: if path.is_empty() { "cast-folder on" } else { "cast-folder" },
                    href: "#",
                    onclick: move |e| {
                        e.prevent_default();
                        expanded.set(false);
                        route.set(RepoRoute::Home);
                    },
                    Icon { name: "repo".to_owned(), size: 16 }
                    span { "All repositories" }
                    small { "{repos.len()}" }
                }
                for (key, root) in &roots {
                    if roots.len() > 1 { h3 { "{key}" } }
                    {folder_rows(root, "", key, if *key == forge { &path } else { "" }, route, expanded)}
                }
            }
            div { class: "cast-content",
                div { class: "cast-tools",
                    input {
                        r#type: "search",
                        placeholder: "Find a repository or folder…",
                        aria_label: "Search repositories",
                        value: "{query}",
                        oninput: move |e| query.set(e.value()),
                    }
                    select {
                        aria_label: "Build status",
                        value: "{filter}",
                        onchange: move |e| filter.set(e.value()),
                        option { value: "", "All statuses" }
                        option { value: "active", "Active" }
                        option { value: "failed", "Failed" }
                        option { value: "passed", "Passed" }
                        if !recent() { option { value: "idle", "No builds" } }
                    }
                    if is_admin {
                        AddRepoDrawer { store, transport: transport.clone(), initial_open: auto_open_add_repo, on_flash }
                    }
                }
                div { class: "gbox cast-list",
                    div { class: "gbox-head cast-switch",
                        for (mode, label) in [(false, "Repositories"), (true, "Recent builds")] {
                            button {
                                aria_pressed: recent() == mode,
                                onclick: move |_| {
                                    if mode && filter() == "idle" { filter.set(String::new()); }
                                    recent.set(mode);
                                },
                                "{label}"
                            }
                        }
                        span { class: "mute", "{rows.len()}" }
                    }
                    if rows.is_empty() {
                        div { class: "empty",
                            if repos.is_empty() { "No repositories yet" }
                            else if !search.is_empty() || !status.is_empty() {
                                "No matches in this folder. "
                                button { class: "ghost small", onclick: move |_| {
                                    query.set(String::new());
                                    filter.set(String::new());
                                }, "Clear filters" }
                            }
                            else if recent() { "No builds yet" }
                            else { "This folder is empty" }
                        }
                    }
                    for (repo, run) in rows {
                        {
                            let repo_target = RepoRoute::Repo { forge: repo.forge.clone(), owner: repo.owner.clone(), name: repo.name.clone(), tab: RepoTab::Builds };
                            let owner = if repo.owner == path { "" } else { repo.owner.strip_prefix(&format!("{path}/")).unwrap_or(&repo.owner) };
                            let branch = run.map(run_target).filter(|s| !s.is_empty()).unwrap_or_else(|| repo.default_branch.clone());
                            rsx! {
                                div { class: "cast-row open-row",
                                    div { class: "cast-project",
                                        Icon { name: "repo".to_owned(), size: 17 }
                                        a { class: "row-target", href: "#", title: "{repo.full_name}", onclick: move |e| {
                                                e.prevent_default();
                                                route.set(repo_target.clone());
                                            },
                                            if !owner.is_empty() { span { class: "mute", "{owner} / " } }
                                            strong { "{repo.name}" }
                                        }
                                        if repo.private { Badge { label: "Private".to_owned(), tone: StatusTone::None } }
                                    }
                                    span { class: "cast-branch", title: "{branch}",
                                        Icon { name: "branch".to_owned(), size: 13 }
                                        span { "{branch}" }
                                    }
                                    if let Some(b) = run {
                                        {
                                            let build_target = RepoRoute::Build { forge: repo.forge.clone(), owner: repo.owner.clone(), name: repo.name.clone(), run_id: b.id.clone() };
                                            let took = fmt_took(b.started_at.as_deref(), b.finished_at.as_deref(), is_active_status(&b.status));
                                            rsx! {
                                                a { class: "cast-result", href: "#", onclick: move |e| {
                                                        e.prevent_default();
                                                        route.set(build_target.clone());
                                                    },
                                                    "{run_label(b.number, &b.id)}"
                                                    Badge { label: b.status.clone(), tone: status_tone(&b.status) }
                                                }
                                                span { class: "cast-duration", "{took}" }
                                                time { datetime: "{b.created_at}", title: "{b.created_at}", "{fmt_when(&b.created_at)}" }
                                            }
                                        }
                                    } else {
                                        span { class: "cast-result mute", if repo.enabled { "No builds yet" } else { "Disabled" } }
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
fn RepoDetailView(
    mut store: Signal<CastStore>,
    repo: RepoSummary,
    all_runs: Vec<RunSummary>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    mut live_enabled: Signal<bool>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut loaded_for = use_signal(String::new);
    let mut status_pill = use_signal(|| "all".to_owned());
    let mut branch_filter = use_signal(String::new);
    let mut badge_branch = use_signal(String::new);

    // Trigger ref / dispatch drawer signals.
    let mut trig_kind = use_signal(|| "push".to_owned());
    let mut trig_ref = use_signal(|| {
        if repo.default_branch.is_empty() {
            "main".to_owned()
        } else {
            repo.default_branch.clone()
        }
    });
    let mut trig_commit = use_signal(String::new);
    let mut dispatch_inputs = use_signal(BTreeMap::<String, String>::new);

    // Load per-repo runs history (and repo settings if admin for dispatch inputs).
    let full_for_load = repo.full_name.clone();
    let t_load = transport.clone();
    use_effect(move || {
        if loaded_for() != full_for_load {
            loaded_for.set(full_for_load.clone());
            let c = t_load.clone();
            let full = full_for_load.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_repo_runs(&c, &full, None).await;
                if is_admin && st.repo_settings_for != full {
                    st.load_repo_rules(&c, &full).await;
                }
                let mut current = store.write();
                if let Some(runs) = st.repo_runs.remove(&full) {
                    current.repo_runs.insert(full.clone(), runs);
                }
                if st.repo_settings_for == full {
                    current.repo_settings_for = full;
                    current.repo_settings = st.repo_settings;
                }
            });
        }
    });

    let current = store.read().clone();
    let per_repo_runs: Vec<RunSummary> =
        if let Some(dedicated) = current.repo_runs.get(&repo.full_name) {
            let mut list = dedicated.clone();
            list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            list
        } else {
            repo_runs_for(&repo, &all_runs)
                .into_iter()
                .cloned()
                .collect()
        };

    let workflow_inputs: Vec<WorkflowInputSpec> = if current.repo_settings_for == repo.full_name {
        current
            .repo_settings
            .data()
            .map(|s| extract_effective_inputs(s.effective.as_ref()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let latest = per_repo_runs.first();
    let total_all = per_repo_runs.len();
    let failed_total = per_repo_runs
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Fail)
        .count();
    let running_total = per_repo_runs
        .iter()
        .filter(|b| is_active_status(&b.status))
        .count();
    let ok_total = per_repo_runs
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Ok)
        .count();

    let recent: Vec<&RunSummary> = per_repo_runs.iter().take(20).collect();
    let spark_points: Vec<SparkPoint> = recent
        .iter()
        .rev()
        .filter_map(|b| {
            let secs = duration_sec(b.started_at.as_deref(), b.finished_at.as_deref())?;
            Some(SparkPoint {
                label: run_label(b.number, &b.id),
                value: secs,
                display: fmt_secs_compact(secs.round() as i64),
            })
        })
        .collect();
    let passed = recent
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Ok)
        .count();
    let broken = recent
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Fail)
        .count();
    let completed = passed + broken;
    let pass_rate_pct: Option<u8> = if completed > 0 {
        Some(((passed as f64 / completed as f64) * 100.0).round() as u8)
    } else {
        None
    };

    let bf = branch_filter().trim().to_ascii_lowercase();
    let sp = status_pill();
    let filtered_runs: Vec<&RunSummary> = per_repo_runs
        .iter()
        .filter(|b| {
            let status_ok = match sp.as_str() {
                "failed" => status_tone(&b.status) == StatusTone::Fail,
                "running" => is_active_status(&b.status),
                "succeeded" => status_tone(&b.status) == StatusTone::Ok,
                _ => true,
            };
            let branch_ok = bf.is_empty() || b.branch.to_ascii_lowercase().contains(&bf);
            status_ok && branch_ok
        })
        .collect();

    let forge = if repo.forge.is_empty() {
        "pull_based".to_owned()
    } else {
        repo.forge.clone()
    };
    let latest_failed = latest.is_some_and(|l| status_tone(&l.status) == StatusTone::Fail);
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, Some(total_all), latest_failed);

    let badge_branch_trim = badge_branch().trim().to_owned();
    let badge_qs = if badge_branch_trim.is_empty() {
        String::new()
    } else {
        format!("?branch={}", encode_segment(&badge_branch_trim))
    };
    let badge_rel = format!(
        "/bff/v1/cast/badge/{}/{}.svg{badge_qs}",
        encode_segment(&repo.owner),
        encode_segment(&repo.name)
    );
    let badge_abs = format!(
        "https://cast.bresilla.com/badge/{}/{}.svg{badge_qs}",
        repo.owner, repo.name
    );
    let badge_md = format!("[![cast]({badge_abs})](https://cast.bresilla.com/)");
    let badge_html = format!(
        "<a href=\"https://cast.bresilla.com/\"><img src=\"{badge_abs}\" alt=\"cast\"></a>"
    );

    let f_crumb = forge.clone();
    let f_tab = forge.clone();
    let o_tab = repo.owner.clone();
    let n_tab = repo.name.clone();
    let full_tab = repo.full_name.clone();
    let c_tab = transport.clone();

    let full_trig = repo.full_name.clone();
    let f_trig = forge.clone();
    let o_trig = repo.owner.clone();
    let n_trig = repo.name.clone();
    let c_trig = transport.clone();

    let full_toggle = repo.full_name.clone();
    let next_enabled = !repo.enabled;
    let c_toggle = transport.clone();

    let full_rm = repo.full_name.clone();
    let f_rm = forge.clone();
    let o_rm = repo.owner.clone();
    let c_rm = transport.clone();

    let full_live = repo.full_name.clone();
    let c_live = transport.clone();

    let full_bquery = repo.full_name.clone();
    let c_bquery = transport.clone();

    let full_ref_trig = repo.full_name.clone();
    let f_ref_trig = forge.clone();
    let o_ref_trig = repo.owner.clone();
    let n_ref_trig = repo.name.clone();
    let c_ref_trig = transport.clone();

    let full_disp = repo.full_name.clone();
    let f_disp = forge.clone();
    let o_disp = repo.owner.clone();
    let n_disp = repo.name.clone();
    let c_disp = transport.clone();
    let wf_inputs_for_submit = workflow_inputs.clone();

    let section_note = if failed_total > 0 {
        format!(
            "{} · {failed_total} failed",
            plural(total_all, "build", "builds")
        )
    } else {
        plural(total_all, "build", "builds")
    };

    rsx! {
        PageBand {
            title: repo.name.clone(),
            icon: "repo".to_owned(),
            crumbs: super::folder_crumbs(&repo.owner),
            tabs,
            on_crumb: move |tgt: String| {
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if let Some(path) = tgt.strip_prefix("folder:") {
                    route.set(RepoRoute::Owner {
                        forge: f_crumb.clone(),
                        owner: path.to_owned(),
                    });
                }
            },
            on_tab: move |tid: String| {
                if tid == "rules" && is_admin {
                    let client = c_tab.clone();
                    let full = full_tab.clone();
                    route.set(RepoRoute::Repo {
                        forge: f_tab.clone(),
                        owner: o_tab.clone(),
                        name: n_tab.clone(),
                        tab: RepoTab::Rules,
                    });
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_repo_rules(&client, &full).await;
                        store.set(st);
                    });
                }
            },
            summary: rsx! {
                LiveStatusPill {
                    label: if live_enabled() { "Live".to_owned() } else { "Paused".to_owned() },
                    active: live_enabled(),
                    tone: if running_total > 0 { StatusTone::Warn } else { StatusTone::Ok },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| {
                        let client = c_live.clone();
                        let full = full_live.clone();
                        let br = branch_filter().trim().to_owned();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.refresh(&client).await;
                            let br_opt = (!br.is_empty()).then_some(br.as_str());
                            st.load_repo_runs(&client, &full, br_opt).await;
                            store.set(st);
                        });
                    },
                }
                if let Some(l) = latest {
                    Badge { label: l.status.clone(), tone: status_tone(&l.status) }
                }
                if !repo.enabled { Badge { label: "off", tone: StatusTone::None } }
                if repo.private { Badge { label: "private", tone: StatusTone::None } }
                if !repo.url.is_empty() { code { "{repo.url}" } }
            },
        }
        div { class: "actions repo-actions",
            if is_admin && repo.enabled {
                button {
                    r#type: "button",
                    class: "primary",
                    onclick: move |_| {
                        let client = c_trig.clone();
                        let req = TriggerRunReq {
                            repo: full_trig.clone(),
                            branch: None,
                            commit: None,
                        };
                        let f = f_trig.clone();
                        let o = o_trig.clone();
                        let n = n_trig.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.trigger_run(&client, req).await {
                                Ok(res) => {
                                    if let Some(run_id) = res.redirect.clone().filter(|s| !s.is_empty()) {
                                        st.load_run(&client, run_id.clone()).await;
                                        route.set(RepoRoute::Build {
                                            forge: f,
                                            owner: o,
                                            name: n,
                                            run_id,
                                        });
                                    }
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(e) => on_flash.call(Flash::error(e.message)),
                            }
                        });
                    },
                    "Build now"
                }
                details { class: "reveal ghost",
                    summary { title: "Trigger a ref with workflow inputs",
                        Icon { name: "builds".to_owned(), size: 14 }
                        "Trigger ref"
                    }
                    div { class: "panel",
                        if !workflow_inputs.is_empty() {
                            form {
                                class: "fields",
                                onsubmit: move |e: Event<FormData>| {
                                    e.prevent_default();
                                    let client = c_disp.clone();
                                    let full = full_disp.clone();
                                    let f = f_disp.clone();
                                    let o = o_disp.clone();
                                    let n = n_disp.clone();
                                    let mut map = BTreeMap::new();
                                    let cur = dispatch_inputs();
                                    for spec in &wf_inputs_for_submit {
                                        let v = cur
                                            .get(&spec.name)
                                            .cloned()
                                            .unwrap_or_else(|| spec.default.clone());
                                        map.insert(spec.name.clone(), v);
                                    }
                                    let req = DispatchRunReq {
                                        inputs: map,
                                        r#ref: None,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.dispatch_run(&client, &full, req).await {
                                            Ok(res) => {
                                                if let Some(run_id) = res.redirect.clone().filter(|s| !s.is_empty()) {
                                                    st.load_run(&client, run_id.clone()).await;
                                                    route.set(RepoRoute::Build {
                                                        forge: f,
                                                        owner: o,
                                                        name: n,
                                                        run_id,
                                                    });
                                                }
                                                store.set(st);
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                    });
                                },
                                for spec in &workflow_inputs {
                                    {
                                        let sname = spec.name.clone();
                                        let sname_in = spec.name.clone();
                                        let val = dispatch_inputs()
                                            .get(&sname)
                                            .cloned()
                                            .unwrap_or_else(|| spec.default.clone());
                                        rsx! {
                                            label {
                                                "{spec.name}"
                                                if !spec.description.is_empty() {
                                                    " "
                                                    span { class: "mute", "({spec.description})" }
                                                }
                                            }
                                            if !spec.options.is_empty() {
                                                select {
                                                    value: "{val}",
                                                    onchange: move |e| {
                                                        let mut next = dispatch_inputs();
                                                        next.insert(sname_in.clone(), e.value());
                                                        dispatch_inputs.set(next);
                                                    },
                                                    for opt in &spec.options {
                                                        option { value: "{opt}", selected: val == *opt, "{opt}" }
                                                    }
                                                }
                                            } else {
                                                input {
                                                    required: spec.required,
                                                    placeholder: "{spec.default}",
                                                    value: "{val}",
                                                    oninput: move |e| {
                                                        let mut next = dispatch_inputs();
                                                        next.insert(sname_in.clone(), e.value());
                                                        dispatch_inputs.set(next);
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                                span {}
                                button { r#type: "submit", class: "small", "Dispatch workflow" }
                            }
                            hr { class: "cast-sep" }
                        }
                        form {
                            class: "fields",
                            onsubmit: move |e: Event<FormData>| {
                                e.prevent_default();
                                let client = c_ref_trig.clone();
                                let full = full_ref_trig.clone();
                                let f = f_ref_trig.clone();
                                let o = o_ref_trig.clone();
                                let n = n_ref_trig.clone();
                                let commit_val = trig_commit().trim().to_owned();
                                let req = TriggerRefReq {
                                    kind: trig_kind(),
                                    r#ref: trig_ref().trim().to_owned(),
                                    commit: (!commit_val.is_empty()).then_some(commit_val),
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.trigger_ref(&client, &full, req).await {
                                        Ok(res) => {
                                            if let Some(run_id) = res.redirect.clone().filter(|s| !s.is_empty()) {
                                                st.load_run(&client, run_id.clone()).await;
                                                route.set(RepoRoute::Build {
                                                    forge: f,
                                                    owner: o,
                                                    name: n,
                                                    run_id,
                                                });
                                            }
                                            store.set(st);
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                    }
                                });
                            },
                            label { "kind" }
                            select {
                                value: "{trig_kind}",
                                onchange: move |e| trig_kind.set(e.value()),
                                option { value: "push", selected: trig_kind() == "push", "push (branch)" }
                                option { value: "tag", selected: trig_kind() == "tag", "tag" }
                            }
                            label { "ref" }
                            input {
                                required: true,
                                placeholder: "main or v1.0.0",
                                value: "{trig_ref}",
                                oninput: move |e| trig_ref.set(e.value()),
                            }
                            label { "commit (optional)" }
                            input {
                                placeholder: "full or short git SHA",
                                value: "{trig_commit}",
                                oninput: move |e| trig_commit.set(e.value()),
                            }
                            span {}
                            button { r#type: "submit", class: "small", "Trigger ref" }
                        }
                    }
                }
            }
            details { class: "reveal ghost repo-badge",
                summary {
                    Icon { name: "tag".to_owned(), size: 14 }
                    "Status badge"
                }
                div { class: "panel",
                    div { class: "badge-preview",
                        img {
                            class: "cast-badge-img",
                            src: "{badge_rel}",
                            alt: "cast status badge preview",
                        }
                        input {
                            placeholder: "optional branch (default: {repo.default_branch})",
                            value: "{badge_branch}",
                            oninput: move |e| badge_branch.set(e.value()),
                        }
                    }
                    div { class: "badge-snippet",
                        span { class: "mute", "Markdown" }
                        code { "{badge_md}" }
                        CopyButton { text: badge_md.clone(), title: "Copy Markdown".to_owned() }
                    }
                    div { class: "badge-snippet",
                        span { class: "mute", "HTML" }
                        code { "{badge_html}" }
                        CopyButton { text: badge_html.clone(), title: "Copy HTML".to_owned() }
                    }
                    div { class: "badge-snippet",
                        span { class: "mute", "URL" }
                        code { "{badge_abs}" }
                        CopyButton { text: badge_abs.clone(), title: "Copy URL".to_owned() }
                    }
                }
            }
            if is_admin {
                button {
                    r#type: "button",
                    class: if repo.enabled { "ghost small" } else { "small" },
                    onclick: move |_| {
                        let client = c_toggle.clone();
                        let full = full_toggle.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.toggle_repo(&client, &full, next_enabled).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(e) => on_flash.call(Flash::error(e.message)),
                            }
                        });
                    },
                    if repo.enabled { "Disable" } else { "Enable" }
                }
                ConfirmButton {
                    label: "Remove".to_owned(),
                    class: "danger small".to_owned(),
                    on_confirm: move |_| {
                        let client = c_rm.clone();
                        let full = full_rm.clone();
                        let f = f_rm.clone();
                        let o = o_rm.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.remove_repo(&client, &full).await {
                                Ok(res) => {
                                    store.set(st);
                                    route.set(RepoRoute::Owner { forge: f, owner: o });
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(e) => on_flash.call(Flash::error(e.message)),
                            }
                        });
                    }
                }
            }
        }
        div { class: "grid cast-stats",
            if let Some(l) = latest {
                {
                    let ltone = status_tone(&l.status);
                    let lcls = format!("tile {}", ltone.css_class());
                    let summary_tone = match pass_rate_pct {
                        Some(p) if p >= 90 => StatusTone::Ok,
                        Some(p) if p >= 60 => StatusTone::Warn,
                        Some(_) => StatusTone::Fail,
                        None => StatusTone::None,
                    };
                    let scls = format!("tile {}", summary_tone.css_class());
                    let lid = l.id.clone();
                    let f_open = forge.clone();
                    let o_open = repo.owner.clone();
                    let n_open = repo.name.clone();
                    let last_took = fmt_took(
                        l.started_at.as_deref(),
                        l.finished_at.as_deref(),
                        is_active_status(&l.status),
                    );
                    let last_took_disp = if last_took.is_empty() { "—" } else { &last_took };
                    let pass_disp = pass_rate_pct
                        .map(|p| format!("{p}%"))
                        .unwrap_or_else(|| "—".to_owned());
                    rsx! {
                        div { class: "{lcls}",
                            h3 { StatusDot { tone: ltone } "Latest build" }
                            dl {
                                dt { "build" }
                                dd {
                                    a {
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let id = lid.clone();
                                            route.set(RepoRoute::Build {
                                                forge: f_open.clone(),
                                                owner: o_open.clone(),
                                                name: n_open.clone(),
                                                run_id: id.clone(),
                                            });
                                        },
                                        "{run_label(l.number, &l.id)}"
                                    }
                                    " "
                                    Badge { label: l.status.clone(), tone: ltone }
                                }
                                dt { "branch" }
                                dd { "{l.branch}" }
                                dt { "started" }
                                dd { "{fmt_when(&l.created_at)}" }
                            }
                        }
                        div { class: "{scls}",
                            h3 {
                                StatusDot { tone: summary_tone }
                                "Pass rate"
                                Badge { label: pass_disp.clone(), tone: summary_tone }
                            }
                            dl {
                                dt { "window" }
                                dd { "last {plural(recent.len(), \"build\", \"builds\")}" }
                                dt { "passed" }
                                dd { "{passed}" }
                                dt { "failed" }
                                dd { "{broken}" }
                            }
                        }
                        div { class: "tile",
                            h3 { "Duration" }
                            dl {
                                dt { "last" }
                                dd { "{last_took_disp}" }
                                dt { "trend" }
                                dd { Sparkline { points: spark_points, width: 136, height: 28 } }
                            }
                        }
                    }
                }
            } else {
                div { class: "tile",
                    h3 { "Repository" }
                    dl {
                        dt { "branch" }
                        dd { "{repo.default_branch}" }
                        dt { "checks" }
                        dd { "every {repo.poll_interval}s" }
                    }
                }
            }
        }
        section { class: "set",
            h3 {
                "Builds"
                span { class: "note", "{section_note}" }
            }
            div {
                div { class: "tb",
                    for (key, lbl, cnt) in [
                        ("all", "All", total_all),
                        ("failed", "Failed", failed_total),
                        ("running", "Running", running_total),
                        ("succeeded", "Succeeded", ok_total),
                    ] {
                        {
                            let k = key.to_owned();
                            let cls = if status_pill() == key { "fpill on" } else { "fpill" };
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "{cls}",
                                    aria_pressed: status_pill() == key,
                                    onclick: move |_| status_pill.set(k.clone()),
                                    "{lbl}"
                                    b { "{cnt}" }
                                }
                            }
                        }
                    }
                    span { class: "spacer" }
                    form {
                        class: "row inline",
                        onsubmit: move |e: Event<FormData>| {
                            e.prevent_default();
                            let client = c_bquery.clone();
                            let full = full_bquery.clone();
                            let br = branch_filter().trim().to_owned();
                            spawn(async move {
                                let mut st = store.read().clone();
                                let br_opt = (!br.is_empty()).then_some(br.as_str());
                                st.load_repo_runs(&client, &full, br_opt).await;
                                store.set(st);
                            });
                        },
                        input {
                            placeholder: "Filter branch…",
                            value: "{branch_filter}",
                            oninput: move |e| branch_filter.set(e.value()),
                        }
                        button { r#type: "submit", class: "ghost", "Fetch" }
                    }
                }
                if filtered_runs.is_empty() {
                    div { class: "empty",
                        if per_repo_runs.is_empty() {
                            "no builds yet: push a commit"
                        } else {
                            "no builds match the active filter"
                        }
                    }
                } else {
                    table { class: "record-table",
                        thead {
                            tr {
                                th { "build" }
                                th { "status" }
                                th { "for" }
                                th { "commit" }
                                th { "started" }
                                th { class: "num", "took" }
                            }
                        }
                        tbody {
                            for b in filtered_runs {
                                {
                                    let bid = b.id.clone();
                                    let f_b = forge.clone();
                                    let o_b = repo.owner.clone();
                                    let n_b = repo.name.clone();
                                    let short_sha = &b.commit[..b.commit.len().min(10)];
                                    let target = run_target(b);
                                    let took = fmt_took(
                                        b.started_at.as_deref(),
                                        b.finished_at.as_deref(),
                                        is_active_status(&b.status),
                                    );
                                    rsx! {
                                        tr { class: "open-row",
                                            td { "data-label": "Build",
                                                a {
                                                    class: "row-target",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let id = bid.clone();
                                                        route.set(RepoRoute::Build {
                                                            forge: f_b.clone(),
                                                            owner: o_b.clone(),
                                                            name: n_b.clone(),
                                                            run_id: id.clone(),
                                                        });
                                                    },
                                                    "{run_label(b.number, &b.id)}"
                                                }
                                            }
                                            td { "data-label": "Status", Badge { label: b.status.clone(), tone: status_tone(&b.status) } }
                                            td { "data-label": "Target", "{target}" }
                                            td { "data-label": "Commit",
                                                if short_sha.is_empty() { "—" } else { code { "{short_sha}" } }
                                            }
                                            td { "data-label": "Started", span { class: "mute", "{fmt_when(&b.created_at)}" } }
                                            td { "data-label": "Took", class: "num", "{took}" }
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

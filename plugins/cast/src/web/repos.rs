//! Repositories Home, Owner, and Repo Detail views.

use crate::protocol::{AddRepoReq, RepoSummary, RunSummary, TriggerRunReq, is_active_status};
use crate::state::{CastStore, LoadState};
use crate::web::{
    LogStreamSlot, RepoRoute, RepoTab, Sparkline, build, duration_sec, fmt_took, fmt_when, plural,
    repo_band_tabs, repo_runs_for, repo_tone_for, rules, run_label, run_target, status_tone,
    worst_tone,
};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
pub fn ReposRouter(
    store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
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
        RepoRoute::Home => rsx! {
            HomeView {
                store,
                repos: ov.repos,
                runs: ov.runs,
                transport,
                is_admin,
                route,
                on_flash,
            }
        },
        RepoRoute::Owner { forge, owner } => rsx! {
            OwnerView {
                store,
                forge,
                owner,
                repos: ov.repos,
                runs: ov.runs,
                transport,
                is_admin,
                route,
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
                        store,
                        repo,
                        all_runs: ov.runs,
                        transport,
                        is_admin,
                        route,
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
                store,
                forge,
                owner,
                name,
                run_id,
                transport,
                is_admin,
                route,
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
        details { class: "reveal",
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
                        placeholder: "https://veco.bresilla.com/bresilla/termworks",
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

fn tally_counts(repos: &[&RepoSummary], all_runs: &[RunSummary]) -> (usize, usize, usize, usize) {
    let (mut f, mut w, mut o, mut i) = (0, 0, 0, 0);
    for r in repos {
        match repo_tone_for(r, all_runs) {
            StatusTone::Fail => f += 1,
            StatusTone::Warn => w += 1,
            StatusTone::Ok => o += 1,
            StatusTone::None => i += 1,
        }
    }
    (f, w, o, i)
}

#[component]
fn RecentBuildsTable(
    mut store: Signal<CastStore>,
    repos: Vec<RepoSummary>,
    runs: Vec<RunSummary>,
    include_owner: bool,
    note: String,
    transport: BrowserTransport,
    mut route: Signal<RepoRoute>,
) -> Element {
    let mut pairs: Vec<(RepoSummary, RunSummary)> = Vec::new();
    for r in &repos {
        let r_runs = repo_runs_for(r, &runs);
        for run in r_runs.into_iter().take(10) {
            pairs.push((r.clone(), run.clone()));
        }
    }
    pairs.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at));
    pairs.truncate(10);

    if pairs.is_empty() {
        return rsx! {};
    }

    rsx! {
        section { class: "set",
            h3 {
                "Recent builds"
                span { class: "note", "{note}" }
            }
            div {
                table {
                    thead {
                        tr {
                            th { "repository" }
                            th { "build" }
                            th { "status" }
                            th { "for" }
                            th { "started" }
                            th { class: "num", "took" }
                        }
                    }
                    tbody {
                        for (repo, b) in pairs {
                            {
                                let label = if include_owner {
                                    repo.full_name.clone()
                                } else {
                                    repo.name.clone()
                                };
                                let f1 = repo.forge.clone();
                                let o1 = repo.owner.clone();
                                let n1 = repo.name.clone();
                                let f2 = repo.forge.clone();
                                let o2 = repo.owner.clone();
                                let n2 = repo.name.clone();
                                let bid = b.id.clone();
                                let c_open = transport.clone();
                                let target = run_target(&b);
                                let took = fmt_took(
                                    b.started_at.as_deref(),
                                    b.finished_at.as_deref(),
                                    is_active_status(&b.status),
                                );
                                rsx! {
                                    tr {
                                        td {
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    route.set(RepoRoute::Repo {
                                                        forge: f1.clone(),
                                                        owner: o1.clone(),
                                                        name: n1.clone(),
                                                        tab: RepoTab::Builds,
                                                    });
                                                },
                                                "{label}"
                                            }
                                        }
                                        td {
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    let client = c_open.clone();
                                                    let id = bid.clone();
                                                    route.set(RepoRoute::Build {
                                                        forge: f2.clone(),
                                                        owner: o2.clone(),
                                                        name: n2.clone(),
                                                        run_id: id.clone(),
                                                    });
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.load_run(&client, id).await;
                                                        store.set(st);
                                                    });
                                                },
                                                "{run_label(b.number, &b.id)}"
                                            }
                                        }
                                        td { Badge { label: b.status.clone(), tone: status_tone(&b.status) } }
                                        td { "{target}" }
                                        td { span { class: "mute", "{fmt_when(&b.created_at)}" } }
                                        td { class: "num", "{took}" }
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
fn HomeView(
    store: Signal<CastStore>,
    repos: Vec<RepoSummary>,
    runs: Vec<RunSummary>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sorted_repos = repos.clone();
    sorted_repos.sort_by(|a, b| {
        a.owner
            .to_ascii_lowercase()
            .cmp(&b.owner.to_ascii_lowercase())
            .then_with(|| b.enabled.cmp(&a.enabled))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });

    let mut groups: BTreeMap<(String, String), Vec<&RepoSummary>> = BTreeMap::new();
    for r in &sorted_repos {
        let forge = if r.forge.is_empty() {
            "pull_based".to_owned()
        } else {
            r.forge.clone()
        };
        let owner = if r.owner.is_empty() {
            r.full_name
                .split('/')
                .next()
                .unwrap_or("unknown")
                .to_owned()
        } else {
            r.owner.clone()
        };
        groups.entry((forge, owner)).or_default().push(r);
    }

    let all_refs: Vec<&RepoSummary> = sorted_repos.iter().collect();
    let (fail_c, warn_c, ok_c, idle_c) = tally_counts(&all_refs, &runs);

    rsx! {
        PageBand {
            title: "Repositories".to_owned(),
            icon: "overview".to_owned(),
            summary: rsx! {
                Badge { label: plural(groups.len(), "owner", "owners"), tone: StatusTone::None }
                Badge { label: plural(sorted_repos.len(), "repository", "repositories"), tone: StatusTone::None }
                if fail_c > 0 { Badge { label: format!("{fail_c} failed"), tone: StatusTone::Fail } }
                if warn_c > 0 { Badge { label: format!("{warn_c} building"), tone: StatusTone::Warn } }
                if ok_c > 0 { Badge { label: format!("{ok_c} ok"), tone: StatusTone::Ok } }
                if idle_c > 0 { Badge { label: format!("{idle_c} idle"), tone: StatusTone::None } }
            },
        }
        if is_admin {
            AddRepoDrawer { store, transport: transport.clone(), on_flash }
        }
        if groups.is_empty() {
            div { class: "card empty", "no repositories yet" }
        } else {
            div { class: "grid",
                for ((forge, owner), group) in groups {
                    {
                        let off = group.iter().filter(|r| !r.enabled).count();
                        let newest = group
                            .iter()
                            .filter_map(|r| {
                                repo_runs_for(r, &runs)
                                    .first()
                                    .map(|run| run.created_at.as_str())
                            })
                            .max();
                        let (gf, gw, go, gi) = tally_counts(&group, &runs);
                        let state = worst_tone(group.iter().map(|r| repo_tone_for(r, &runs)));
                        let f_click = forge.clone();
                        let o_click = owner.clone();
                        rsx! {
                            a {
                                class: "tile",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    route.set(RepoRoute::Owner {
                                        forge: f_click.clone(),
                                        owner: o_click.clone(),
                                    });
                                },
                                h3 {
                                    StatusDot { tone: state }
                                    "{owner}"
                                }
                                dl {
                                    dt { "repositories" }
                                    dd {
                                        "{group.len()}"
                                        if off > 0 {
                                            " "
                                            span { class: "mute", "· {off} off" }
                                        }
                                    }
                                    dt { "latest build" }
                                    dd {
                                        if let Some(ts) = newest {
                                            "{fmt_when(ts)}"
                                        } else {
                                            span { class: "mute", "none yet" }
                                        }
                                    }
                                }
                                div { class: "foot",
                                    if gf > 0 { Badge { label: format!("{gf} failed"), tone: StatusTone::Fail } }
                                    if gw > 0 { Badge { label: format!("{gw} building"), tone: StatusTone::Warn } }
                                    if go > 0 { Badge { label: format!("{go} ok"), tone: StatusTone::Ok } }
                                    if gi > 0 { Badge { label: format!("{gi} idle"), tone: StatusTone::None } }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !sorted_repos.is_empty() {
            RecentBuildsTable {
                store,
                repos: sorted_repos,
                runs,
                include_owner: true,
                note: "across every repository".to_owned(),
                transport,
                route,
            }
        }
    }
}

#[component]
fn OwnerView(
    mut store: Signal<CastStore>,
    forge: String,
    owner: String,
    repos: Vec<RepoSummary>,
    runs: Vec<RunSummary>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut group: Vec<RepoSummary> = repos
        .into_iter()
        .filter(|r| {
            let rf = if r.forge.is_empty() {
                "pull_based"
            } else {
                r.forge.as_str()
            };
            rf == forge && r.owner == owner
        })
        .collect();
    group.sort_by(|a, b| {
        b.enabled.cmp(&a.enabled).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });

    let group_refs: Vec<&RepoSummary> = group.iter().collect();
    let (fail_c, warn_c, ok_c, idle_c) = tally_counts(&group_refs, &runs);

    rsx! {
        PageBand {
            title: owner.clone(),
            icon: "org".to_owned(),
            crumbs: vec![("home".to_owned(), "Repositories".to_owned())],
            on_crumb: move |_| route.set(RepoRoute::Home),
            summary: rsx! {
                Badge { label: plural(group.len(), "repository", "repositories"), tone: StatusTone::None }
                if fail_c > 0 { Badge { label: format!("{fail_c} failed"), tone: StatusTone::Fail } }
                if warn_c > 0 { Badge { label: format!("{warn_c} building"), tone: StatusTone::Warn } }
                if ok_c > 0 { Badge { label: format!("{ok_c} ok"), tone: StatusTone::Ok } }
                if idle_c > 0 { Badge { label: format!("{idle_c} idle"), tone: StatusTone::None } }
            },
        }
        if is_admin {
            AddRepoDrawer { store, transport: transport.clone(), on_flash }
        }
        if group.len() > 12 {
            section { class: "set",
                h3 { "Repositories" }
                div {
                    table {
                        thead {
                            tr {
                                th { "repository" }
                                th { "status" }
                                th { "build" }
                                th { "branch" }
                                th { "started" }
                                th { class: "num", "took" }
                            }
                        }
                        tbody {
                            for r in &group {
                                {
                                    let r_runs = repo_runs_for(r, &runs);
                                    let latest = r_runs.first().copied();
                                    let tone = repo_tone_for(r, &runs);
                                    let f1 = forge.clone();
                                    let o1 = owner.clone();
                                    let n1 = r.name.clone();
                                    let f2 = forge.clone();
                                    let o2 = owner.clone();
                                    let n2 = r.name.clone();
                                    let bid = latest.map(|b| b.id.clone()).unwrap_or_default();
                                    let c_open = transport.clone();
                                    let took = latest
                                        .map(|b| {
                                            fmt_took(
                                                b.started_at.as_deref(),
                                                b.finished_at.as_deref(),
                                                is_active_status(&b.status),
                                            )
                                        })
                                        .unwrap_or_default();
                                    rsx! {
                                        tr {
                                            td {
                                                span { class: "nowrap",
                                                    StatusDot { tone }
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            route.set(RepoRoute::Repo {
                                                                forge: f1.clone(),
                                                                owner: o1.clone(),
                                                                name: n1.clone(),
                                                                tab: RepoTab::Builds,
                                                            });
                                                        },
                                                        "{r.name}"
                                                    }
                                                }
                                            }
                                            td {
                                                if let Some(b) = latest {
                                                    Badge { label: b.status.clone(), tone: status_tone(&b.status) }
                                                } else {
                                                    Badge { label: if r.enabled { "no builds" } else { "off" }, tone: StatusTone::None }
                                                }
                                            }
                                            td {
                                                if let Some(b) = latest {
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let client = c_open.clone();
                                                            let id = bid.clone();
                                                            route.set(RepoRoute::Build {
                                                                forge: f2.clone(),
                                                                owner: o2.clone(),
                                                                name: n2.clone(),
                                                                run_id: id.clone(),
                                                            });
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                st.load_run(&client, id).await;
                                                                store.set(st);
                                                            });
                                                        },
                                                        "{run_label(b.number, &b.id)}"
                                                    }
                                                }
                                            }
                                            td { "{latest.map(|b| b.branch.as_str()).unwrap_or(&r.default_branch)}" }
                                            td {
                                                if let Some(b) = latest {
                                                    span { class: "mute", "{fmt_when(&b.created_at)}" }
                                                }
                                            }
                                            td { class: "num", "{took}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if !group.is_empty() {
            div { class: "grid",
                for r in &group {
                    {
                        let r_runs = repo_runs_for(r, &runs);
                        let latest = r_runs.first().copied();
                        let tone = repo_tone_for(r, &runs);
                        let f_click = forge.clone();
                        let o_click = owner.clone();
                        let n_click = r.name.clone();
                        rsx! {
                            a {
                                class: "tile",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    route.set(RepoRoute::Repo {
                                        forge: f_click.clone(),
                                        owner: o_click.clone(),
                                        name: n_click.clone(),
                                        tab: RepoTab::Builds,
                                    });
                                },
                                h3 {
                                    StatusDot { tone }
                                    "{r.name}"
                                    if r.private { Badge { label: "private", tone: StatusTone::None } }
                                    if !r.enabled { Badge { label: "off", tone: StatusTone::None } }
                                }
                                dl {
                                    if let Some(l) = latest {
                                        {
                                            let took = fmt_took(
                                                l.started_at.as_deref(),
                                                l.finished_at.as_deref(),
                                                is_active_status(&l.status),
                                            );
                                            let took_disp = if took.is_empty() { "—" } else { &took };
                                            rsx! {
                                                dt { "latest" }
                                                dd {
                                                    Badge { label: l.status.clone(), tone: status_tone(&l.status) }
                                                    " "
                                                    span { class: "mute", "{run_label(l.number, &l.id)}" }
                                                }
                                                dt { "branch" }
                                                dd { "{l.branch}" }
                                                dt { "started" }
                                                dd { "{fmt_when(&l.created_at)}" }
                                                dt { "took" }
                                                dd { "{took_disp}" }
                                            }
                                        }
                                    } else {
                                        dt { "latest" }
                                        dd {
                                            span { class: "mute",
                                                if r.enabled { "no builds yet" } else { "off: no builds" }
                                            }
                                        }
                                        dt { "branch" }
                                        dd { "{r.default_branch}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            div { class: "card empty", "no repositories for this owner" }
        }
        RecentBuildsTable {
            store,
            repos: group,
            runs,
            include_owner: false,
            note: format!("across {owner}'s repositories"),
            transport,
            route,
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
    on_flash: EventHandler<Flash>,
) -> Element {
    let runs = repo_runs_for(&repo, &all_runs);
    let latest = runs.first().copied();
    let failed_total = runs
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Fail)
        .count();
    let recent: Vec<&RunSummary> = runs.iter().copied().take(20).collect();
    let durations: Vec<Option<f64>> = recent
        .iter()
        .rev()
        .map(|b| duration_sec(b.started_at.as_deref(), b.finished_at.as_deref()))
        .collect();
    let passed = recent
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Ok)
        .count();
    let broken = recent
        .iter()
        .filter(|b| status_tone(&b.status) == StatusTone::Fail)
        .count();
    let other = recent.len().saturating_sub(passed + broken);

    let forge = if repo.forge.is_empty() {
        "pull_based".to_owned()
    } else {
        repo.forge.clone()
    };
    let latest_failed = latest.is_some_and(|l| status_tone(&l.status) == StatusTone::Fail);
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, Some(runs.len()), latest_failed);

    let f_crumb = forge.clone();
    let o_crumb = repo.owner.clone();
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

    let section_note = if failed_total > 0 {
        format!(
            "{} · {failed_total} failed",
            plural(runs.len(), "build", "builds")
        )
    } else {
        plural(runs.len(), "build", "builds")
    };

    rsx! {
        PageBand {
            title: repo.name.clone(),
            icon: "repo".to_owned(),
            crumbs: vec![
                ("home".to_owned(), "Repositories".to_owned()),
                ("owner".to_owned(), repo.owner.clone()),
            ],
            tabs,
            on_crumb: move |tgt: String| {
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if tgt == "owner" {
                    route.set(RepoRoute::Owner {
                        forge: f_crumb.clone(),
                        owner: o_crumb.clone(),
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
                if let Some(l) = latest {
                    Badge { label: l.status.clone(), tone: status_tone(&l.status) }
                }
                if !repo.enabled { Badge { label: "off", tone: StatusTone::None } }
                if repo.private { Badge { label: "private", tone: StatusTone::None } }
                if !repo.url.is_empty() { code { "{repo.url}" } }
            },
        }
        if is_admin {
            div { class: "actions",
                if repo.enabled {
                    button {
                        r#type: "button",
                        class: "small",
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
                }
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
        div { class: "grid",
            if let Some(l) = latest {
                {
                    let ltone = status_tone(&l.status);
                    let lcls = format!("tile {}", ltone.css_class());
                    let summary_tone = if broken > 0 {
                        if ltone == StatusTone::Fail {
                            StatusTone::Fail
                        } else {
                            StatusTone::Warn
                        }
                    } else {
                        StatusTone::Ok
                    };
                    let scls = format!("tile {}", summary_tone.css_class());
                    let lid = l.id.clone();
                    let f_open = forge.clone();
                    let o_open = repo.owner.clone();
                    let n_open = repo.name.clone();
                    let c_open = transport.clone();
                    let last_took = fmt_took(
                        l.started_at.as_deref(),
                        l.finished_at.as_deref(),
                        is_active_status(&l.status),
                    );
                    let last_took_disp = if last_took.is_empty() { "—" } else { &last_took };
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
                                            let client = c_open.clone();
                                            let id = lid.clone();
                                            route.set(RepoRoute::Build {
                                                forge: f_open.clone(),
                                                owner: o_open.clone(),
                                                name: n_open.clone(),
                                                run_id: id.clone(),
                                            });
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                st.load_run(&client, id).await;
                                                store.set(st);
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
                                "Last {plural(recent.len(), \"build\", \"builds\")}"
                            }
                            dl {
                                dt { "passed" }
                                dd { "{passed}" }
                                dt { "failed" }
                                dd { "{broken}" }
                                dt { "other" }
                                dd { "{other}" }
                            }
                        }
                        div { class: "tile",
                            h3 { "Duration" }
                            dl {
                                dt { "last" }
                                dd { "{last_took_disp}" }
                                dt { "trend" }
                                dd { Sparkline { values: durations } }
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
                if runs.is_empty() {
                    div { class: "empty", "no builds yet: push a commit" }
                } else {
                    table {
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
                            for b in runs {
                                {
                                    let bid = b.id.clone();
                                    let f_b = forge.clone();
                                    let o_b = repo.owner.clone();
                                    let n_b = repo.name.clone();
                                    let c_b = transport.clone();
                                    let short_sha = &b.commit[..b.commit.len().min(10)];
                                    let target = run_target(b);
                                    let took = fmt_took(
                                        b.started_at.as_deref(),
                                        b.finished_at.as_deref(),
                                        is_active_status(&b.status),
                                    );
                                    rsx! {
                                        tr {
                                            td {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c_b.clone();
                                                        let id = bid.clone();
                                                        route.set(RepoRoute::Build {
                                                            forge: f_b.clone(),
                                                            owner: o_b.clone(),
                                                            name: n_b.clone(),
                                                            run_id: id.clone(),
                                                        });
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{run_label(b.number, &b.id)}"
                                                }
                                            }
                                            td { Badge { label: b.status.clone(), tone: status_tone(&b.status) } }
                                            td { "{target}" }
                                            td { code { "{short_sha}" } }
                                            td { span { class: "mute", "{fmt_when(&b.created_at)}" } }
                                            td { class: "num", "{took}" }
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

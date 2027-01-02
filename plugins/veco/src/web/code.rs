//! Repository Code, Tree, Blob, Blame, Commits, Commit Detail, Branches, Tags, Compare, Search, and Activity views.

use super::reader::{self, SourceTools, SymbolOutline};
use super::review::DiffReview;
use crate::highlight::{detect_language, highlight_line, lang_display_name};
use crate::protocol::{
    BranchInfo, CommitOpReq, CommitOpResult, CreateBranchReq, CreatePatchReq, CreateTagReq,
    DeleteFileReq, ForkRepoReq, GitCommitItem, GitRepoSummary, LfsLockInfo, RepoBlobView,
    RepoDocument, RepoTab, RepoTreeView, SaveFileReq, SearchOptions, TagInfo, TriggerCiReq,
    format_signature_badge, parse_lfs_pointer,
};
use crate::source::blob_path;
use crate::state::{LoadState, VecoStore};
use crate::web::{
    archive_href, badge_href, file_icon, fmt_when, mini_avatar, mirror_web_target, raw_href,
    rel_time, render_jj_badges, rss_href, short_did, short_rid, visuals,
};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, copy_with_feedback},
    web::BrowserTransport,
};
use halo_protocol::{
    Flash, StatusTone,
    routes::{encode_repo_id, encode_segment},
};
use std::collections::BTreeMap;

#[component]
pub fn RepoCodeSection(
    repo: GitRepoSummary,
    signed_in: bool,
    #[props(default)] current_user: Option<String>,
    can_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let cur_ref = current
        .active_ref
        .clone()
        .unwrap_or_else(|| repo.default_branch.clone());

    match current.active_tab {
        RepoTab::Commits => {
            if current.active_commit.is_some() {
                rsx! {
                    for commit in current.active_commit {
                        CommitDetailView {
                            key: "{repo.full_name}:{commit.sha}",
                            repo: repo.clone(), cur_ref: cur_ref.clone(), commit, signed_in, transport: transport.clone(), store, on_flash
                        }
                    }
                }
            } else {
                rsx! {
                    CommitsListView { repo, cur_ref, transport, store, on_flash }
                }
            }
        }
        RepoTab::Branches => rsx! {
            BranchesView { repo, cur_ref, signed_in, transport, store, on_flash }
        },
        RepoTab::Tags => rsx! {
            TagsView { repo, signed_in, transport, store, on_flash }
        },
        RepoTab::Compare => rsx! {
            CompareView { repo, cur_ref, signed_in, transport, store, on_flash }
        },
        RepoTab::Search => rsx! {
            RepoSearchView { repo, cur_ref, transport, store, on_flash }
        },
        RepoTab::Activity => rsx! {
            RepoActivityView { repo, can_admin, transport, store, on_flash }
        },
        RepoTab::Graph => rsx! {
            visuals::CommitGraphView { repo, transport, store }
        },
        RepoTab::Treemap => rsx! {
            visuals::CodebaseTreemapView { repo, transport, store }
        },
        _ => {
            if current.blob.is_some() {
                rsx! {
                    for blob in current.blob {
                        BlobView {
                            key: "{repo.full_name}:{cur_ref}:{blob.path}",
                            repo: repo.clone(), cur_ref: cur_ref.clone(), blob, signed_in, transport: transport.clone(), store, on_flash
                        }
                    }
                }
            } else {
                rsx! {
                    TreeView { repo, cur_ref, signed_in, current_user, transport, store, on_flash }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared Repo Controls: Stats Bar, Branch Picker, Clone Popup, File Sidebar
// ---------------------------------------------------------------------------

#[component]
fn RepoStatsBar(
    repo: GitRepoSummary,
    active: String,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let commits_n = store.read().commits.data().map(|c| c.len()).unwrap_or(0);
    let branches_n = repo.branches.len().max(1);
    let tags_n = repo.tags.len();

    let go = |tab: RepoTab| {
        let c = transport.clone();
        move |_: MouseEvent| {
            let client = c.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.active_tab = tab;
                st.blob = None;
                st.blame = None;
                st.active_commit = None;
                st.load_active_tab(&client).await;
                store.set(st);
            });
        }
    };

    rsx! {
        div { class: "repo-stats-bar",
            button {
                r#type: "button",
                class: if active == "commits" { "repo-stat on" } else { "repo-stat" },
                onclick: go(RepoTab::Commits),
                Icon { name: "commit".to_owned(), size: 14 }
                b { "{commits_n}" }
                span { if commits_n == 1 { "Commit" } else { "Commits" } }
            }
            button {
                r#type: "button",
                class: if active == "branches" { "repo-stat on" } else { "repo-stat" },
                onclick: go(RepoTab::Branches),
                Icon { name: "branch".to_owned(), size: 14 }
                b { "{branches_n}" }
                span { if branches_n == 1 { "Branch" } else { "Branches" } }
            }
            button {
                r#type: "button",
                class: if active == "tags" { "repo-stat on" } else { "repo-stat" },
                onclick: go(RepoTab::Tags),
                Icon { name: "tag".to_owned(), size: 14 }
                b { "{tags_n}" }
                span { if tags_n == 1 { "Tag" } else { "Tags" } }
            }
            button {
                r#type: "button",
                class: if active == "graph" { "repo-stat on" } else { "repo-stat" },
                onclick: go(RepoTab::Graph),
                Icon { name: "commit".to_owned(), size: 14 }
                span { "Graph" }
            }
            button {
                r#type: "button",
                class: if active == "treemap" { "repo-stat on" } else { "repo-stat" },
                onclick: go(RepoTab::Treemap),
                Icon { name: "folder".to_owned(), size: 14 }
                span { "Treemap" }
            }
        }
    }
}

#[component]
fn RefPicker(
    repo: GitRepoSummary,
    cur_ref: String,
    #[props(default)] prefix: String,
    on_select: EventHandler<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let mut filter = use_signal(String::new);
    let mut pane = use_signal(|| {
        if !repo.branches.contains(&cur_ref) && repo.tags.contains(&cur_ref) {
            "tags".to_owned()
        } else {
            "branches".to_owned()
        }
    });
    let is_tag = !repo.branches.contains(&cur_ref) && repo.tags.contains(&cur_ref);
    let fq = filter().trim().to_ascii_lowercase();
    let branches: Vec<String> = repo
        .branches
        .iter()
        .filter(|b| fq.is_empty() || b.to_ascii_lowercase().contains(&fq))
        .cloned()
        .collect();
    let tags: Vec<String> = repo
        .tags
        .iter()
        .filter(|t| fq.is_empty() || t.to_ascii_lowercase().contains(&fq))
        .cloned()
        .collect();

    rsx! {
        details { class: "branch-pop",
            summary { class: "branch-btn", aria_label: "Switch branch or tag",
                Icon { name: if is_tag { "tag".to_owned() } else { "branch".to_owned() }, size: 14 }
                if !prefix.is_empty() {
                    span { class: "branch-prefix", "{prefix}" }
                }
                strong { class: "branch-label", "{cur_ref}" }
                Icon { name: "caret-down".to_owned(), size: 12, class: "branch-caret".to_owned() }
            }
            div { class: "branch-menu",
                div { class: "branch-search",
                    input {
                        r#type: "search",
                        class: "branch-filter",
                        placeholder: "Filter branch or tag...",
                        value: "{filter}",
                        oninput: move |e| filter.set(e.value()),
                    }
                }
                div { class: "branch-tabs",
                    button {
                        r#type: "button",
                        class: if pane() == "branches" { "branch-tab on" } else { "branch-tab" },
                        onclick: move |_| pane.set("branches".to_owned()),
                        Icon { name: "branch".to_owned(), size: 13 }
                        span { "Branches" }
                    }
                    button {
                        r#type: "button",
                        class: if pane() == "tags" { "branch-tab on" } else { "branch-tab" },
                        onclick: move |_| pane.set("tags".to_owned()),
                        Icon { name: "tag".to_owned(), size: 13 }
                        span { "Tags" }
                    }
                }
                if pane() == "branches" {
                    div { class: "branch-list",
                        if branches.is_empty() {
                            div { class: "branch-empty", "No matching branches." }
                        } else {
                            for b in branches {
                                {
                                    let b_click = b.clone();
                                    let on = b == cur_ref;
                                    let is_def = b == repo.default_branch;
                                    rsx! {
                                        a {
                                            class: if on { "branch-item on" } else { "branch-item" },
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                on_select.call(b_click.clone());
                                            },
                                            span { class: "branch-check",
                                                if on { Icon { name: "check".to_owned(), size: 13 } }
                                            }
                                            span { class: "branch-item-name", "{b}" }
                                            if is_def {
                                                span { class: "branch-def-tag", "default" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    div { class: "branch-list",
                        if tags.is_empty() {
                            div { class: "branch-none", "No tags" }
                        } else {
                            for t in tags {
                                {
                                    let t_click = t.clone();
                                    let on = t == cur_ref;
                                    rsx! {
                                        a {
                                            class: if on { "branch-item on" } else { "branch-item" },
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                on_select.call(t_click.clone());
                                            },
                                            span { class: "branch-check",
                                                if on { Icon { name: "check".to_owned(), size: 13 } }
                                            }
                                            span { class: "branch-item-name", "{t}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "branch-foot",
                    {
                        let c1 = transport.clone();
                        let c2 = transport.clone();
                        rsx! {
                            a {
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    let client = c1.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        st.active_tab = RepoTab::Branches;
                                        st.blob = None;
                                        st.load_active_tab(&client).await;
                                        store.set(st);
                                    });
                                },
                                "View all branches"
                            }
                            a {
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    let client = c2.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        st.active_tab = RepoTab::Tags;
                                        st.blob = None;
                                        st.load_active_tab(&client).await;
                                        store.set(st);
                                    });
                                },
                                "View all tags"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ClonePopup(repo: GitRepoSummary, cur_ref: String, on_flash: EventHandler<Flash>) -> Element {
    let mut tab = use_signal(|| "https".to_owned());
    let https_url = format!("https://veco.bresilla.com/{}.git", repo.full_name);
    let ssh_url = format!("git@veco.bresilla.com:{}.git", repo.full_name);
    let default_branch = if repo.default_branch.is_empty() {
        "main"
    } else {
        repo.default_branch.as_str()
    };
    let jj_clone_cmd = format!("jj git clone {https_url}");
    let jj_track_cmd = format!("jj bookmark track {default_branch}@origin");
    let rad_cmd = (!repo.private && repo.radicle_published)
        .then(|| {
            repo.radicle_rid
                .as_ref()
                .map(|rid| format!("rad clone {rid}"))
        })
        .flatten();

    let (active_val, active_hint) = match tab().as_str() {
        "ssh" => (
            ssh_url.clone(),
            "Clone using your SSH key on veco.bresilla.com".to_owned(),
        ),
        "jujutsu" => (
            jj_clone_cmd.clone(),
            "Clone with Jujutsu and track the default bookmark".to_owned(),
        ),
        "radicle" => (
            rad_cmd.clone().unwrap_or_default(),
            "Peer-to-peer clone over Radicle".to_owned(),
        ),
        _ => (
            https_url.clone(),
            "Clone via HTTPS or personal access token".to_owned(),
        ),
    };
    let copy_val = active_val.clone();
    let jj_track_copy = jj_track_cmd.clone();
    let tar_href = archive_href(&repo.full_name, &cur_ref, "tar.gz");
    let zip_href = archive_href(&repo.full_name, &cur_ref, "zip");

    rsx! {
        details { class: "clone-pop",
            summary {
                Icon { name: "code".to_owned(), size: 14 }
                span { "Code" }
                Icon { name: "caret-down".to_owned(), size: 12 }
            }
            div { class: "clone-menu",
                div { class: "clone-tabs", role: "tablist",
                    button {
                        r#type: "button",
                        class: if tab() == "https" { "clone-tab active" } else { "clone-tab" },
                        onclick: move |_| tab.set("https".to_owned()),
                        "HTTPS"
                    }
                    button {
                        r#type: "button",
                        class: if tab() == "ssh" { "clone-tab active" } else { "clone-tab" },
                        onclick: move |_| tab.set("ssh".to_owned()),
                        "SSH"
                    }
                    button {
                        r#type: "button",
                        class: if tab() == "jujutsu" { "clone-tab active" } else { "clone-tab" },
                        onclick: move |_| tab.set("jujutsu".to_owned()),
                        "Jujutsu"
                    }
                    if rad_cmd.is_some() {
                        button {
                            r#type: "button",
                            class: if tab() == "radicle" { "clone-tab active" } else { "clone-tab" },
                            onclick: move |_| tab.set("radicle".to_owned()),
                            "Radicle"
                        }
                    }
                }
                div { class: "clone-body",
                    div { class: "clone-input-row",
                        input { r#type: "text", class: "clone-input", readonly: true, value: "{active_val}" }
                        button {
                            r#type: "button",
                            class: "clone-copy-btn",
                            title: "Copy",
                            onclick: move |_| {
                                let msg = match tab().as_str() {
                                    "jujutsu" => "Copied Jujutsu clone command",
                                    "radicle" => "Copied Radicle clone command",
                                    _ => "Copied clone URL",
                                };
                                copy_with_feedback(&copy_val, on_flash, msg);
                            },
                            Icon { name: "copy".to_owned(), size: 14 }
                        }
                    }
                    div { class: "clone-hint", "{active_hint}" }
                    if tab() == "jujutsu" {
                        div { class: "clone-rad-extra",
                            div { class: "clone-rad-row",
                                span { class: "clone-rad-title", "Track default bookmark" }
                                div { class: "clone-input-row",
                                    input { r#type: "text", class: "clone-input", readonly: true, value: "{jj_track_cmd}" }
                                    button {
                                        r#type: "button",
                                        class: "clone-copy-btn",
                                        title: "Copy bookmark track command",
                                        onclick: move |_| {
                                            copy_with_feedback(&jj_track_copy, on_flash, "Copied bookmark track command");
                                        },
                                        Icon { name: "copy".to_owned(), size: 14 }
                                    }
                                }
                            }
                        }
                    }
                    if tab() == "radicle" && let Some(rid) = &repo.radicle_rid {
                        {
                            let seed_cmd = format!("rad seed {rid}");
                            let sync_cmd = format!("rad sync --fetch {rid}");
                            let sc1 = seed_cmd.clone();
                            let sc2 = sync_cmd.clone();
                            rsx! {
                                div { class: "clone-rad-extra",
                                    div { class: "clone-rad-row",
                                        span { class: "clone-rad-title", "Seed it on your node" }
                                        div { class: "clone-input-row",
                                            input { r#type: "text", class: "clone-input", readonly: true, value: "{seed_cmd}" }
                                            button {
                                                r#type: "button",
                                                class: "clone-copy-btn",
                                                onclick: move |_| {
                                                    copy_with_feedback(&sc1, on_flash, "Copied seed command");
                                                },
                                                Icon { name: "copy".to_owned(), size: 14 }
                                            }
                                        }
                                    }
                                    div { class: "clone-rad-row",
                                        span { class: "clone-rad-title", "Fetch the latest from the network" }
                                        div { class: "clone-input-row",
                                            input { r#type: "text", class: "clone-input", readonly: true, value: "{sync_cmd}" }
                                            button {
                                                r#type: "button",
                                                class: "clone-copy-btn",
                                                onclick: move |_| {
                                                    copy_with_feedback(&sc2, on_flash, "Copied sync command");
                                                },
                                                Icon { name: "copy".to_owned(), size: 14 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "clone-foot",
                    a { href: "{tar_href}",
                        Icon { name: "download".to_owned(), size: 13 }
                        span { "Download .tar.gz" }
                    }
                    a { href: "{zip_href}",
                        Icon { name: "download".to_owned(), size: 13 }
                        span { "Download .zip" }
                    }
                }
            }
        }
    }
}

#[component]
fn RepoRightSidebar(
    repo: GitRepoSummary,
    signed_in: bool,
    #[props(default)] current_user: Option<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut side_q = use_signal(String::new);
    let mut open_desc = use_signal(|| false);
    let mut open_rad = use_signal(|| false);
    let mut open_mir = use_signal(|| false);
    let mut open_rel = use_signal(|| false);
    let mut open_badges = use_signal(|| false);
    let mut show_fork_picker = use_signal(|| false);
    let mut fork_owner = use_signal(|| current_user.clone().unwrap_or_default());
    let mut fork_folder = use_signal(String::new);
    let mut fork_name = use_signal(|| repo.name.clone());
    let mut fork_private = use_signal(|| repo.private);

    let releases = store.read().releases.data().cloned().unwrap_or_default();
    let rad_state = store.read().radicle.data().cloned();
    let rad_global = store
        .read()
        .overview
        .data()
        .map(|o| {
            (
                o.radicle_online || o.radicle_status.node_online,
                o.radicle_status.seeds.len(),
            )
        })
        .unwrap_or((false, 0));

    let mut fork_owners: Vec<String> = Vec::new();
    if let Some(u) = &current_user {
        fork_owners.push(u.clone());
    }
    if let Some(ov) = store.read().overview.data() {
        for o in &ov.orgs {
            if !fork_owners.contains(&o.name) {
                fork_owners.push(o.name.clone());
            }
        }
    }

    let r_watch = repo.full_name.clone();
    let r_star = repo.full_name.clone();
    let r_fork = repo.full_name.clone();
    let cur_watching = repo.watching;
    let cur_starred = repo.starred;

    let run_side_search = {
        let c = transport.clone();
        move || {
            let q = side_q().trim().to_owned();
            let client = c.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.active_tab = RepoTab::Search;
                st.search_query = q.clone();
                if !q.is_empty() {
                    let _ = st.search(&client, &q).await;
                }
                store.set(st);
            });
        }
    };

    rsx! {
        aside { class: "repo-side repo-home-sidebar-top",
            div { class: "side-search",
                input {
                    placeholder: "Search code…",
                    aria_label: "Search code",
                    value: "{side_q}",
                    oninput: move |e| side_q.set(e.value()),
                    onkeydown: {
                        let rs = run_side_search.clone();
                        move |e| {
                            if e.key() == Key::Enter {
                                rs();
                            }
                        }
                    },
                }
                span { class: "kbd-hint", "S" }
                button {
                    r#type: "button",
                    aria_label: "Search",
                    onclick: move |_| run_side_search(),
                    Icon { name: "search".to_owned(), size: 14 }
                }
            }

            div { class: "side-repo-actions",
                div { class: "split-btn",
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: if cur_watching { "split-btn-act on" } else { "split-btn-act" },
                                disabled: !signed_in,
                                onclick: move |_| {
                                    let client = c.clone();
                                    let rn = r_watch.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.toggle_watch(&client, &rn, !cur_watching).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                Icon { name: "eye".to_owned(), size: 13 }
                                span { if cur_watching { "Unwatch" } else { "Watch" } }
                            }
                        }
                    }
                    if signed_in {
                        super::workspace::WatchMenu { key: "{repo.full_name}", repo: repo.full_name.clone() }
                    }
                    span { class: "split-btn-count", "{repo.watchers}" }
                }
                div { class: "split-btn",
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: if cur_starred { "split-btn-act on is-starred" } else { "split-btn-act" },
                                disabled: !signed_in,
                                onclick: move |_| {
                                    let client = c.clone();
                                    let rn = r_star.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.toggle_star(&client, &rn, !cur_starred).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                Icon { name: if cur_starred { "star-fill".to_owned() } else { "star".to_owned() }, size: 13 }
                                span { if cur_starred { "Unstar" } else { "Star" } }
                            }
                        }
                    }
                    span { class: "split-btn-count", "{repo.stars}" }
                }
                div { class: "split-btn",
                    button {
                        r#type: "button",
                        class: if show_fork_picker() { "split-btn-act on" } else { "split-btn-act" },
                        disabled: !signed_in,
                        onclick: move |_| {
                            fork_name.set(repo.name.clone());
                            fork_private.set(repo.private);
                            show_fork_picker.set(!show_fork_picker());
                        },
                        Icon { name: "fork".to_owned(), size: 13 }
                        span { "Fork" }
                    }
                    span { class: "split-btn-count", "{repo.forks}" }
                }
                a {
                    class: "repo-rss-btn",
                    href: "{rss_href(&repo.full_name, None)}",
                    target: "_blank",
                    rel: "noopener",
                    title: "RSS feed",
                    Icon { name: "rss".to_owned(), size: 14 }
                }
            }

            if signed_in && show_fork_picker() {
                div { class: "ns-drawer fork-picker-drawer",
                    div { class: "ns-drawer-head",
                        span {
                            Icon { name: "fork".to_owned(), size: 14 }
                            " Fork "
                            code { "{repo.full_name}" }
                        }
                        button {
                            r#type: "button",
                            class: "ns-icon-btn",
                            onclick: move |_| show_fork_picker.set(false),
                            Icon { name: "x".to_owned(), size: 14 }
                        }
                    }
                    div { class: "stack",
                        div { class: "fields",
                            label { "owner" }
                            select {
                                value: "{fork_owner}",
                                onchange: move |e| fork_owner.set(e.value()),
                                for o in &fork_owners {
                                    option { value: "{o}", "{o}" }
                                }
                            }
                            label { "folder (optional)" }
                            input {
                                placeholder: "forks/experiments",
                                value: "{fork_folder}",
                                oninput: move |e| fork_folder.set(e.value()),
                            }
                            label { "repository name" }
                            input {
                                value: "{fork_name}",
                                oninput: move |e| fork_name.set(e.value()),
                            }
                        }
                        div { class: "options",
                            label { class: "choice",
                                input {
                                    r#type: "checkbox",
                                    checked: fork_private(),
                                    onchange: move |_| fork_private.set(!fork_private()),
                                }
                                b { "Private fork" }
                                span { "restrict fork visibility" }
                            }
                        }
                        div { class: "actions",
                            {
                                let c = transport.clone();
                                let src = r_fork.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let owner = fork_owner().trim().trim_matches('/').to_owned();
                                            let folder = fork_folder().trim().trim_matches('/').to_owned();
                                            let name = fork_name().trim().trim_matches('/').to_owned();
                                            if owner.is_empty() || name.is_empty() {
                                                return;
                                            }
                                            let dst = if folder.is_empty() {
                                                format!("{owner}/{name}")
                                            } else {
                                                format!("{owner}/{folder}/{name}")
                                            };
                                            let req = ForkRepoReq {
                                                dst: Some(dst.clone()),
                                                private: fork_private(),
                                            };
                                            let client = c.clone();
                                            let rn = src.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.fork_repo_with(&client, &rn, req).await {
                                                    Ok(res) => {
                                                        show_fork_picker.set(false);
                                                        on_flash.call(Flash::success(res.message));
                                                        st.open_repo(&client, dst, RepoTab::Code).await;
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        Icon { name: "fork".to_owned(), size: 13 }
                                        span { "Create Fork" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Description section
            section {
                class: if open_desc() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                div {
                    class: "sidebar-head sidebar-toggle",
                    onclick: move |_| open_desc.set(!open_desc()),
                    Icon { name: "book".to_owned(), size: 15 }
                    span { class: "sidebar-title", "Description" }
                    span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                }
                div { class: "sidebar-body",
                    p { class: "repo-description",
                        if repo.description.is_empty() { "No description provided." } else { "{repo.description}" }
                    }
                    if !repo.website.is_empty() {
                        div { class: "sidebar-row",
                            span { class: "sidebar-arrowhead", Icon { name: "globe".to_owned(), size: 14 } }
                            a { class: "sidebar-value", href: "{repo.website}", target: "_blank", rel: "noreferrer noopener", "{repo.website}" }
                        }
                    }
                    if !repo.topics.is_empty() {
                        div { class: "tag-list",
                            for t in &repo.topics {
                                span { class: "topic-pill", "{t}" }
                            }
                        }
                    }
                }
            }

            // Languages and markup groups, capped at 3 entries each
            if !repo.languages.is_empty() {
                {
                    let (code_langs, markup_langs) =
                        crate::protocol::partition_language_shares(&repo.languages, 3);
                    let has_code = !code_langs.items.is_empty();
                    let has_markup = !markup_langs.items.is_empty();
                    let show_subheads = has_code && has_markup;
                    let card_title = if has_code { "Languages" } else { "Markup" };
                    rsx! {
                        if has_code || has_markup {
                            section { class: "sidebar-section",
                                div { class: "sidebar-head",
                                    Icon { name: "code".to_owned(), size: 15 }
                                    span { class: "sidebar-title", "{card_title}" }
                                }
                                div { class: "sidebar-body",
                                    if has_code {
                                        div { class: "lang-group",
                                            if show_subheads {
                                                div { class: "lang-group-head", "Code" }
                                            }
                                            div { class: "lang-bar",
                                                for l in &code_langs.items {
                                                    i { style: "width:{l.percent}%;background:{l.color}", title: "{l.name} {l.percent:.1}%" }
                                                }
                                                if code_langs.other_percent > 0.0 {
                                                    i { class: "lang-other", style: "width:{code_langs.other_percent}%", title: "Other {code_langs.other_percent:.1}%" }
                                                }
                                            }
                                            div { class: "lang-legend",
                                                for l in &code_langs.items {
                                                    span {
                                                        span { class: "lang-dot", style: "background:{l.color}" }
                                                        b { "{l.name}" }
                                                        " {l.percent:.1}%"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if has_markup {
                                        div { class: "lang-group",
                                            if show_subheads {
                                                div { class: "lang-group-head", "Markup" }
                                            }
                                            div { class: "lang-bar",
                                                for l in &markup_langs.items {
                                                    i { style: "width:{l.percent}%;background:{l.color}", title: "{l.name} {l.percent:.1}%" }
                                                }
                                                if markup_langs.other_percent > 0.0 {
                                                    i { class: "lang-other", style: "width:{markup_langs.other_percent}%", title: "Other {markup_langs.other_percent:.1}%" }
                                                }
                                            }
                                            div { class: "lang-legend",
                                                for l in &markup_langs.items {
                                                    span {
                                                        span { class: "lang-dot", style: "background:{l.color}" }
                                                        b { "{l.name}" }
                                                        " {l.percent:.1}%"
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

            // Radicle section
            if !repo.private && repo.radicle_published && let Some(rid) = &repo.radicle_rid {
                {
                    let rid_copy = rid.clone();
                    let clone_cmd = format!("rad clone {rid}");
                    let clone_copy = clone_cmd.clone();
                    let node_online = rad_state
                        .as_ref()
                        .map(|s| s.node_online)
                        .unwrap_or(rad_global.0);
                    let has_seed_telemetry = rad_state.as_ref().is_some_and(|s| s.total_seeds > 0);
                    let (synced_n, total_n) = match rad_state.as_ref() {
                        Some(s) if s.total_seeds > 0 => (s.synced_seeds, s.total_seeds),
                        _ => (0, 0),
                    };
                    let pct = (synced_n * 100).checked_div(total_n).unwrap_or(0);
                    let in_storage = rad_state.as_ref().map(|s| s.in_storage).unwrap_or(true);
                    let dot_class = if !node_online || !in_storage {
                        "sidebar-dot sidebar-dot-warn"
                    } else if !has_seed_telemetry || synced_n > 0 {
                        "sidebar-dot sidebar-dot-ok"
                    } else {
                        "sidebar-dot sidebar-dot-warn"
                    };
                    rsx! {
                        section {
                            class: if open_rad() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                            div {
                                class: "sidebar-head sidebar-toggle",
                                onclick: move |_| open_rad.set(!open_rad()),
                                Icon { name: "radicle".to_owned(), size: 15 }
                                span { class: "{dot_class}", title: if node_online { "Node online" } else { "Node offline" } }
                                span { class: "sidebar-title", "Radicle" }
                                span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                            }
                            div { class: "sidebar-body",
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", "Node" }
                                    span { class: "sidebar-value",
                                        if !node_online {
                                            "Offline"
                                        } else if !in_storage {
                                            "Needs sync"
                                        } else {
                                            "Online"
                                        }
                                    }
                                }
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", "ID" }
                                    button {
                                        r#type: "button",
                                        class: "sidebar-copy",
                                        title: "{rid}",
                                        onclick: move |_| {
                                            copy_with_feedback(&rid_copy, on_flash, "RID copied");
                                        },
                                        span { "{short_rid(rid)}" }
                                        Icon { name: "copy".to_owned(), size: 12 }
                                    }
                                }
                                if total_n > 0 {
                                    div { class: "sidebar-row",
                                        span { class: "sidebar-key", "Seeds" }
                                        span { class: "sidebar-seeds",
                                            span { class: "sidebar-bar", span { style: "width:{pct}%" } }
                                            span { "{synced_n}/{total_n}" }
                                        }
                                    }
                                }
                                if !repo.radicle_delegates.is_empty() {
                                    div { class: "sidebar-row",
                                        span { class: "sidebar-key", "Delegate" }
                                        span { class: "sidebar-value",
                                            "{repo.radicle_delegates.iter().map(|d| short_did(d)).collect::<Vec<_>>().join(\", \")}"
                                        }
                                    }
                                }
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", "Clone" }
                                    button {
                                        r#type: "button",
                                        class: "sidebar-copy",
                                        onclick: move |_| {
                                            copy_with_feedback(&clone_copy, on_flash, "Clone command copied");
                                        },
                                        span { "rad clone" }
                                        Icon { name: "copy".to_owned(), size: 12 }
                                    }
                                }
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", "" }
                                    {
                                        let rid_nav = rid.clone();
                                        let nav_page = try_use_context::<Signal<super::VecoPage>>();
                                        let prefs = try_use_context::<Signal<super::radicle_explorer::RadicleViewerPrefs>>()
                                            .map(|s| s())
                                            .unwrap_or_default();
                                        let use_ext = prefs.mode == super::radicle_explorer::RadicleViewerMode::External;
                                        let ext_url = super::radicle_explorer::external_radicle_repo_url(&prefs.seed_host, rid);
                                        rsx! {
                                            div { class: "inline-actions", style: "gap:10px;flex-wrap:wrap",
                                                if use_ext {
                                                    a {
                                                        class: "sidebar-more",
                                                        href: "{ext_url}",
                                                        target: "_blank",
                                                        rel: "noopener",
                                                        "app.radicle.xyz ↗"
                                                    }
                                                    a {
                                                        class: "sidebar-more",
                                                        href: "/radicle/{rid}",
                                                        onclick: move |e| {
                                                            if let Some(mut pg) = nav_page {
                                                                e.prevent_default();
                                                                store.write().active_repo = None;
                                                                pg.set(super::VecoPage::RadicleRepo(rid_nav.clone()));
                                                            }
                                                        },
                                                        "Local →"
                                                    }
                                                } else {
                                                    a {
                                                        class: "sidebar-more",
                                                        href: "/radicle/{rid}",
                                                        onclick: move |e| {
                                                            if let Some(mut pg) = nav_page {
                                                                e.prevent_default();
                                                                store.write().active_repo = None;
                                                                pg.set(super::VecoPage::RadicleRepo(rid_nav.clone()));
                                                            }
                                                        },
                                                        "Explorer →"
                                                    }
                                                    a {
                                                        class: "sidebar-more",
                                                        href: "{ext_url}",
                                                        target: "_blank",
                                                        rel: "noopener",
                                                        "app.radicle.xyz ↗"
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

            // Mirror section
            if !repo.mirrors.is_empty() {
                {
                    let bad = repo.mirrors.iter().any(|m| m.status != "ok" && m.status != "synced");
                    rsx! {
                        section {
                            class: if open_mir() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                            div {
                                class: "sidebar-head sidebar-toggle",
                                onclick: move |_| open_mir.set(!open_mir()),
                                Icon { name: "mirror".to_owned(), size: 15 }
                                span { class: if bad { "sidebar-dot sidebar-dot-warn" } else { "sidebar-dot sidebar-dot-ok" } }
                                span { class: "sidebar-title", "Mirror" }
                                span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                            }
                            div { class: "sidebar-body",
                                for m in &repo.mirrors {
                                    {
                                        let arrow = match m.mode.as_str() {
                                            "push" => "↗",
                                            "pull" => "↙",
                                            _ => "↔",
                                        };
                                        let dot_cls = if m.status == "ok" || m.status == "synced" {
                                            "sidebar-dot sidebar-dot-ok"
                                        } else {
                                            "sidebar-dot sidebar-dot-warn"
                                        };
                                        let (label, href) = mirror_web_target(&m.url)
                                            .unwrap_or_else(|| (m.url.clone(), "#".to_owned()));
                                        rsx! {
                                            div { class: "sidebar-entry",
                                                div { class: "sidebar-row sidebar-link",
                                                    span { class: "sidebar-arrowhead", "{arrow}" }
                                                    a { class: "sidebar-value", href: "{href}", target: "_blank", rel: "noopener", "{label}" }
                                                    span { class: "{dot_cls}" }
                                                }
                                                if !m.message.is_empty() && m.status != "ok" {
                                                    div { class: "sidebar-detail", "{m.message}" }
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

            // Releases section
            if !releases.is_empty() {
                {
                    let latest = &releases[0];
                    let c_rel = transport.clone();
                    rsx! {
                        section {
                            class: if open_rel() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                            div {
                                class: "sidebar-head sidebar-toggle",
                                onclick: move |_| open_rel.set(!open_rel()),
                                Icon { name: "tag".to_owned(), size: 15 }
                                span { class: "sidebar-title", "Releases" }
                                span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                            }
                            div { class: "sidebar-body",
                                div { class: "sidebar-row",
                                    a {
                                        class: "row-link sidebar-value",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let client = c_rel.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                st.active_tab = RepoTab::Releases;
                                                st.load_active_tab(&client).await;
                                                store.set(st);
                                            });
                                        },
                                        "{latest.title}"
                                    }
                                    Badge { label: latest.tag_name.clone(), tone: StatusTone::Ok }
                                }
                                div { class: "sidebar-row",
                                    span { class: "mute", "{rel_time(&latest.published_at)}" }
                                }
                                div { class: "sidebar-row",
                                    span { class: "sidebar-more", "All {releases.len()} release(s) →" }
                                }
                            }
                        }
                    }
                }
            }

            // Embeddable SVG Badges section
            section {
                class: if open_badges() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                div {
                    class: "sidebar-head sidebar-toggle",
                    onclick: move |_| open_badges.set(!open_badges()),
                    Icon { name: "shield".to_owned(), size: 15 }
                    span { class: "sidebar-title", "Badges" }
                    span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                }
                div { class: "sidebar-body",
                    for (label, kind) in [
                        ("CI status", "ci.svg"),
                        ("Latest release", "release.svg"),
                        ("Open issues", "issues.svg"),
                    ] {
                        {
                            let src = badge_href(&repo.full_name, kind);
                            let direct = format!("https://veco.bresilla.com/{}/-/badge/{kind}", repo.full_name);
                            let md = format!("![{label}]({direct})");
                            let url_copy = direct.clone();
                            let md_copy = md.clone();
                            rsx! {
                                div { class: "badge-preview-row",
                                    div { class: "inline-actions", style: "gap:6px;min-width:0",
                                        img { src: "{src}", alt: "{label}", class: "repo-badge-img" }
                                    }
                                    div { class: "inline-actions", style: "gap:4px",
                                        button {
                                            r#type: "button",
                                            class: "blob-icon-btn",
                                            title: "Copy Markdown badge",
                                            onclick: move |_| {
                                                copy_with_feedback(&md_copy, on_flash, "Badge Markdown copied");
                                            },
                                            span { style: "font-size:10px", "MD" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "blob-icon-btn",
                                            title: "Copy SVG URL",
                                            onclick: move |_| {
                                                copy_with_feedback(&url_copy, on_flash, "Badge URL copied");
                                            },
                                            Icon { name: "copy".to_owned(), size: 12 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            visuals::EcosystemSidebarCards {
                repo: repo.clone(),
                ecosystem: store.read().ecosystem.clone(),
                on_flash,
            }
        }
    }
}

#[component]
fn LeftTreeSidebar(
    repo_full: String,
    cur_ref: String,
    current_path: String,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let mut tree_open = use_signal(|| false);
    let entries = store.read().root_entries.clone();
    rsx! {
        aside { class: "tree-sidebar", aria_label: "Repository file tree",
            halo_plugin::kit::TreeToggle { expanded: tree_open, label: "Files", current: current_path.clone() }
            div { class: "tree-head", style: "justify-content:flex-start",
                Icon { name: "sidebar".to_owned(), size: 15 }
                span { "Files" }
            }
            if entries.is_empty() {
                div { class: "tree-empty", "No files in repository." }
            } else {
                ul { class: "tree-list",
                    for ent in entries {
                        {
                            let is_dir = ent.kind == "dir" || ent.kind == "tree";
                            let is_active = current_path == ent.path
                                || (is_dir && current_path.starts_with(&format!("{}/", ent.path)));
                            let ep = ent.path.clone();
                            let rn = repo_full.clone();
                            let rf = cur_ref.clone();
                            let c = transport.clone();
                            rsx! {
                                li { style: "display:contents",
                                    a {
                                        class: if is_active { "tree-file active" } else { "tree-file" },
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            tree_open.set(false);
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            let rref = rf.clone();
                                            let path = ep.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                if is_dir {
                                                    st.blob = None;
                                                    st.blame = None;
                                                    match st.fetch_tree(&client, &rname, Some(&rref), &path).await {
                                                        Ok(t) => st.tree = LoadState::Ready(t),
                                                        Err(err) => st.tree = LoadState::Error(err),
                                                    }
                                                } else if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                                                    st.blob = Some(b);
                                                    st.blame = None;
                                                }
                                                store.set(st);
                                            });
                                        },
                                        {file_icon(&ent.name, is_dir)}
                                        span { "{ent.name}" }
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

fn fuzzy_score(path: &str, needle: &str) -> Option<i32> {
    if needle.is_empty() {
        return Some(0);
    }
    let hay = path.to_ascii_lowercase();
    let base = hay.rsplit('/').next().unwrap_or(&hay);
    if base == needle {
        return Some(1000);
    }
    if base.starts_with(needle) {
        return Some(600 - (base.len() as i32));
    }
    if let Some(pos) = base.find(needle) {
        return Some(400 - (pos as i32));
    }
    if let Some(pos) = hay.find(needle) {
        return Some(200 - (pos as i32));
    }
    let mut score = 0i32;
    let mut h_chars = hay.chars().enumerate();
    let mut last_idx = 0usize;
    for nc in needle.chars() {
        let mut matched = false;
        for (idx, hc) in h_chars.by_ref() {
            if hc == nc {
                score += if idx == last_idx + 1 { 8 } else { 1 };
                last_idx = idx;
                matched = true;
                break;
            }
        }
        if !matched {
            return None;
        }
    }
    Some(score)
}

#[component]
fn GoToFileBox(
    repo_full: String,
    cur_ref: String,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut open = use_signal(|| false);
    let mut active_idx = use_signal(|| 0usize);
    let mut files_fetched_key = use_signal(String::new);

    let ensure_files_loaded = {
        let rn = repo_full.clone();
        let rf = cur_ref.clone();
        let c = transport.clone();
        move || {
            let key = format!("{rn}@{rf}");
            if *files_fetched_key.peek() == key || !store.read().all_files.is_empty() {
                return;
            }
            files_fetched_key.set(key);
            let client = c.clone();
            let rname = rn.clone();
            let rref = rf.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_all_files(&client, &rname, Some(&rref)).await;
                let same_repo = store
                    .read()
                    .active_repo
                    .as_ref()
                    .is_some_and(|r| r.full_name == rname);
                if same_repo {
                    store.write().all_files = st.all_files;
                }
            });
        }
    };

    let all_paths: Vec<String> = {
        let st = store.read();
        if !st.all_files.is_empty() {
            st.all_files.clone()
        } else {
            st.root_entries
                .iter()
                .filter(|e| e.kind != "tree" && e.kind != "dir")
                .map(|e| e.path.clone())
                .collect()
        }
    };

    let q_trim = query().trim().to_ascii_lowercase();
    let mut scored: Vec<(i32, String)> = all_paths
        .iter()
        .filter_map(|p| fuzzy_score(p, &q_trim).map(|sc| (sc, p.clone())))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let matches: Vec<String> = scored.into_iter().take(12).map(|(_, p)| p).collect();
    let match_count = matches.len();
    let expanded = open() && (!q_trim.is_empty() || match_count > 0);
    use_effect(use_reactive((&expanded, &active_idx()), |(visible, _)| {
        if visible {
            halo_plugin::kit::reveal_result(".goto-file-item.on");
        }
    }));

    let open_file = {
        let rn = repo_full.clone();
        let rf = cur_ref.clone();
        let c = transport.clone();
        move |path: String| {
            open.set(false);
            query.set(String::new());
            let client = c.clone();
            let rname = rn.clone();
            let rref = rf.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.active_tab = RepoTab::Code;
                st.blame = None;
                if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                    st.blob = Some(b);
                }
                store.set(st);
            });
        }
    };

    let mut ensure_on_focus = ensure_files_loaded.clone();
    let mut ensure_on_input = ensure_files_loaded;

    rsx! {
        div { class: "goto-file-box",
            input {
                r#type: "search",
                class: "goto-file-input",
                placeholder: "Go to file",
                aria_label: "Go to file",
                role: "combobox", aria_autocomplete: "list",
                aria_expanded: expanded,
                aria_controls: "goto-results",
                aria_activedescendant: if expanded && active_idx() < match_count { Some(format!("goto-{}", active_idx())) } else { None },
                onclick: move |_| open.set(true),
                value: "{query}",
                onfocus: move |_| {
                    open.set(true);
                    ensure_on_focus();
                },
                oninput: move |e| {
                    query.set(e.value());
                    active_idx.set(0);
                    open.set(true);
                    ensure_on_input();
                },
                onkeydown: {
                    let m_list = matches.clone();
                    let mut of = open_file.clone();
                    move |e: KeyboardEvent| {
                        match e.key() {
                            Key::Escape => {
                                e.prevent_default();
                                open.set(false);
                                active_idx.set(0);
                                query.set(String::new());
                            }
                            Key::ArrowDown => {
                                e.prevent_default();
                                open.set(true);
                                if match_count > 0 {
                                    active_idx.set((active_idx() + 1) % match_count);
                                }
                            }
                            Key::ArrowUp => {
                                e.prevent_default();
                                open.set(true);
                                if match_count > 0 {
                                    active_idx.set((active_idx() + match_count - 1) % match_count);
                                }
                            }
                            Key::Enter if expanded => {
                                if let Some(target) = m_list.get(active_idx()).or_else(|| m_list.first()) {
                                    of(target.clone());
                                }
                            }
                            _ => {}
                        }
                    }
                },
            }
            kbd { class: "kbd-hint", "T" }
            if expanded {
                div { class: "goto-file-menu",
                    if matches.is_empty() {
                        div { class: "goto-file-empty", "No matching files." }
                    } else {
                        div { class: "goto-file-list", role: "listbox", id: "goto-results", aria_label: "Matching files",
                            for (idx, path) in matches.iter().enumerate() {
                                {
                                    let p = path.clone();
                                    let mut of = open_file.clone();
                                    let on = idx == active_idx();
                                    let fname = path.rsplit('/').next().unwrap_or(path);
                                    rsx! {
                                        a {
                                            role: "option", aria_selected: on, id: "goto-{idx}", tabindex: "-1",
                                            class: if on { "goto-file-item on" } else { "goto-file-item" },
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                of(p.clone());
                                            },
                                            {file_icon(fname, false)}
                                            span { class: "goto-file-path", "{path}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "goto-file-foot",
                        {
                            let c = transport.clone();
                            let q_for_search = query().trim().to_owned();
                            rsx! {
                                a {
                                    class: "goto-file-search-link",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        open.set(false);
                                        let client = c.clone();
                                        let q = q_for_search.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.active_tab = RepoTab::Search;
                                            st.blob = None;
                                            st.search_query = q.clone();
                                            if !q.is_empty() {
                                                let _ = st.search(&client, &q).await;
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "search".to_owned(), size: 12 }
                                    span { "Search code in repository…" }
                                }
                                button {
                                    r#type: "button",
                                    class: "blob-icon-btn",
                                    title: "Close",
                                    onclick: move |_| open.set(false),
                                    Icon { name: "x".to_owned(), size: 12 }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tree View (Root = 2-col with right sidebar; Subdir = left tree + main)
// ---------------------------------------------------------------------------

#[component]
fn RepoDocuments(
    documents: Vec<RepoDocument>,
    readme: Option<String>,
    repo: String,
    git_ref: String,
    transport: BrowserTransport,
    store: Signal<VecoStore>,
    on_open: EventHandler<String>,
) -> Element {
    let mut selected = use_signal(|| halo_plugin::kit::query_value("doc").unwrap_or_default());
    let active = documents
        .iter()
        .find(|doc| doc.path == *selected.read())
        .unwrap_or(&documents[0]);
    let path = active.path.clone();
    use_effect(use_reactive((&path,), |_| {
        halo_plugin::kit::reveal_active_tab(".readme-head .tabs > .on");
    }));
    rsx! {
        section { class: "readme-box gbox", aria_label: "Repository documents",
            div { class: "readme-head",
                div { class: "tabs", role: "tablist", aria_label: "Documents",
                    for doc in &documents {
                        {
                            let name = doc.path.clone();
                            let current = name == path;
                            let first = name == documents[0].path;
                            let icon = match doc.label.as_str() {
                                "README" => "book",
                                "Changelog" => "history",
                                "Security" => "shield",
                                _ => "file-text",
                            };
                            rsx! {
                                button {
                                    key: "{name}", r#type: "button", title: "{name}",
                                    class: if current { "on" } else { "" },
                                    role: "tab", aria_selected: current, aria_controls: "repo-document",
                                    tabindex: if current { "0" } else { "-1" },
                                    onclick: move |_| {
                                        if !current {
                                            halo_plugin::kit::replace_view_query("doc", (!first).then_some(name.as_str()));
                                            selected.set(name.clone());
                                        }
                                    },
                                    Icon { name: icon.to_owned(), size: 15 }
                                    "{doc.label}"
                                }
                            }
                        }
                    }
                }
                {
                    let file = path.clone();
                    rsx! {
                        button {
                            class: "blob-icon-btn", r#type: "button",
                            title: "Open {file}", aria_label: "Open {file}",
                            onclick: move |_| on_open.call(file.clone()),
                            Icon { name: "file-text".to_owned(), size: 15 }
                        }
                    }
                }
            }
            div { id: "repo-document", role: "tabpanel", aria_label: "{active.label}", tabindex: "0",
                if active.label == "README" && let Some(html) = readme {
                    article { class: "readme-body prose", onmounted: move |_| halo_plugin::kit::document_mounted(), dangerous_inner_html: "{html}" }
                } else {
                    DocumentBody { key: "{path}", repo, git_ref, path, transport, store }
                }
            }
        }
    }
}

#[component]
fn DocumentBody(
    repo: String,
    git_ref: String,
    path: String,
    transport: BrowserTransport,
    store: Signal<VecoStore>,
) -> Element {
    let mut content = use_resource(move || {
        let client = transport.clone();
        let repo = repo.clone();
        let git_ref = git_ref.clone();
        let path = path.clone();
        async move {
            let state = store.peek().clone();
            state
                .fetch_blob(&client, &repo, Some(&git_ref), &path)
                .await
        }
    });
    match &*content.read() {
        Some(Ok(blob)) => rsx! {
            if let Some(html) = &blob.markdown_html {
                article { class: "readme-body prose", onmounted: move |_| halo_plugin::kit::document_mounted(), dangerous_inner_html: "{html}" }
            } else if let Some(text) = &blob.raw_text {
                pre { class: "readme-body doc-plain", onmounted: move |_| halo_plugin::kit::document_mounted(), "{text}" }
            } else {
                p { class: "readme-body mute", "Preview unavailable." }
            }
        },
        Some(Err(e)) => rsx! {
            div { class: "readme-body flash fail", role: "alert",
                "Could not load document: {e}"
                button { r#type: "button", class: "gbtn sm", onclick: move |_| content.restart(), "Retry" }
            }
        },
        None => rsx! { div { class: "readme-body mute", role: "status", "Loading document…" } },
    }
}

#[component]
fn TreeView(
    repo: GitRepoSummary,
    cur_ref: String,
    signed_in: bool,
    #[props(default)] current_user: Option<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_add_file = use_signal(|| false);
    let mut nf_path = use_signal(String::new);
    let mut nf_msg = use_signal(String::new);
    let mut nf_content = use_signal(String::new);

    let current = store.read().clone();
    let tree_opt: Option<RepoTreeView> = current.tree.data().cloned();
    let clean_dir = tree_opt
        .as_ref()
        .map(|t| t.path.trim_matches('/').to_owned())
        .unwrap_or_default();
    let is_subdir = !clean_dir.is_empty();
    let prefix = if is_subdir {
        format!("{clean_dir}/")
    } else {
        String::new()
    };

    let open_path = {
        let rn = repo.full_name.clone();
        let rf = cur_ref.clone();
        let c = transport.clone();
        move |path: String, is_dir: bool| {
            let client = c.clone();
            let rname = rn.clone();
            let rref = rf.clone();
            spawn(async move {
                let mut st = store.read().clone();
                if is_dir {
                    st.blob = None;
                    st.blame = None;
                    match st.fetch_tree(&client, &rname, Some(&rref), &path).await {
                        Ok(t) => st.tree = LoadState::Ready(t),
                        Err(e) => st.tree = LoadState::Error(e),
                    }
                } else if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                    st.blob = Some(b);
                    st.blame = None;
                }
                store.set(st);
            });
        }
    };

    let open_commit = {
        let rn = repo.full_name.clone();
        let c = transport.clone();
        move |sha: String| {
            let client = c.clone();
            let rname = rn.clone();
            spawn(async move {
                let mut st = store.read().clone();
                if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &sha).await {
                    st.active_commit = Some(detail);
                    st.active_tab = RepoTab::Commits;
                }
                store.set(st);
            });
        }
    };

    let on_switch_ref = {
        let c = transport.clone();
        EventHandler::new(move |r: String| {
            let client = c.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.switch_ref(&client, r).await;
                store.set(st);
            });
        })
    };

    let dir_parts: Vec<String> = clean_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let parent_dir = clean_dir
        .rsplit_once('/')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default();

    let latest_commit = tree_opt
        .as_ref()
        .and_then(|t| t.latest_commit.clone())
        .or_else(|| current.commits.data().and_then(|c| c.first().cloned()));

    let filtered_entries: Vec<crate::protocol::TreeEntry> = tree_opt
        .as_ref()
        .map(|t| t.entries.clone())
        .unwrap_or_default();

    let main_col = rsx! {
        div { class: "repo-main",
            if !is_subdir {
                RepoStatsBar { repo: repo.clone(), active: String::new(), transport: transport.clone(), store }
            }

            div { class: "code-toolbar repo-actionbar",
                div { class: "code-toolbar-left",
                    RefPicker {
                        repo: repo.clone(),
                        cur_ref: cur_ref.clone(),
                        on_select: on_switch_ref,
                        transport: transport.clone(),
                        store,
                    }
                    if is_subdir {
                        div { class: "file-crumbs",
                            {
                                let op = open_path.clone();
                                rsx! {
                                    a {
                                        class: "crumb-repo",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            op(String::new(), true);
                                        },
                                        "{repo.name}"
                                    }
                                }
                            }
                            for (idx, seg) in dir_parts.iter().enumerate() {
                                span { class: "mute", "/" }
                                if idx == dir_parts.len() - 1 {
                                    span { class: "crumb-cur", "{seg}" }
                                } else {
                                    {
                                        let target = dir_parts[..=idx].join("/");
                                        let op = open_path.clone();
                                        rsx! {
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    op(target.clone(), true);
                                                },
                                                "{seg}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        {
                            let cp = clean_dir.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "blob-icon-btn",
                                    title: "Copy path",
                                    onclick: move |_| {
                                        copy_with_feedback(&cp, on_flash, "Path copied");
                                    },
                                    Icon { name: "copy".to_owned(), size: 13 }
                                }
                            }
                        }
                    }
                }

                div { class: "code-toolbar-right",
                    GoToFileBox {
                        repo_full: repo.full_name.clone(),
                        cur_ref: cur_ref.clone(),
                        transport: transport.clone(),
                        store,
                    }
                    if signed_in {
                        {
                            let pref = prefix.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "addfile-btn",
                                    onclick: move |_| {
                                        nf_path.set(pref.clone());
                                        show_add_file.set(true);
                                    },
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { "New File" }
                                }
                            }
                        }
                    }
                    if is_subdir {
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm",
                                    onclick: move |_| {
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.active_tab = RepoTab::Commits;
                                            st.load_active_tab(&client).await;
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "history".to_owned(), size: 14 }
                                    span { "History" }
                                }
                            }
                        }
                    } else {
                        ClonePopup { repo: repo.clone(), cur_ref: cur_ref.clone(), on_flash }
                    }
                }
            }

            // New File Drawer
            if signed_in && show_add_file() {
                div { class: "gbox addfile-drawer",
                    div { class: "gbox-head",
                        span { class: "inline-actions", style: "gap:6px",
                            Icon { name: "plus".to_owned(), size: 14 }
                            span { "New file" }
                        }
                        button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_add_file.set(false),
                            Icon { name: "x".to_owned(), size: 14 }
                        }
                    }
                    div { class: "gbox-body",
                        div { class: "stack",
                            div { class: "fields",
                                label { "file path" }
                                input { placeholder: "docs/notes.md", value: "{nf_path}", oninput: move |e| nf_path.set(e.value()) }
                                label { "commit message" }
                                input { placeholder: "docs: add file", value: "{nf_msg}", oninput: move |e| nf_msg.set(e.value()) }
                            }
                            textarea { placeholder: "File contents…", value: "{nf_content}", oninput: move |e| nf_content.set(e.value()) }
                            div { class: "actions",
                                {
                                    let rn = repo.full_name.clone();
                                    let br = cur_ref.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            onclick: move |_| {
                                                let req = SaveFileReq {
                                                    branch: br.clone(),
                                                    path: nf_path().trim().to_owned(),
                                                    content: nf_content(),
                                                    message: nf_msg().trim().to_owned(),
                                                };
                                                if req.path.is_empty() || req.message.is_empty() {
                                                    return;
                                                }
                                                let client = c.clone();
                                                let repo_name = rn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.save_file(&client, &repo_name, req).await {
                                                        Ok(r) => {
                                                            show_add_file.set(false);
                                                            nf_path.set(String::new());
                                                            nf_msg.set(String::new());
                                                            nf_content.set(String::new());
                                                            on_flash.call(Flash::success(r.message));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Commit file"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // File Box
            match &current.tree {
                LoadState::Loading => rsx! { div { class: "file-box", div { class: "gbox-body empty", "Loading files…" } } },
                LoadState::Error(e) => rsx! { div { class: "file-box", div { class: "gbox-body empty", "{e.message}" } } },
                _ => rsx! {
                    div { class: "file-box",
                        div { class: "file-box-head",
                            if let Some(lc) = latest_commit {
                                {
                                    let sha_open = lc.sha.clone();
                                    let sha_open2 = lc.sha.clone();
                                    let oc1 = open_commit.clone();
                                    let oc2 = open_commit.clone();
                                    let short = if lc.short_sha.is_empty() {
                                        lc.sha.chars().take(7).collect::<String>()
                                    } else {
                                        lc.short_sha.clone()
                                    };
                                    rsx! {
                                        div { class: "commit-summary",
                                            {mini_avatar(&lc.author)}
                                            span { class: "row-link", "{lc.author}" }
                                            a {
                                                class: "commit-sha",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    oc1(sha_open.clone());
                                                },
                                                "{short}"
                                            }
                                            {render_jj_badges(
                                                lc.change_id.as_deref(),
                                                lc.change_id_prefix_len,
                                                lc.is_empty,
                                                lc.has_conflict,
                                                lc.divergent,
                                            )}
                                            a {
                                                class: "commit-msg",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    oc2(sha_open2.clone());
                                                },
                                                "{lc.message}"
                                            }
                                        }
                                        span { class: "file-age", title: "{fmt_when(&lc.date)}", "{rel_time(&lc.date)}" }
                                    }
                                }
                            } else {
                                span { class: "mute", "No commits yet" }
                            }
                        }
                        div { class: "file-rows",
                            if is_subdir {
                                {
                                    let op = open_path.clone();
                                    let up = parent_dir.clone();
                                    rsx! {
                                        div { class: "file-row open-row",
                                            a {
                                                class: "file-name is-dir row-target",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    op(up.clone(), true);
                                                },
                                                {file_icon("..", true)}
                                                span { ".." }
                                            }
                                            span { class: "file-msg", "" }
                                            span { class: "file-age", "" }
                                        }
                                    }
                                }
                            }
                            if filtered_entries.is_empty() && !is_subdir {
                                div { class: "gbox-body empty", "This directory is empty." }
                            } else {
                                for ent in filtered_entries {
                                    {
                                        let is_dir = ent.kind == "dir" || ent.kind == "tree";
                                        let ep = ent.path.clone();
                                        let op = open_path.clone();
                                        let cls = if is_dir { "file-name is-dir" } else { "file-name" };
                                        rsx! {
                                            div { class: "file-row open-row",
                                                a {
                                                    class: "{cls} row-target",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        op(ep.clone(), is_dir);
                                                    },
                                                    {file_icon(&ent.name, is_dir)}
                                                    span { "{ent.name}" }
                                                }
                                                span { class: "file-msg", "{ent.last_commit_msg}" }
                                                span {
                                                    class: "file-age",
                                                    title: "{fmt_when(&ent.last_commit_at)}",
                                                    if !ent.last_commit_at.is_empty() {
                                                        "{rel_time(&ent.last_commit_at)}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
            }

            if let Some(tree) = &tree_opt {
                {
                    let documents = if tree.documents.is_empty() {
                        crate::protocol::repo_documents(&tree.entries)
                    } else {
                        tree.documents.clone()
                    };
                    let op = open_path.clone();
                    rsx! {
                        if !documents.is_empty() {
                            RepoDocuments {
                                key: "{tree.repo}:{tree.git_ref}:{tree.path}",
                                documents, readme: tree.readme_html.clone(),
                                repo: tree.repo.clone(), git_ref: tree.git_ref.clone(),
                                transport: transport.clone(), store,
                                on_open: move |path| op(path, false),
                            }
                        }
                    }
                }
            }
        }
    };

    if is_subdir {
        rsx! {
            div { class: "repo-tree-layout",
                LeftTreeSidebar {
                    repo_full: repo.full_name,
                    cur_ref,
                    current_path: clean_dir,
                    transport,
                    store,
                }
                {main_col}
            }
        }
    } else {
        rsx! {
            div { class: "repo-grid-2col",
                {main_col}
                RepoRightSidebar { repo, signed_in, current_user, transport, store, on_flash }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Blob & Blame View (.repo-tree-layout + .blob-commit-bar + .code-wrap)
// ---------------------------------------------------------------------------

/// Classifies a commit ISO-8601 date into an age heatmap bucket `0..=4` (0 = newest).
fn blame_age_bucket(iso: &str) -> u8 {
    let year: i32 = iso.get(0..4).and_then(|s| s.parse().ok()).unwrap_or(2020);
    let month: i32 = iso.get(5..7).and_then(|s| s.parse().ok()).unwrap_or(1);
    let ym = year * 12 + month;
    let now_ym = (halo_plugin::kit::page_now_secs() as i64 / 2_629_746) as i32 + 1970 * 12;
    let diff = (now_ym - ym).max(0);
    if diff <= 1 {
        0
    } else if diff <= 3 {
        1
    } else if diff <= 12 {
        2
    } else if diff <= 24 {
        3
    } else {
        4
    }
}

fn parse_delimited_rows(raw: &str, delim: char) -> Vec<Vec<String>> {
    raw.lines()
        .take(200)
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut out = Vec::new();
            let mut cur = String::new();
            let mut in_quotes = false;
            for ch in line.chars() {
                if ch == '"' {
                    in_quotes = !in_quotes;
                } else if ch == delim && !in_quotes {
                    out.push(cur.trim().to_owned());
                    cur.clear();
                } else {
                    cur.push(ch);
                }
            }
            out.push(cur.trim().to_owned());
            out
        })
        .collect()
}

#[component]
fn BlobView(
    repo: GitRepoSummary,
    cur_ref: String,
    blob: RepoBlobView,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let lower_path = blob.path.to_ascii_lowercase();
    let is_md = blob.markdown_html.is_some();
    let is_svg = lower_path.ends_with(".svg");
    let is_csv = lower_path.ends_with(".csv") || lower_path.ends_with(".tsv");
    let is_json = lower_path.ends_with(".json");
    let lfs_ptr = (!blob.is_binary)
        .then(|| blob.raw_text.as_deref().and_then(parse_lfs_pointer))
        .flatten();
    let is_lfs = lfs_ptr.is_some();
    let has_rich_preview = is_svg || is_csv || is_json;
    let lines_n = blob.raw_text.as_deref().map_or(0, |s| s.lines().count());
    let mut selected_range = use_signal(|| {
        reader::initial_range(&blob_path(&repo.full_name, &cur_ref, &blob.path), lines_n)
    });
    let mut lfs_card_view = use_signal(|| is_lfs && selected_range.peek().is_none());
    let mut lfs_locks = use_signal(Vec::<LfsLockInfo>::new);
    let mut md_rendered = use_signal(|| is_md && selected_range.peek().is_none());
    let mut rich_preview = use_signal(|| (is_svg || is_csv) && selected_range.peek().is_none());
    let mut svg_checker = use_signal(|| true);
    let mut show_tree = use_signal(|| true);
    let mut show_outline = use_signal(|| true);
    let mut show_blame = use_signal(|| false);
    let mut show_edit = use_signal(|| false);
    let mut edit_content = use_signal(|| blob.raw_text.clone().unwrap_or_default());
    let mut edit_msg = use_signal(|| format!("update {}", blob.path));
    let mut loaded_symbols = use_signal(Vec::new);
    let mut had_range = use_signal(|| false);

    use_effect(move || {
        let selection = selected_range();
        if selection.is_some() || *had_range.peek() {
            reader::sync_fragment(selection);
            had_range.set(selection.is_some());
        }
    });

    use_effect(move || {
        let pending = store.read().pending_line;
        if let Some(ln) = pending {
            selected_range.set((ln > 0 && ln <= lines_n).then_some((ln, ln)));
            reader::reveal(ln);
            md_rendered.set(false);
            rich_preview.set(false);
            store.write().pending_line = None;
        }
    });

    {
        let is_bin = blob.is_binary;
        let rn_sym = repo.full_name.clone();
        let rf_sym = cur_ref.clone();
        let bp_sym = blob.path.clone();
        let tr_sym = transport.clone();
        use_effect(move || {
            if is_bin {
                return;
            }
            let client = tr_sym.clone();
            let rname = rn_sym.clone();
            let rref = rf_sym.clone();
            let path = bp_sym.clone();
            spawn(async move {
                let items = VecoStore::fetch_symbols(&client, &rname, Some(&rref), &path).await;
                loaded_symbols.set(items);
            });
        });
    }

    {
        let rn_lfs = repo.full_name.clone();
        let tr_lfs = transport.clone();
        use_effect(move || {
            if !is_lfs {
                return;
            }
            let client = tr_lfs.clone();
            let rname = rn_lfs.clone();
            spawn(async move {
                if let Ok(locks) = VecoStore::fetch_lfs_locks(&client, &rname).await {
                    lfs_locks.set(locks);
                }
            });
        });
    }

    let parts: Vec<String> = blob
        .path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let lang = detect_language(&blob.path);
    let lang_name = lang_display_name(lang);
    let blame_data = store.read().blame.clone();
    let raw_url = raw_href(&repo.full_name, &cur_ref, &blob.path, false);
    let dl_url = raw_href(&repo.full_name, &cur_ref, &blob.path, true);
    let permalink_ref = blob
        .last_commit
        .as_ref()
        .map(|c| c.sha.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cur_ref.clone());

    let open_dir = {
        let rn = repo.full_name.clone();
        let rf = cur_ref.clone();
        let c = transport.clone();
        move |dir: String| {
            let client = c.clone();
            let rname = rn.clone();
            let rref = rf.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.blob = None;
                st.blame = None;
                if let Ok(t) = st.fetch_tree(&client, &rname, Some(&rref), &dir).await {
                    st.tree = LoadState::Ready(t);
                }
                store.set(st);
            });
        }
    };

    let on_switch_ref = {
        let c = transport.clone();
        let rn = repo.full_name.clone();
        let bp = blob.path.clone();
        EventHandler::new(move |r: String| {
            let client = c.clone();
            let repo_name = rn.clone();
            let path = bp.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.active_ref = Some(r.clone());
                st.blame = None;
                if let Ok(b) = st.fetch_blob(&client, &repo_name, Some(&r), &path).await {
                    st.blob = Some(b);
                }
                store.set(st);
            });
        })
    };

    let copy_path = blob.path.clone();
    let copy_raw = blob.raw_text.clone().unwrap_or_default();
    let symbols = loaded_symbols();
    let has_symbols = !symbols.is_empty();
    let permalink =
        crate::source::permalink_path(&repo.full_name, &repo.uuid, &permalink_ref, &blob.path);
    let copy_url = permalink.clone();
    let in_source = show_blame()
        || !(md_rendered() || (has_rich_preview && rich_preview()) || (is_lfs && lfs_card_view()));
    let active_lfs_lock = is_lfs
        .then(|| {
            let norm = blob.path.trim_start_matches('/');
            lfs_locks
                .read()
                .iter()
                .find(|l| l.path.trim_start_matches('/') == norm)
                .cloned()
        })
        .flatten();

    rsx! {
        div { class: if show_tree() { "repo-tree-layout" } else { "repo-tree-layout tree-collapsed" },
            if show_tree() {
                LeftTreeSidebar {
                    repo_full: repo.full_name.clone(),
                    cur_ref: cur_ref.clone(),
                    current_path: blob.path.clone(),
                    transport: transport.clone(),
                    store,
                }
            }
            div { class: "repo-main",
                div { class: "code-toolbar repo-actionbar",
                    div { class: "code-toolbar-left",
                        button {
                            r#type: "button",
                            class: if show_tree() { "blob-icon-btn tree-switch on" } else { "blob-icon-btn tree-switch" },
                            title: if show_tree() { "Hide file tree" } else { "Show file tree" },
                            onclick: move |_| show_tree.set(!show_tree()),
                            Icon { name: "sidebar".to_owned(), size: 14 }
                        }
                        RefPicker {
                            repo: repo.clone(),
                            cur_ref: cur_ref.clone(),
                            on_select: on_switch_ref,
                            transport: transport.clone(),
                            store,
                        }
                        div { class: "file-crumbs",
                            {
                                let od = open_dir.clone();
                                rsx! {
                                    a {
                                        class: "crumb-repo",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            od(String::new());
                                        },
                                        "{repo.name}"
                                    }
                                }
                            }
                            for (idx, seg) in parts.iter().enumerate() {
                                span { class: "mute", "/" }
                                if idx == parts.len() - 1 {
                                    span { class: "crumb-cur", "{seg}" }
                                } else {
                                    {
                                        let target = parts[..=idx].join("/");
                                        let od = open_dir.clone();
                                        rsx! {
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    od(target.clone());
                                                },
                                                "{seg}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        button {
                            r#type: "button",
                            class: "blob-icon-btn",
                            title: "Copy path",
                            onclick: move |_| {
                                copy_with_feedback(&copy_path, on_flash, "Path copied");
                            },
                            Icon { name: "copy".to_owned(), size: 13 }
                        }
                    }
                    div { class: "code-toolbar-right",
                        GoToFileBox {
                            repo_full: repo.full_name.clone(),
                            cur_ref: cur_ref.clone(),
                            transport: transport.clone(),
                            store,
                        }
                    }
                }

                if let Some(lc) = &blob.last_commit {
                    {
                        let sha_open = lc.sha.clone();
                        let sha_open2 = lc.sha.clone();
                        let rn1 = repo.full_name.clone();
                        let rn2 = repo.full_name.clone();
                        let c1 = transport.clone();
                        let c2 = transport.clone();
                        let short7: String = lc.sha.chars().take(7).collect();
                        rsx! {
                            div { class: "blob-commit-bar",
                                div { class: "commit-summary",
                                    {mini_avatar(&lc.author)}
                                    span { class: "row-link", "{lc.author}" }
                                    a {
                                        class: "commit-sha",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let client = c1.clone();
                                            let rname = rn1.clone();
                                            let s = sha_open.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                    st.active_commit = Some(detail);
                                                    st.active_tab = RepoTab::Commits;
                                                    st.blob = None;
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "{short7}"
                                    }
                                    a {
                                        class: "commit-msg",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let client = c2.clone();
                                            let rname = rn2.clone();
                                            let s = sha_open2.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                    st.active_commit = Some(detail);
                                                    st.active_tab = RepoTab::Commits;
                                                    st.blob = None;
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "{lc.message}"
                                    }
                                }
                                span { class: "file-age", title: "{fmt_when(&lc.date)}", "{rel_time(&lc.date)}" }
                            }
                        }
                    }
                }

                // Inline edit form if toggled
                if signed_in && show_edit() {
                    div { class: "gbox addfile-drawer",
                        div { class: "gbox-head",
                            span { "Edit {blob.path}" }
                            button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_edit.set(false),
                                Icon { name: "x".to_owned(), size: 14 }
                            }
                        }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "commit message" }
                                    input { value: "{edit_msg}", oninput: move |e| edit_msg.set(e.value()) }
                                }
                                textarea { rows: 14, value: "{edit_content}", oninput: move |e| edit_content.set(e.value()) }
                                div { class: "actions",
                                    {
                                        let rn = repo.full_name.clone();
                                        let br = cur_ref.clone();
                                        let bp = blob.path.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = SaveFileReq {
                                                        branch: br.clone(),
                                                        path: bp.clone(),
                                                        content: edit_content(),
                                                        message: edit_msg().trim().to_owned(),
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.save_file(&client, &rname, req).await {
                                                            Ok(r) => {
                                                                show_edit.set(false);
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Commit changes"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "code-wrap",
                    div { class: "code-head",
                        span { class: "inline-actions", style: "gap:8px",
                            span { "{lines_n} lines" }
                            span { class: "mute", "|" }
                            span { "{format_bytes(blob.size)}" }
                            span { class: "mute", "|" }
                            span { "{lang_name}" }
                        }
                        div { class: "inline-actions", style: "gap:6px",
                            if is_lfs {
                                div { class: "blob-btn-group", role: "group",
                                    button {
                                        r#type: "button",
                                        class: if lfs_card_view() && !show_blame() { "on" } else { "" },
                                        title: "Display Git LFS card",
                                        onclick: move |_| {
                                            selected_range.set(None);
                                            lfs_card_view.set(true);
                                            show_blame.set(false);
                                        },
                                        "LFS"
                                    }
                                    button {
                                        r#type: "button",
                                        class: if !lfs_card_view() && !show_blame() { "on" } else { "" },
                                        title: "View raw pointer text",
                                        onclick: move |_| {
                                            lfs_card_view.set(false);
                                            show_blame.set(false);
                                        },
                                        "Pointer"
                                    }
                                }
                            } else if is_md {
                                div { class: "blob-btn-group", role: "group",
                                    button {
                                        r#type: "button",
                                        class: if !md_rendered() && !show_blame() { "on" } else { "" },
                                        title: "View source",
                                        onclick: move |_| {
                                            md_rendered.set(false);
                                            show_blame.set(false);
                                        },
                                        Icon { name: "code".to_owned(), size: 14 }
                                    }
                                    button {
                                        r#type: "button",
                                        class: if md_rendered() && !show_blame() { "on" } else { "" },
                                        title: "Display rendered file",
                                        onclick: move |_| {
                                            selected_range.set(None);
                                            md_rendered.set(true);
                                            show_blame.set(false);
                                        },
                                        Icon { name: "file-text".to_owned(), size: 14 }
                                    }
                                }
                            } else if has_rich_preview {
                                div { class: "blob-btn-group", role: "group",
                                    button {
                                        r#type: "button",
                                        class: if !rich_preview() && !show_blame() { "on" } else { "" },
                                        title: "View raw source",
                                        onclick: move |_| {
                                            rich_preview.set(false);
                                            show_blame.set(false);
                                        },
                                        "Code"
                                    }
                                    button {
                                        r#type: "button",
                                        class: if rich_preview() && !show_blame() { "on" } else { "" },
                                        title: "Rich preview",
                                        onclick: move |_| {
                                            selected_range.set(None);
                                            rich_preview.set(true);
                                            show_blame.set(false);
                                        },
                                        "Preview"
                                    }
                                }
                            }
                            if in_source && has_symbols && !show_blame() {
                                button {
                                    r#type: "button",
                                    class: if show_outline() { "blob-icon-btn on" } else { "blob-icon-btn" },
                                    title: "Toggle symbol outline",
                                    onclick: move |_| show_outline.set(!show_outline()),
                                    Icon { name: "list".to_owned(), size: 14 }
                                }
                            }
                            div { class: "blob-btn-group", role: "group",
                                a {
                                    href: "{raw_url}",
                                    target: "_blank",
                                    rel: "noopener",
                                    "Raw"
                                }
                                button {
                                    r#type: "button", "data-reader": "y",
                                    title: "Copy link to file or selected lines (Y)",
                                    onclick: move |_| reader::copy_link(&copy_url, if in_source { selected_range() } else { None }, on_flash),
                                    "Permalink"
                                }
                                {
                                    let rn = repo.full_name.clone();
                                    let rf = cur_ref.clone();
                                    let bp = blob.path.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if show_blame() { "on" } else { "" },
                                            onclick: move |_| {
                                                let next = !show_blame();
                                                show_blame.set(next);
                                                if next {
                                                    md_rendered.set(false);
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let rref = rf.clone();
                                                    let path = bp.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        if let Ok(lines) = st.fetch_blame(&client, &rname, Some(&rref), &path).await {
                                                            st.blame = Some(lines);
                                                        }
                                                        store.set(st);
                                                    });
                                                }
                                            },
                                            if show_blame() { "Normal" } else { "Blame" }
                                        }
                                    }
                                }
                                {
                                    let c = transport.clone();
                                    let bp = blob.path.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let path = bp.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.active_tab = RepoTab::Commits;
                                                    st.commits_path_filter = Some(path);
                                                    st.blob = None;
                                                    st.load_active_tab(&client).await;
                                                    store.set(st);
                                                });
                                            },
                                            "History"
                                        }
                                    }
                                }
                            }
                            a {
                                class: "blob-icon-btn",
                                href: "{dl_url}",
                                title: "Download file",
                                Icon { name: "download".to_owned(), size: 14 }
                            }
                            button {
                                r#type: "button",
                                class: "blob-icon-btn",
                                title: "Copy file contents",
                                onclick: move |_| {
                                    copy_with_feedback(&copy_raw, on_flash, "Copied file contents");
                                },
                                Icon { name: "copy".to_owned(), size: 14 }
                            }
                            super::workspace::insights::FileTools{repo:repo.full_name.clone(),revision:cur_ref.clone(),path:blob.path.clone(),selection:selected_range,permalink_ref:permalink_ref.clone()}
                            if signed_in && !blob.is_binary {
                                {
                                    let edit_raw = blob.raw_text.clone().unwrap_or_default();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "blob-icon-btn",
                                            title: "Edit file",
                                            onclick: move |_| {
                                                edit_content.set(edit_raw.clone());
                                                show_edit.set(!show_edit());
                                            },
                                            Icon { name: "edit".to_owned(), size: 14 }
                                        }
                                    }
                                }
                                {
                                    let rn = repo.full_name.clone();
                                    let br = cur_ref.clone();
                                    let bp = blob.path.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        ConfirmButton {
                                            label: "Delete".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let req = DeleteFileReq {
                                                    branch: br.clone(),
                                                    path: bp.clone(),
                                                };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_file(&client, &rname, req).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if in_source && !blob.is_binary && let Some(text) = &blob.raw_text {
                        SourceTools { text: text.clone(), lang: lang.to_owned(), link: permalink, selection: selected_range, on_flash }
                    }
                    if blob.is_binary {
                        if lower_path.ends_with(".gif")
                            || lower_path.ends_with(".webp")
                            || lower_path.ends_with(".png")
                            || lower_path.ends_with(".apng")
                            || lower_path.ends_with(".jpg")
                            || lower_path.ends_with(".jpeg")
                            || lower_path.ends_with(".avif")
                        {
                            div { class: "gbox-body",
                                div { class: "svg-preview-box",
                                    img { src: "{raw_url}", alt: "{blob.path}", style: "max-width:100%;max-height:560px" }
                                }
                            }
                        } else if lower_path.ends_with(".mp4")
                            || lower_path.ends_with(".m4v")
                            || lower_path.ends_with(".webm")
                            || lower_path.ends_with(".ogv")
                            || lower_path.ends_with(".mov")
                        {
                            div { class: "gbox-body",
                                div { class: "svg-preview-box",
                                    video {
                                        class: "md-video",
                                        src: "{raw_url}",
                                        controls: true,
                                        autoplay: true,
                                        r#loop: true,
                                        muted: true,
                                        playsinline: true,
                                    }
                                }
                            }
                        } else {
                            div { class: "gbox-body empty", "Binary file ({format_bytes(blob.size)})." }
                        }
                    } else if let Some(ptr) = lfs_ptr.as_ref().filter(|_| lfs_card_view() && !show_blame()) {
                        {
                            let short_oid: String = ptr.oid.chars().take(12).collect();
                            let full_oid = ptr.oid.clone();
                            let file_name = blob.path.rsplit('/').next().unwrap_or(&blob.path);
                            let lfs_dl_url = format!(
                                "/bff/v1/veco/repo/{}/lfs/download?oid={}&size={}&name={}",
                                encode_repo_id(&repo.full_name),
                                encode_segment(&ptr.oid),
                                ptr.size,
                                encode_segment(file_name),
                            );
                            rsx! {
                                div { class: "gbox-body",
                                    div { class: "lfs-card",
                                        div { class: "lfs-card-head",
                                            div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                                Badge { label: "Stored with Git LFS".to_owned(), tone: StatusTone::Ok }
                                                if let Some(lock) = &active_lfs_lock {
                                                    span {
                                                        class: "lfs-lock-badge",
                                                        title: if lock.locked_at.is_empty() {
                                                            format!("Locked by @{}", lock.owner)
                                                        } else {
                                                            format!("Locked by @{} ({})", lock.owner, fmt_when(&lock.locked_at))
                                                        },
                                                        Icon { name: "lock".to_owned(), size: 12 }
                                                        span { "Locked by @{lock.owner}" }
                                                    }
                                                }
                                            }
                                            span { class: "lfs-size", "{format_bytes(ptr.size)}" }
                                        }
                                        dl { class: "kv lfs-kv",
                                            dt { "SHA-256" }
                                            dd {
                                                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                    code { title: "{full_oid}", "{short_oid}…" }
                                                    CopyButton { text: full_oid.clone(), title: "Copy full SHA-256 OID".to_owned() }
                                                }
                                            }
                                            dt { "Size" }
                                            dd { "{format_bytes(ptr.size)} ({ptr.size} bytes)" }
                                            if let Some(lock) = &active_lfs_lock {
                                                dt { "Lock owner" }
                                                dd {
                                                    span { "@{lock.owner}" }
                                                    if !lock.locked_at.is_empty() {
                                                        span { class: "mute", " · {rel_time(&lock.locked_at)}" }
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "inline-actions", style: "gap:8px;margin-top:var(--s3)",
                                            a {
                                                class: "gbtn sm primary",
                                                href: "{lfs_dl_url}",
                                                Icon { name: "download".to_owned(), size: 13 }
                                                span { "Download" }
                                            }
                                            a {
                                                class: "gbtn sm",
                                                href: "{raw_url}",
                                                target: "_blank",
                                                rel: "noopener",
                                                "View raw pointer"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if md_rendered() && !show_blame() && let Some(md) = &blob.markdown_html {
                        div { class: "readme-body prose", onmounted: move |_| halo_plugin::kit::document_mounted(), dangerous_inner_html: "{md}" }
                    } else if has_rich_preview && rich_preview() && !show_blame() {
                        if is_svg {
                            div { class: "gbox-body",
                                div { class: "inline-actions", style: "margin-bottom:8px;gap:8px",
                                    span { class: "mute", "SVG Preview" }
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        onclick: move |_| svg_checker.set(!svg_checker()),
                                        if svg_checker() { "Plain background" } else { "Checkerboard" }
                                    }
                                }
                                div { class: if svg_checker() { "svg-preview-box svg-preview-checker" } else { "svg-preview-box" },
                                    img { src: "{raw_url}", alt: "{blob.path}", style: "max-width:100%;max-height:480px" }
                                }
                            }
                        } else if is_csv && let Some(raw) = &blob.raw_text {
                            {
                                let delim = if lower_path.ends_with(".tsv") { '\t' } else { ',' };
                                let rows = parse_delimited_rows(raw, delim);
                                rsx! {
                                    div { class: "code-scroll",
                                        table { class: "csv-preview-table",
                                            if let Some(head) = rows.first() {
                                                thead {
                                                    tr {
                                                        for cell in head {
                                                            th { "{cell}" }
                                                        }
                                                    }
                                                }
                                            }
                                            tbody {
                                                for row in rows.iter().skip(1) {
                                                    tr {
                                                        for cell in row {
                                                            td { "{cell}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else if is_json && let Some(raw) = &blob.raw_text {
                            {
                                let pretty = serde_json::from_str::<serde_json::Value>(raw)
                                    .ok()
                                    .and_then(|v| serde_json::to_string_pretty(&v).ok())
                                    .unwrap_or_else(|| raw.clone());
                                rsx! {
                                    div { class: "code-scroll",
                                        pre { style: "margin:0;padding:12px 16px;font-size:12px;overflow:auto", "{pretty}" }
                                    }
                                }
                            }
                        }
                    } else if show_blame() {
                        if let Some(blines) = blame_data {
                            div { class: "code-scroll",
                                table { class: "code-table is-blame", onmounted: move |_| {
                                    if let Some((ln,_)) = selected_range() { reader::reveal(ln); }
                                },
                                    tbody {
                                        for (idx, bl) in blines.iter().enumerate() {
                                            {
                                                let prev_sha = idx.checked_sub(1).and_then(|i| blines.get(i)).map(|x| x.sha.as_str());
                                                let start = Some(bl.sha.as_str()) != prev_sha;
                                                let ln = bl.line_no as usize;
                                                let is_sel = selected_range().is_some_and(|(a, b)| {
                                                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                                    ln >= lo && ln <= hi
                                                });
                                                let tr_cls = match (idx > 0 && start, is_sel) {
                                                    (true, true) => "blame-sep line-selected",
                                                    (true, false) => "blame-sep",
                                                    (false, true) => "line-selected",
                                                    (false, false) => "",
                                                };
                                                let age_cls = format!("blame-age-{}", blame_age_bucket(&bl.date));
                                                let hl = highlight_line(&bl.content, lang);
                                                let sha_open = bl.sha.clone();
                                                let parent_ref = format!("{}~1", bl.sha);
                                                let rn = repo.full_name.clone();
                                                let rn_p = repo.full_name.clone();
                                                let bp_p = blob.path.clone();
                                                let cl = transport.clone();
                                                let cl_p = transport.clone();
                                                let short7: String = bl.sha.chars().take(7).collect();
                                                rsx! {
                                                    tr { id: "L{ln}", class: "{tr_cls}",
                                                        if start {
                                                            td { class: "blame-meta {age_cls}",
                                                                a {
                                                                    href: "#",
                                                                    class: "commit-sha",
                                                                    onclick: move |e| {
                                                                        e.prevent_default();
                                                                        let client = cl.clone();
                                                                        let rname = rn.clone();
                                                                        let s = sha_open.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                                st.active_commit = Some(detail);
                                                                                st.active_tab = RepoTab::Commits;
                                                                                st.blob = None;
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "{short7}"
                                                                }
                                                                " "
                                                                button {
                                                                    r#type: "button",
                                                                    class: "blame-parent-btn",
                                                                    title: "Blame prior to this commit ({parent_ref})",
                                                                    onclick: move |_| {
                                                                        let client = cl_p.clone();
                                                                        let rname = rn_p.clone();
                                                                        let pref = parent_ref.clone();
                                                                        let path = bp_p.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            if let Ok(lines) = st.fetch_blame(&client, &rname, Some(&pref), &path).await {
                                                                                st.blame = Some(lines);
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "↖"
                                                                }
                                                                " "
                                                                span { class: "blame-author", "{bl.author}" }
                                                                " · {rel_time(&bl.date)}"
                                                            }
                                                        } else {
                                                            td { class: "blame-meta blame-cont {age_cls}" }
                                                        }
                                                        td { class: "ln",
                                                            a {
                                                                href: "#L{ln}",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    if e.modifiers().shift()
                                                                        && let Some((anchor, _)) = selected_range()
                                                                    {
                                                                        selected_range.set(Some((anchor, ln)));
                                                                    } else {
                                                                        selected_range.set(Some((ln, ln)));
                                                                    }
                                                                },
                                                                "{ln}"
                                                            }
                                                        }
                                                        td { class: "src", dangerous_inner_html: "{hl}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            div { class: "gbox-body empty", "Loading blame…" }
                        }
                    } else if let Some(raw) = &blob.raw_text {
                        div { class: if show_outline() && has_symbols { "blob-workspace has-outline" } else { "blob-workspace" },
                            div { class: "code-scroll",
                                table { class: "code-table", onmounted: move |_| {
                                    if let Some((ln,_)) = selected_range() { reader::reveal(ln); }
                                },
                                    tbody {
                                        for (idx, line) in raw.lines().enumerate() {
                                            {
                                                let ln = idx + 1;
                                                let hl = highlight_line(line, lang);
                                                let is_sel = selected_range().is_some_and(|(a, b)| {
                                                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                                    ln >= lo && ln <= hi
                                                });
                                                let tr_cls = if is_sel { "line-selected" } else { "" };
                                                rsx! {
                                                    tr { id: "L{ln}", class: "{tr_cls}",
                                                        td { class: "ln",
                                                            a {
                                                                href: "#L{ln}",
                                                                title: "Click to select line, Shift+Click to select range",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    if e.modifiers().shift()
                                                                        && let Some((anchor, _)) = selected_range()
                                                                    {
                                                                        selected_range.set(Some((anchor, ln)));
                                                                    } else {
                                                                        selected_range.set(Some((ln, ln)));
                                                                    }
                                                                },
                                                                "{ln}"
                                                            }
                                                        }
                                                        td { class: "src", dangerous_inner_html: "{hl}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if show_outline() && has_symbols {
                                SymbolOutline { symbols, selection: selected_range, count: lines_n }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Commits List & Commit Detail (Unified + Split diff)
// ---------------------------------------------------------------------------

#[component]
fn CommitsListView(
    repo: GitRepoSummary,
    cur_ref: String,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut scope_all = use_signal(|| false);
    let mut all_branch_commits = use_signal(Vec::<GitCommitItem>::new);

    let current = store.read().clone();
    let commits_all = if scope_all() && !all_branch_commits().is_empty() {
        all_branch_commits()
    } else {
        current.commits.data().cloned().unwrap_or_default()
    };
    let q_low = query().trim().to_ascii_lowercase();
    let shown: Vec<GitCommitItem> = commits_all
        .into_iter()
        .filter(|c| {
            q_low.is_empty()
                || c.message.to_ascii_lowercase().contains(&q_low)
                || c.author.to_ascii_lowercase().contains(&q_low)
                || c.sha.to_ascii_lowercase().contains(&q_low)
                || c.change_id
                    .as_deref()
                    .is_some_and(|cid| cid.to_ascii_lowercase().contains(&q_low))
        })
        .collect();

    let on_switch_ref = {
        let c = transport.clone();
        EventHandler::new(move |r: String| {
            scope_all.set(false);
            let client = c.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.switch_ref(&client, r).await;
                store.set(st);
            });
        })
    };

    let load_all_branches = {
        let c = transport.clone();
        let rn = repo.full_name.clone();
        let branches = repo.branches.clone();
        move |_| {
            scope_all.set(true);
            let client = c.clone();
            let repo_name = rn.clone();
            let brs = branches.clone();
            spawn(async move {
                let st = store.read().clone();
                let mut merged: Vec<GitCommitItem> = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for b in brs.into_iter().take(12) {
                    if let Ok(list) = st.fetch_commits_for_ref(&client, &repo_name, &b).await {
                        for mut item in list {
                            if seen.insert(item.sha.clone()) {
                                if item.branch.is_empty() {
                                    item.branch = b.clone();
                                }
                                merged.push(item);
                            }
                        }
                    }
                }
                merged.sort_by(|a, b| b.date.cmp(&a.date));
                all_branch_commits.set(merged);
            });
        }
    };

    rsx! {
        div { class: "repo-main",
            RepoStatsBar { repo: repo.clone(), active: "commits".to_owned(), transport: transport.clone(), store }

            div { class: "code-toolbar repo-actionbar",
                div { class: "code-toolbar-left",
                    RefPicker {
                        repo: repo.clone(),
                        cur_ref: cur_ref.clone(),
                        on_select: on_switch_ref,
                        transport: transport.clone(),
                        store,
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "gbtn sm",
                                onclick: move |_| {
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        st.active_tab = RepoTab::Compare;
                                        st.load_active_tab(&client).await;
                                        store.set(st);
                                    });
                                },
                                Icon { name: "branch".to_owned(), size: 14 }
                                span { "Compare" }
                            }
                        }
                    }
                }
                div { class: "code-toolbar-right",
                    div { class: "seg",
                        button {
                            r#type: "button",
                            class: if !scope_all() { "on" } else { "" },
                            onclick: move |_| scope_all.set(false),
                            "This Branch"
                        }
                        button {
                            r#type: "button",
                            class: if scope_all() { "on" } else { "" },
                            onclick: load_all_branches,
                            "All Branches"
                        }
                    }
                }
            }

            div { class: "gbox",
                div { class: "gbox-head",
                    span { class: "inline-actions", style: "gap:8px",
                        span { "{shown.len()} Commits" }
                        if let Some(fp) = &current.commits_path_filter {
                            {
                                let c = transport.clone();
                                rsx! {
                                    span { class: "fpill on",
                                        span { "path: {fp}" }
                                        button {
                                            r#type: "button",
                                            class: "blob-icon-btn",
                                            title: "Clear file path filter",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.commits_path_filter = None;
                                                    st.load_active_tab(&client).await;
                                                    store.set(st);
                                                });
                                            },
                                            Icon { name: "x".to_owned(), size: 11 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "gbox-body", style: "padding:10px 14px;border-bottom:1px solid var(--line)",
                    div { class: "toolbar", style: "margin:0",
                        div { class: "joined",
                            input {
                                r#type: "search",
                                placeholder: "Search commits, SHA, or change-id...",
                                value: "{query}",
                                oninput: move |e| query.set(e.value()),
                            }
                            button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 14 } }
                        }
                    }
                }
                if shown.is_empty() {
                    div { class: "gbox-body empty", "No commits found matching this filter." }
                } else {
                    div { class: "gbox-body flush", style: "overflow-x:auto",
                        table { class: "commits-table",
                            thead {
                                tr {
                                    th { class: "col-author", "Author" }
                                    th { class: "col-sha", "SHA1" }
                                    th { class: "col-msg", "Message" }
                                    th { class: "col-date", "Date" }
                                }
                            }
                            tbody {
                                for c in shown {
                                    {
                                        let sha1 = c.sha.clone();
                                        let sha2 = c.sha.clone();
                                        let sha_browse = c.sha.clone();
                                        let sha_copy = c.sha.clone();
                                        let rn1 = repo.full_name.clone();
                                        let rn2 = repo.full_name.clone();
                                        let cl1 = transport.clone();
                                        let cl2 = transport.clone();
                                        let cl3 = transport.clone();
                                        let sha10: String = c.sha.chars().take(10).collect();
                                        rsx! {
                                            tr {
                                                td { class: "col-author",
                                                    span { class: "inline-actions", style: "gap:7px",
                                                        {mini_avatar(&c.author)}
                                                        span { class: "row-link", "{c.author}" }
                                                    }
                                                }
                                                td { class: "col-sha",
                                                    a {
                                                        class: "commit-sha",
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let client = cl1.clone();
                                                            let rname = rn1.clone();
                                                            let s = sha1.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                    st.active_commit = Some(detail);
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "{sha10}"
                                                    }
                                                }
                                                td { class: "col-msg",
                                                    span { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                        {render_jj_badges(
                                                            c.change_id.as_deref(),
                                                            c.change_id_prefix_len,
                                                            c.is_empty,
                                                            c.has_conflict,
                                                            c.divergent,
                                                        )}
                                                        a {
                                                            class: "commit-msg-link",
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                let client = cl2.clone();
                                                                let rname = rn2.clone();
                                                                let s = sha2.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                        st.active_commit = Some(detail);
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "{c.message}"
                                                        }
                                                    }
                                                }
                                                td { class: "col-date",
                                                    span { class: "inline-actions", style: "gap:6px;justify-content:flex-end",
                                                        span { title: "{fmt_when(&c.date)}", "{rel_time(&c.date)}" }
                                                        button {
                                                            r#type: "button",
                                                            class: "blob-icon-btn",
                                                            title: "Copy SHA",
                                                            onclick: move |_| {
                                                                copy_with_feedback(&sha_copy, on_flash, "SHA copied");
                                                            },
                                                            Icon { name: "copy".to_owned(), size: 13 }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "blob-icon-btn",
                                                            title: "Browse repository at this commit",
                                                            onclick: move |_| {
                                                                let client = cl3.clone();
                                                                let s = sha_browse.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    st.active_tab = RepoTab::Code;
                                                                    st.switch_ref(&client, s).await;
                                                                    store.set(st);
                                                                });
                                                            },
                                                            Icon { name: "code".to_owned(), size: 13 }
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
                    if !scope_all() && current.commits_has_more {
                        {
                            let rn = repo.full_name.clone();
                            let c = transport.clone();
                            rsx! {
                                div { class: "gbox-row", style: "justify-content:center",
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                if let Err(e) = st.load_more_commits(&client, &rname).await {
                                                    on_flash.call(Flash::error(e.message));
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Load more commits"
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

fn split_patch_sections(diff: &str) -> Vec<(String, String, u32, u32)> {
    let mut out = Vec::new();
    let mut cur_path = String::new();
    let mut cur_lines = Vec::new();
    let mut adds = 0u32;
    let mut dels = 0u32;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            if !cur_lines.is_empty() {
                out.push((cur_path.clone(), cur_lines.join("\n"), adds, dels));
                cur_lines.clear();
                adds = 0;
                dels = 0;
            }
            cur_path = line.split(" b/").nth(1).unwrap_or("diff").trim().to_owned();
        } else if cur_path.is_empty()
            && let Some(p) = line.strip_prefix("+++ b/")
        {
            cur_path = p.trim().to_owned();
        }
        if line.starts_with('+') && !line.starts_with("+++") {
            adds += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            dels += 1;
        }
        cur_lines.push(line);
    }
    if !cur_lines.is_empty() {
        out.push((cur_path, cur_lines.join("\n"), adds, dels));
    }
    out
}

#[component]
fn CommitDetailView(
    repo: GitRepoSummary,
    cur_ref: String,
    commit: GitCommitItem,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_evolog = use_signal(|| false);
    let mut commit_op_mode = use_signal(|| None::<&'static str>);
    let default_target_branch = if repo.branches.contains(&cur_ref) {
        cur_ref.clone()
    } else if !repo.default_branch.is_empty() {
        repo.default_branch.clone()
    } else {
        repo.branches
            .first()
            .cloned()
            .unwrap_or_else(|| "main".to_owned())
    };
    let mut op_branch = use_signal(move || default_target_branch);
    let mut op_message = use_signal(String::new);
    let mut op_busy = use_signal(|| false);
    let mut op_result = use_signal(|| None::<(&'static str, CommitOpResult)>);
    let sections = if commit.files.is_empty() {
        split_patch_sections(commit.diff.as_deref().unwrap_or_default())
            .into_iter()
            .map(
                |(path, patch, additions, deletions)| crate::protocol::PatchFileDiff {
                    path,
                    patch,
                    additions,
                    deletions,
                    ..Default::default()
                },
            )
            .collect()
    } else {
        commit.files.clone()
    };
    let file_count = sections.len().max(commit.files_changed as usize);
    let total_adds: u32 = if commit.additions > 0 {
        commit.additions
    } else {
        sections.iter().map(|f| f.additions).sum()
    };
    let total_dels: u32 = if commit.deletions > 0 {
        commit.deletions
    } else {
        sections.iter().map(|f| f.deletions).sum()
    };
    let total_ch = (total_adds + total_dels).max(1);
    let add_pct = ((total_adds as f64 / total_ch as f64) * 100.0).round() as u32;
    let sha_copy = commit.sha.clone();
    let sha_browse = commit.sha.clone();
    let sha_ci = commit.sha.clone();
    let sha10: String = commit.sha.chars().take(10).collect();

    let sig_badge = format_signature_badge(commit.signature.as_ref(), commit.verified, true)
        .unwrap_or_else(|| {
            (
                "Unsigned".to_owned(),
                StatusTone::None,
                "Commit has no verified GPG/SSH signature".to_owned(),
            )
        });

    rsx! {
        div { class: "gbox", style: "margin-bottom:var(--s3)",
            div { class: "gbox-head",
                span { style: "font-size:15px;font-weight:600", "{commit.message}" }
                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                    button {
                        r#type: "button",
                        class: if show_evolog() { "gbtn sm primary" } else { "gbtn sm" },
                        onclick: move |_| show_evolog.set(!show_evolog()),
                        Icon { name: "history".to_owned(), size: 13 }
                        span { "Evolog" }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: if commit_op_mode() == Some("cherry-pick") { "gbtn sm primary" } else { "gbtn sm" },
                            onclick: move |_| {
                                op_message.set(String::new());
                                if commit_op_mode() == Some("cherry-pick") {
                                    commit_op_mode.set(None);
                                } else {
                                    commit_op_mode.set(Some("cherry-pick"));
                                }
                            },
                            Icon { name: "branch".to_owned(), size: 13 }
                            span { "Cherry-pick" }
                        }
                        button {
                            r#type: "button",
                            class: if commit_op_mode() == Some("revert") { "gbtn sm primary" } else { "gbtn sm" },
                            onclick: move |_| {
                                op_message.set(String::new());
                                if commit_op_mode() == Some("revert") {
                                    commit_op_mode.set(None);
                                } else {
                                    commit_op_mode.set(Some("revert"));
                                }
                            },
                            Icon { name: "refresh".to_owned(), size: 13 }
                            span { "Revert" }
                        }
                        {
                            let c = transport.clone();
                            let rn = repo.full_name.clone();
                            let rf = cur_ref.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm",
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let rname = rn.clone();
                                        let req = TriggerCiReq {
                                            git_ref: Some(rf.clone()),
                                            commit: Some(sha_ci.clone()),
                                        };
                                        spawn(async move {
                                            let st = store.read().clone();
                                            match st.trigger_ci(&client, &rname, req).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    },
                                    Icon { name: "play".to_owned(), size: 13 }
                                    span { "Trigger CI" }
                                }
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "gbtn sm",
                        onclick: move |_| store.write().active_commit = None,
                        "← All Commits"
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "gbtn sm",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let s = sha_browse.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        st.active_tab = RepoTab::Code;
                                        st.active_commit = None;
                                        st.switch_ref(&client, s).await;
                                        store.set(st);
                                    });
                                },
                                "Browse Source"
                            }
                        }
                    }
                }
            }
            div { class: "gbox-row",
                span { class: "inline-actions", style: "gap:7px;flex-wrap:wrap",
                    {mini_avatar(&commit.author)}
                    span { class: "row-link", "{commit.author}" }
                    span { class: "mute", "committed {rel_time(&commit.date)}" }
                    span { title: "{sig_badge.2}",
                        Badge { label: sig_badge.0, tone: sig_badge.1 }
                    }
                    {render_jj_badges(
                        commit.change_id.as_deref(),
                        commit.change_id_prefix_len,
                        commit.is_empty,
                        commit.has_conflict,
                        commit.divergent,
                    )}
                }
                span { class: "inline-actions", style: "gap:6px",
                    span { class: "mute", "commit" }
                    span { class: "commit-sha", "{sha10}" }
                    button {
                        r#type: "button",
                        class: "blob-icon-btn",
                        title: "Copy full SHA",
                        onclick: move |_| {
                            copy_with_feedback(&sha_copy, on_flash, "SHA copied");
                        },
                        Icon { name: "copy".to_owned(), size: 13 }
                    }
                }
            }
            div { class: "gbox-row",
                span { style: "font-size:var(--site-font-small)",
                    b { if file_count == 1 { "1 file changed" } else { "{file_count} files changed" } }
                }
                span { class: "inline-actions", style: "gap:8px;font-size:var(--site-font-small)",
                    span { class: "diff-stat-add", "+{total_adds}" }
                    span { class: "diff-stat-del", "-{total_dels}" }
                    span { class: "diffstat-bar",
                        i { class: "add", style: "width:{add_pct}%" }
                        i { class: "del", style: "width:{100 - add_pct}%" }
                    }
                }
            }
        }

        if signed_in && let Some(mode) = commit_op_mode() {
            div { class: "gbox", style: "margin-bottom:var(--s3)",
                div { class: "gbox-head",
                    span {
                        if mode == "cherry-pick" {
                            "Cherry-pick commit {sha10}"
                        } else {
                            "Revert commit {sha10}"
                        }
                    }
                    button {
                        r#type: "button",
                        class: "blob-icon-btn",
                        onclick: move |_| commit_op_mode.set(None),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "target branch" }
                            if repo.branches.is_empty() {
                                input {
                                    placeholder: "main",
                                    value: "{op_branch}",
                                    oninput: move |e| op_branch.set(e.value()),
                                }
                            } else {
                                select {
                                    value: "{op_branch}",
                                    onchange: move |e| op_branch.set(e.value()),
                                    for b in &repo.branches {
                                        option { value: "{b}", "{b}" }
                                    }
                                }
                            }
                            label { "commit message (optional)" }
                            input {
                                placeholder: if mode == "cherry-pick" {
                                    "Leave empty to keep original commit message…"
                                } else {
                                    "Leave empty for default revert message…"
                                },
                                value: "{op_message}",
                                oninput: move |e| op_message.set(e.value()),
                            }
                        }
                        div { class: "actions",
                            {
                                let c = transport.clone();
                                let rn = repo.full_name.clone();
                                let sha_op = commit.sha.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        disabled: op_busy(),
                                        onclick: move |_| {
                                            let target = op_branch().trim().to_owned();
                                            if target.is_empty() {
                                                on_flash.call(Flash::error("Target branch is required"));
                                                return;
                                            }
                                            let msg = op_message().trim().to_owned();
                                            let req = CommitOpReq {
                                                rev: sha_op.clone(),
                                                target_branch: target,
                                                message: (!msg.is_empty()).then_some(msg),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            op_busy.set(true);
                                            spawn(async move {
                                                let res = if mode == "cherry-pick" {
                                                    VecoStore::post_commit_cherry_pick(&client, &rname, &req).await
                                                } else {
                                                    VecoStore::post_commit_revert(&client, &rname, &req).await
                                                };
                                                match res {
                                                    Ok(done) => {
                                                        let mut tmp = store.peek().clone();
                                                        tmp.reload_active_summary(&client).await;
                                                        tmp.load_active_tab(&client).await;
                                                        {
                                                            let mut live = store.write();
                                                            if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                                if let Some(summary) = tmp.active_repo {
                                                                    live.active_repo = Some(summary);
                                                                }
                                                                live.commits = tmp.commits;
                                                            }
                                                        }
                                                        let short: String = done.commit_oid.chars().take(10).collect();
                                                        let verb = if mode == "cherry-pick" { "Cherry-picked" } else { "Reverted" };
                                                        on_flash.call(Flash::success(format!(
                                                            "{verb} onto {} ({short})",
                                                            done.branch
                                                        )));
                                                        op_result.set(Some((mode, done)));
                                                        op_message.set(String::new());
                                                        commit_op_mode.set(None);
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                op_busy.set(false);
                                            });
                                        },
                                        if op_busy() {
                                            "Applying…"
                                        } else if mode == "cherry-pick" {
                                            "Apply cherry-pick"
                                        } else {
                                            "Create revert commit"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "ghost",
                                        onclick: move |_| commit_op_mode.set(None),
                                        "Cancel"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some((op_kind, created)) = op_result() {
            {
                let short_new: String = created.commit_oid.chars().take(10).collect();
                let new_oid = created.commit_oid.clone();
                let rn = repo.full_name.clone();
                let c = transport.clone();
                rsx! {
                    div { class: "commit-op-result",
                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                            Badge {
                                label: if op_kind == "cherry-pick" { "Cherry-picked".to_owned() } else { "Reverted".to_owned() },
                                tone: StatusTone::Ok,
                            }
                            span {
                                "Created commit "
                                a {
                                    class: "commit-sha",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        let client = c.clone();
                                        let rname = rn.clone();
                                        let sha = new_oid.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.fetch_commit_detail(&client, &rname, &sha).await {
                                                Ok(detail) => st.active_commit = Some(detail),
                                                Err(err) => on_flash.call(Flash::error(err.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "{short_new}"
                                }
                                " on "
                                code { "{created.branch}" }
                            }
                            {render_jj_badges(created.change_id.as_deref(), None, false, false, false)}
                        }
                        button {
                            r#type: "button",
                            class: "blob-icon-btn",
                            title: "Dismiss",
                            onclick: move |_| op_result.set(None),
                            Icon { name: "x".to_owned(), size: 13 }
                        }
                    }
                }
            }
        }

        if show_evolog() {
            visuals::EvologPanel {
                key: "{repo.full_name}:{commit.sha}",
                repo: repo.full_name.clone(),
                change_id: commit.change_id.clone(),
                rev: Some(commit.sha.clone()),
                transport: transport.clone(),
                store,
                on_close: move |_| show_evolog.set(false),
            }
        }
        if !commit.jj_conflicts.is_empty() {
            visuals::JjConflictsCards {
                key: "{repo.full_name}:{commit.sha}:conflicts",
                conflicts: commit.jj_conflicts.clone(),
            }
        }
        super::workspace::insights::Trace{repo:repo.full_name.clone(),sha:commit.sha.clone()}
        if sections.is_empty() {
            div {class:"gbox", div {class:"gbox-body empty","No diff content available."}}
        } else {
            DiffReview { key:"{repo.full_name}:{commit.sha}", repo: repo.full_name.clone(), revision: commit.sha.clone(), files: sections, remember:true, on_flash }
        }
    }
}

// ---------------------------------------------------------------------------
// Branches, Tags, Compare, Repo Search, Activity Pulse
// ---------------------------------------------------------------------------

#[component]
fn BranchesView(
    repo: GitRepoSummary,
    cur_ref: String,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut new_name = use_signal(String::new);
    let mut new_from = use_signal(|| repo.default_branch.clone());
    let mut show_create = use_signal(|| false);

    let default_b = if repo.default_branch.is_empty() {
        "main".to_owned()
    } else {
        repo.default_branch.clone()
    };
    let branch_infos: Vec<BranchInfo> =
        store
            .read()
            .branches_info
            .data()
            .cloned()
            .unwrap_or_else(|| {
                repo.branches
                    .iter()
                    .map(|b| BranchInfo {
                        name: b.clone(),
                        is_default: b == &default_b,
                        ahead: 0,
                        behind: 0,
                        last_commit: None,
                    })
                    .collect()
            });
    let default_info = branch_infos
        .iter()
        .find(|b| b.name == default_b || b.is_default)
        .cloned();
    let q_low = query().trim().to_ascii_lowercase();
    let others: Vec<BranchInfo> = branch_infos
        .into_iter()
        .filter(|b| {
            b.name != default_b
                && (q_low.is_empty() || b.name.to_ascii_lowercase().contains(&q_low))
        })
        .collect();
    let max_div = others
        .iter()
        .flat_map(|b| [b.ahead, b.behind])
        .max()
        .unwrap_or(1)
        .max(1);

    rsx! {
        div { class: "repo-main",
            RepoStatsBar { repo: repo.clone(), active: "branches".to_owned(), transport: transport.clone(), store }

            div { class: "gbox",
                div { class: "gbox-head", span { "Default Branch" } }
                div { class: "gbox-row",
                    div { style: "display:grid;gap:4px",
                        div { class: "inline-actions", style: "gap:6px",
                            {
                                let b = default_b.clone();
                                let c = transport.clone();
                                rsx! {
                                    a {
                                        class: "branch-name-link",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let client = c.clone();
                                            let br = b.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                st.active_tab = RepoTab::Code;
                                                st.switch_ref(&client, br).await;
                                                store.set(st);
                                            });
                                        },
                                        "{default_b}"
                                    }
                                }
                            }
                            Badge { label: "default".to_owned(), tone: StatusTone::Ok }
                            {
                                let b_copy = default_b.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "blob-icon-btn",
                                        title: "Copy branch name",
                                        onclick: move |_| {
                                            copy_with_feedback(&b_copy, on_flash, "Branch name copied");
                                        },
                                        Icon { name: "copy".to_owned(), size: 12 }
                                    }
                                }
                            }
                        }
                        if let Some(lc) = default_info.as_ref().and_then(|d| d.last_commit.as_ref()) {
                            div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                code { "{lc.sha.chars().take(7).collect::<String>()}" }
                                " · {lc.message} · {rel_time(&lc.date)}"
                            }
                        }
                    }
                    div { class: "inline-actions", style: "gap:6px",
                        a { class: "blob-icon-btn", href: "{rss_href(&repo.full_name, Some(&default_b))}", target: "_blank", rel: "noopener", title: "Branch RSS",
                            Icon { name: "rss".to_owned(), size: 13 }
                        }
                        a { class: "blob-icon-btn", href: "{archive_href(&repo.full_name, &default_b, \"tar.gz\")}", title: "Download archive",
                            Icon { name: "download".to_owned(), size: 14 }
                        }
                    }
                }
            }

            div { class: "gbox",
                div { class: "gbox-head",
                    span { "Branches ({others.len()})" }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: "gbtn sm ghost",
                            onclick: move |_| show_create.set(!show_create()),
                            Icon { name: "plus".to_owned(), size: 14 }
                            span { "Create branch" }
                        }
                    }
                }
                if signed_in && show_create() {
                    div { class: "gbox-body", style: "border-bottom:1px solid var(--line)",
                        div { class: "stack",
                            div { class: "fields",
                                label { "branch name" }
                                input { placeholder: "feat/my-change", value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
                                label { "create from" }
                                select {
                                    value: "{new_from}",
                                    onchange: move |e| new_from.set(e.value()),
                                    for b in &repo.branches {
                                        option { value: "{b}", "{b}" }
                                    }
                                }
                            }
                            div { class: "actions",
                                {
                                    let rn = repo.full_name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            onclick: move |_| {
                                                let req = CreateBranchReq {
                                                    name: new_name().trim().to_owned(),
                                                    target: new_from(),
                                                };
                                                if req.name.is_empty() {
                                                    return;
                                                }
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.create_branch(&client, &rname, req).await {
                                                        Ok(r) => {
                                                            new_name.set(String::new());
                                                            show_create.set(false);
                                                            on_flash.call(Flash::success(r.message));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Create branch"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "gbox-body", style: "padding:10px 14px;border-bottom:1px solid var(--line)",
                    div { class: "toolbar", style: "margin:0",
                        div { class: "joined",
                            input { r#type: "search", placeholder: "Search branches...", value: "{query}", oninput: move |e| query.set(e.value()) }
                            button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 14 } }
                        }
                    }
                }
                if others.is_empty() {
                    div { class: "gbox-body empty", "No other branches." }
                } else {
                    for b in others {
                        {
                            let b_open = b.name.clone();
                            let b_copy = b.name.clone();
                            let b_patch = b.name.clone();
                            let b_del = b.name.clone();
                            let def_for_patch = default_b.clone();
                            let rn = repo.full_name.clone();
                            let c1 = transport.clone();
                            let c2 = transport.clone();
                            let c3 = transport.clone();
                            let behind_pct = ((b.behind as f64 / max_div as f64) * 100.0).round() as u32;
                            let ahead_pct = ((b.ahead as f64 / max_div as f64) * 100.0).round() as u32;
                            rsx! {
                                div { class: "gbox-row",
                                    div { style: "display:grid;gap:4px",
                                        div { class: "inline-actions", style: "gap:6px",
                                            a {
                                                class: "branch-name-link",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    let client = c1.clone();
                                                    let br = b_open.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.active_tab = RepoTab::Code;
                                                        st.switch_ref(&client, br).await;
                                                        store.set(st);
                                                    });
                                                },
                                                "{b.name}"
                                            }
                                            button {
                                                r#type: "button",
                                                class: "blob-icon-btn",
                                                title: "Copy branch name",
                                                onclick: move |_| {
                                                    copy_with_feedback(&b_copy, on_flash, "Branch name copied");
                                                },
                                                Icon { name: "copy".to_owned(), size: 12 }
                                            }
                                        }
                                        if let Some(lc) = &b.last_commit {
                                            div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                code { "{lc.sha.chars().take(7).collect::<String>()}" }
                                                " · {lc.message} · {rel_time(&lc.date)}"
                                            }
                                        }
                                    }
                                    div { class: "inline-actions", style: "gap:12px",
                                        div { class: "branch-diverge", title: "{b.behind} behind, {b.ahead} ahead of {default_b}",
                                            div { class: "branch-div-nums",
                                                span { "{b.behind}" }
                                                span { class: "branch-div-sep", "|" }
                                                span { "{b.ahead}" }
                                            }
                                            div { class: "branch-div-bars",
                                                span { class: "bar-l", i { style: "width:{behind_pct}%" } }
                                                span { class: "bar-r", i { style: "width:{ahead_pct}%" } }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm",
                                            onclick: move |_| {
                                                let client = c3.clone();
                                                let base = def_for_patch.clone();
                                                let head = b_patch.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.compare_base = base;
                                                    st.compare_head = head;
                                                    st.active_tab = RepoTab::Compare;
                                                    st.load_active_tab(&client).await;
                                                    store.set(st);
                                                });
                                            },
                                            Icon { name: "pr".to_owned(), size: 13 }
                                            span { "New Patch" }
                                        }
                                        a { class: "blob-icon-btn", href: "{rss_href(&repo.full_name, Some(&b.name))}", target: "_blank", rel: "noopener", title: "Branch RSS",
                                            Icon { name: "rss".to_owned(), size: 13 }
                                        }
                                        a { class: "blob-icon-btn", href: "{archive_href(&repo.full_name, &b.name, \"tar.gz\")}", title: "Download archive",
                                            Icon { name: "download".to_owned(), size: 14 }
                                        }
                                        if signed_in {
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c2.clone();
                                                    let rname = rn.clone();
                                                    let br = b_del.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_branch(&client, &rname, &br).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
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
            span { style: "display:none", "{cur_ref}" }
        }
    }
}

#[component]
fn TagsView(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut show_create = use_signal(|| false);
    let mut tag_name = use_signal(String::new);
    let mut tag_target = use_signal(|| {
        if repo.default_branch.is_empty() {
            "HEAD".to_owned()
        } else {
            repo.default_branch.clone()
        }
    });
    let mut tag_message = use_signal(String::new);

    let all_tags: Vec<TagInfo> = store.read().tags_info.data().cloned().unwrap_or_else(|| {
        repo.tags
            .iter()
            .map(|t| TagInfo {
                name: t.clone(),
                ..Default::default()
            })
            .collect()
    });
    let q_low = query().trim().to_ascii_lowercase();
    let tags: Vec<TagInfo> = all_tags
        .into_iter()
        .filter(|t| {
            q_low.is_empty()
                || t.name.to_ascii_lowercase().contains(&q_low)
                || t.message.to_ascii_lowercase().contains(&q_low)
        })
        .collect();
    let c_rel = transport.clone();

    rsx! {
        div { class: "repo-main",
            div { class: "release-switch-bar",
                div { class: "seg",
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            let client = c_rel.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Releases;
                                st.load_active_tab(&client).await;
                                store.set(st);
                            });
                        },
                        "{repo.releases_count} Releases"
                    }
                    button { r#type: "button", class: "on", "{tags.len()} Tags" }
                }
                if signed_in {
                    button {
                        r#type: "button",
                        class: "gbtn sm primary",
                        onclick: move |_| show_create.set(!show_create()),
                        Icon { name: "plus".to_owned(), size: 14 }
                        span { "Create Tag" }
                    }
                }
            }

            if signed_in && show_create() {
                div { class: "gbox", style: "margin-bottom:var(--s4)",
                    div { class: "gbox-head",
                        span { "Create Git Tag" }
                        button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_create.set(false),
                            Icon { name: "x".to_owned(), size: 14 }
                        }
                    }
                    div { class: "gbox-body",
                        div { class: "stack",
                            div { class: "fields",
                                label { "tag name" }
                                input { placeholder: "v1.0.0", value: "{tag_name}", oninput: move |e| tag_name.set(e.value()) }
                                label { "target ref or commit" }
                                select {
                                    value: "{tag_target}",
                                    onchange: move |e| tag_target.set(e.value()),
                                    for b in &repo.branches {
                                        option { value: "{b}", "{b}" }
                                    }
                                    if repo.branches.is_empty() {
                                        option { value: "HEAD", "HEAD" }
                                    }
                                }
                            }
                            textarea {
                                rows: 3,
                                placeholder: "Optional annotation message (leave empty for lightweight tag)…",
                                value: "{tag_message}",
                                oninput: move |e| tag_message.set(e.value()),
                            }
                            div { class: "actions",
                                {
                                    let rn = repo.full_name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            onclick: move |_| {
                                                let name = tag_name().trim().to_owned();
                                                if name.is_empty() {
                                                    return;
                                                }
                                                let msg = tag_message().trim().to_owned();
                                                let req = CreateTagReq {
                                                    name,
                                                    target: tag_target(),
                                                    message: (!msg.is_empty()).then_some(msg),
                                                };
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.create_tag(&client, &rname, req).await {
                                                        Ok(r) => {
                                                            tag_name.set(String::new());
                                                            tag_message.set(String::new());
                                                            show_create.set(false);
                                                            on_flash.call(Flash::success(r.message));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Create tag"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "gbox",
                div { class: "gbox-head", span { "{tags.len()} Tags" } }
                div { class: "gbox-body", style: "padding:10px 14px;border-bottom:1px solid var(--line)",
                    div { class: "toolbar", style: "margin:0",
                        div { class: "joined",
                            input { r#type: "search", placeholder: "Search tags...", value: "{query}", oninput: move |e| query.set(e.value()) }
                            button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 14 } }
                        }
                    }
                }
                if tags.is_empty() {
                    div { class: "gbox-body empty", "No tags found." }
                } else {
                    for t in tags {
                        {
                            let t_open = t.name.clone();
                            let t_del = t.name.clone();
                            let sha_open = if t.target_commit_oid.is_empty() {
                                t.tag_oid.clone()
                            } else {
                                t.target_commit_oid.clone()
                            };
                            let sha7: String = sha_open.chars().take(7).collect();
                            let rn_sha = repo.full_name.clone();
                            let rn_del = repo.full_name.clone();
                            let c1 = transport.clone();
                            let c2 = transport.clone();
                            let c3 = transport.clone();
                            rsx! {
                                div { class: "gbox-row",
                                    div { style: "display:grid;gap:5px;min-width:0",
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            a {
                                                class: "branch-name-link",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    let client = c1.clone();
                                                    let tag = t_open.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.active_tab = RepoTab::Code;
                                                        st.switch_ref(&client, tag).await;
                                                        store.set(st);
                                                    });
                                                },
                                                Icon { name: "tag".to_owned(), size: 13 }
                                                span { "{t.name}" }
                                            }
                                            Badge {
                                                label: if t.is_annotated { "annotated".to_owned() } else { "lightweight".to_owned() },
                                                tone: if t.is_annotated { StatusTone::Ok } else { StatusTone::None },
                                            }
                                            if let Some((sig_lbl, sig_tone, sig_tip)) = format_signature_badge(t.signature.as_ref(), t.verified, false) {
                                                span { title: "{sig_tip}",
                                                    Badge { label: sig_lbl, tone: sig_tone }
                                                }
                                            }
                                            if !sha_open.is_empty() {
                                                a {
                                                    class: "commit-sha",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c2.clone();
                                                        let rname = rn_sha.clone();
                                                        let s = sha_open.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                st.active_commit = Some(detail);
                                                                st.active_tab = RepoTab::Commits;
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{sha7}"
                                                }
                                            }
                                        }
                                        if !t.message.is_empty() {
                                            div { class: "mute", style: "font-size:var(--site-font-small)", "{t.message}" }
                                        }
                                        div { class: "tag-meta-links",
                                            if !t.tagger.is_empty() {
                                                span { class: "mute", "by {t.tagger}" }
                                            }
                                            if !t.timestamp.is_empty() {
                                                span { class: "mute", title: "{fmt_when(&t.timestamp)}", "{rel_time(&t.timestamp)}" }
                                            }
                                            a { href: "{archive_href(&repo.full_name, &t.name, \"zip\")}", Icon { name: "download".to_owned(), size: 13 } " ZIP" }
                                            a { href: "{archive_href(&repo.full_name, &t.name, \"tar.gz\")}", Icon { name: "download".to_owned(), size: 13 } " TAR.GZ" }
                                        }
                                    }
                                    if signed_in {
                                        ConfirmButton {
                                            label: "Delete".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c3.clone();
                                                let rname = rn_del.clone();
                                                let tag = t_del.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_tag(&client, &rname, &tag).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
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

#[component]
fn CompareView(
    repo: GitRepoSummary,
    cur_ref: String,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let init_base = {
        let cb = store.read().compare_base.clone();
        if !cb.is_empty() {
            cb
        } else {
            repo.default_branch.clone()
        }
    };
    let init_head = {
        let ch = store.read().compare_head.clone();
        if !ch.is_empty() {
            ch
        } else {
            repo.branches
                .iter()
                .find(|b| *b != &repo.default_branch)
                .cloned()
                .unwrap_or_else(|| cur_ref.clone())
        }
    };
    let mut base_ref = use_signal(|| init_base);
    let mut head_ref = use_signal(|| init_head.clone());
    let mut saved_upstream_head = use_signal(|| init_head);
    let mut cross_fork = use_signal(|| false);
    let mut forks_list = use_signal(Vec::<GitRepoSummary>::new);
    let mut forks_loaded = use_signal(|| false);
    let mut forks_loading = use_signal(|| false);
    let mut selected_fork = use_signal(String::new);
    let mut fork_branches = use_signal(Vec::<BranchInfo>::new);
    let mut fork_branches_loading = use_signal(|| false);
    let mut title = use_signal(String::new);
    let mut body = use_signal(String::new);

    {
        let rn_fk = repo.full_name.clone();
        let t_fk = transport.clone();
        use_effect(move || {
            if !cross_fork() || *forks_loaded.peek() {
                return;
            }
            let client = t_fk.clone();
            let rname = rn_fk.clone();
            forks_loading.set(true);
            spawn(async move {
                match VecoStore::fetch_repo_forks(&client, &rname).await {
                    Ok(items) => {
                        if selected_fork.peek().is_empty()
                            && let Some(first) = items.first()
                        {
                            selected_fork.set(first.full_name.clone());
                        }
                        forks_list.set(items);
                        forks_loaded.set(true);
                    }
                    Err(e) => on_flash.call(Flash::error(e.message)),
                }
                forks_loading.set(false);
            });
        });
    }

    {
        let t_fb = transport.clone();
        use_effect(move || {
            if !cross_fork() {
                fork_branches_loading.set(false);
                return;
            }
            let fk = selected_fork().trim().to_owned();
            fork_branches.set(Vec::new());
            if fk.is_empty() || !fk.contains('/') {
                fork_branches_loading.set(false);
                return;
            }
            fork_branches_loading.set(true);
            let client = t_fb.clone();
            spawn(async move {
                let res = VecoStore::fetch_repo_branches(&client, &fk).await;
                if selected_fork.peek().trim() != fk {
                    return;
                }
                if let Ok(brs) = res {
                    if let Some(def) = brs.iter().find(|b| b.is_default).or_else(|| brs.first()) {
                        head_ref.set(def.name.clone());
                    }
                    fork_branches.set(brs);
                }
                fork_branches_loading.set(false);
            });
        });
    }

    let rn_eff = repo.full_name.clone();
    let t_eff = transport.clone();
    use_effect(move || {
        if cross_fork() {
            return;
        }
        let b = base_ref();
        let h = head_ref();
        if b.is_empty() || h.is_empty() || b == h {
            return;
        }
        let client = t_eff.clone();
        let rname = rn_eff.clone();
        spawn(async move {
            let mut st = store.read().clone();
            let _ = st.load_compare(&client, &rname, &b, &h).await;
            store.set(st);
        });
    });

    let cmp_state = store.read().compare.clone();
    let active_fork = selected_fork().trim().to_owned();
    let can_open_patch = if cross_fork() {
        !active_fork.is_empty() && !head_ref().trim().is_empty() && !base_ref().is_empty()
    } else {
        base_ref() != head_ref()
    };
    let head_display = if cross_fork() && !active_fork.is_empty() {
        format!("{active_fork}:{}", head_ref())
    } else {
        head_ref()
    };

    rsx! {
        div { class: "gbox", style: "margin-bottom:var(--s4)",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:6px",
                    Icon { name: "compare".to_owned(), size: 15 }
                    span { "Compare changes" }
                }
                label { class: "inline-actions", style: "gap:6px;font-size:var(--site-font-tiny);font-weight:400",
                    input {
                        r#type: "checkbox",
                        checked: cross_fork(),
                        onchange: move |_| {
                            let next = !cross_fork();
                            if next {
                                saved_upstream_head.set(head_ref());
                            } else {
                                fork_branches.set(Vec::new());
                                fork_branches_loading.set(false);
                                head_ref.set(saved_upstream_head());
                            }
                            cross_fork.set(next);
                        },
                    }
                    span { "Compare across forks" }
                }
            }
            div { class: "gbox-body",
                div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                    RefPicker {
                        repo: repo.clone(),
                        cur_ref: base_ref(),
                        prefix: "base:".to_owned(),
                        on_select: EventHandler::new(move |r| base_ref.set(r)),
                        transport: transport.clone(),
                        store,
                    }
                    span { class: "mute", "←" }
                    if cross_fork() {
                        if forks_loading() {
                            span { class: "mute", "Loading forks…" }
                        } else if forks_list.read().is_empty() {
                            input {
                                aria_label: "Head fork repository",
                                placeholder: "owner/fork-repo",
                                value: "{selected_fork}",
                                oninput: move |e| selected_fork.set(e.value()),
                            }
                        } else {
                            select {
                                aria_label: "Head fork repository",
                                value: "{selected_fork}",
                                onchange: move |e| selected_fork.set(e.value()),
                                for f in forks_list.read().iter() {
                                    option { value: "{f.full_name}", "fork: {f.full_name}" }
                                }
                            }
                        }
                        if fork_branches_loading() {
                            span { class: "mute", "Loading branches…" }
                        } else if !fork_branches.read().is_empty() {
                            select {
                                aria_label: "Head fork branch",
                                value: "{head_ref}",
                                onchange: move |e| head_ref.set(e.value()),
                                for b in fork_branches.read().iter() {
                                    option { value: "{b.name}", "{b.name}" }
                                }
                            }
                        } else if !forks_loading() {
                            input {
                                aria_label: "Head fork branch",
                                placeholder: "feat/change",
                                value: "{head_ref}",
                                oninput: move |e| head_ref.set(e.value()),
                            }
                        }
                    } else {
                        RefPicker {
                            repo: repo.clone(),
                            cur_ref: head_ref(),
                            prefix: "head:".to_owned(),
                            on_select: EventHandler::new(move |r| head_ref.set(r)),
                            transport: transport.clone(),
                            store,
                        }
                    }
                }
            }
        }

        if !can_open_patch {
            div { class: "gbox",
                div { class: "gbox-body empty",
                    if cross_fork() {
                        "Select a fork repository and head branch to open a cross-fork patch."
                    } else {
                        "Base and head both point to {base_ref}. Select a different head branch to compare and open a patch."
                    }
                }
            }
        } else {
            if signed_in {
                div { class: "gbox", style: "margin-bottom:var(--s4)",
                    div { class: "gbox-head",
                        span { class: "inline-actions", style: "gap:6px",
                            Icon { name: "pr".to_owned(), size: 15 }
                            span { "Create Patch from {head_display} → {base_ref}" }
                        }
                    }
                    div { class: "gbox-body",
                        div { class: "stack",
                            div { class: "fields",
                                label { "title" }
                                input {
                                    placeholder: "Merge {head_display} into {base_ref}",
                                    value: "{title}",
                                    oninput: move |e| title.set(e.value()),
                                }
                            }
                            textarea {
                                placeholder: "Describe these changes in Markdown…",
                                value: "{body}",
                                oninput: move |e| body.set(e.value()),
                            }
                            div { class: "actions",
                                {
                                    let rn = repo.full_name.clone();
                                    let c = transport.clone();
                                    let hd = head_display.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            disabled: cross_fork() && fork_branches_loading(),
                                            onclick: move |_| {
                                                let req = CreatePatchReq {
                                                    title: if title().trim().is_empty() {
                                                        format!("Merge {} into {}", hd, base_ref())
                                                    } else {
                                                        title().trim().to_owned()
                                                    },
                                                    body: body(),
                                                    head_branch: head_ref().trim().to_owned(),
                                                    base_branch: base_ref(),
                                                    head_repo: cross_fork()
                                                        .then(|| selected_fork().trim().to_owned())
                                                        .filter(|s| !s.is_empty()),
                                                    labels: Vec::new(),
                                                    draft: false,
                                                };
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.create_patch(&client, rname, req).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Create patch"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if cross_fork() {
                div { class: "gbox",
                    div { class: "gbox-body empty",
                        "Cross-fork diff and mergeability are computed on the server as soon as you open the patch."
                    }
                }
            } else {
            match cmp_state {
                LoadState::Loading => rsx! {
                    div { class: "gbox", div { class: "gbox-body empty", "Comparing {base_ref}…{head_ref}…" } }
                },
                LoadState::Error(e) => rsx! {
                    div { class: "gbox", div { class: "gbox-body empty", "{e.message}" } }
                },
                LoadState::Ready(cmp) => rsx! {
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head",
                            span { "{cmp.commits.len()} Commits in {head_ref} not in {base_ref}" }
                        }
                        if cmp.commits.is_empty() {
                            div { class: "gbox-body empty", "There are no commits between {base_ref} and {head_ref}." }
                        } else {
                            for c in &cmp.commits {
                                {
                                    let sha_open = c.sha.clone();
                                    let rn = repo.full_name.clone();
                                    let cl = transport.clone();
                                    let short7: String = c.sha.chars().take(7).collect();
                                    rsx! {
                                        div { class: "gbox-row",
                                            div { class: "inline-actions", style: "gap:8px",
                                                {mini_avatar(&c.author)}
                                                a {
                                                    class: "commit-msg-link",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = cl.clone();
                                                        let rname = rn.clone();
                                                        let s = sha_open.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                st.active_commit = Some(detail);
                                                                st.active_tab = RepoTab::Commits;
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{c.message}"
                                                }
                                            }
                                            span { class: "inline-actions", style: "gap:8px",
                                                span { class: "mute", "{c.author} · {rel_time(&c.date)}" }
                                                span { class: "commit-sha", "{short7}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if cmp.files.is_empty() {
                        div { class: "gbox", div { class: "gbox-body empty", "No file diffs between {base_ref} and {head_ref}." } }
                    } else {
                        for comparison in [&cmp] {
                            DiffReview {
                                key: "{repo.full_name}:{comparison.base}:{comparison.head}",
                                repo: repo.full_name.clone(), revision: comparison.head.clone(), files: comparison.files.clone(), on_flash
                            }
                        }
                    }
                },
                LoadState::Idle => rsx! {},
            }
            }
        }
    }
}

#[component]
fn RepoSearchView(
    repo: GitRepoSummary,
    cur_ref: String,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(|| store.read().search_query.clone());
    let mut use_regex = use_signal(|| false);
    let mut search_commits = use_signal(|| false);
    let current = store.read().clone();
    let hits: Vec<_> = current
        .search_hits
        .data()
        .map(|all| {
            all.iter()
                .filter(|h| h.repo.is_empty() || h.repo == repo.full_name)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let run = {
        let c = transport.clone();
        let rn = repo.full_name.clone();
        move || {
            let q = query().trim().to_owned();
            if q.is_empty() {
                return;
            }
            let opts = SearchOptions {
                query: q.clone(),
                repo: Some(rn.clone()),
                commits: search_commits(),
                regex: use_regex(),
                limit: Some(100),
            };
            let client = c.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.search_query = q;
                if let Err(e) = st.search_with(&client, &opts).await {
                    on_flash.call(Flash::error(e.message));
                }
                store.set(st);
            });
        }
    };

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input {
                    r#type: "search",
                    placeholder: if search_commits() {
                        "Search commits in {repo.name}…"
                    } else if use_regex() {
                        "Regex pattern in {repo.name}…"
                    } else {
                        "Search file paths and code in {repo.name}…"
                    },
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                    onkeydown: {
                        let r = run.clone();
                        move |e| {
                            if e.key() == Key::Enter {
                                r();
                            }
                        }
                    },
                }
                button { r#type: "button", onclick: move |_| run(), Icon { name: "search".to_owned(), size: 14 } span { "Search" } }
            }
            div { class: "seg", role: "group",
                button {
                    r#type: "button",
                    class: if !search_commits() { "on" } else { "" },
                    onclick: move |_| search_commits.set(false),
                    "Code"
                }
                button {
                    r#type: "button",
                    class: if search_commits() { "on" } else { "" },
                    onclick: move |_| search_commits.set(true),
                    "Commits"
                }
            }
            button {
                r#type: "button",
                class: if use_regex() { "gbtn sm on" } else { "gbtn sm" },
                title: "Toggle regex search",
                onclick: move |_| use_regex.set(!use_regex()),
                code { ".*" }
                span { "Regex" }
            }
            {
                let c = transport.clone();
                rsx! {
                    button {
                        r#type: "button",
                        class: "gbtn sm",
                        onclick: move |_| {
                            let client = c.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Code;
                                st.load_active_tab(&client).await;
                                store.set(st);
                            });
                        },
                        Icon { name: "code".to_owned(), size: 14 }
                        span { "Back to code" }
                    }
                }
            }
        }
        if hits.is_empty() {
            div { class: "gbox", div { class: "gbox-body empty", "Enter a query above to search code or commits in {repo.name}." } }
        } else {
            div { class: "gbox",
                div { class: "gbox-head", span { "{hits.len()} matching result(s)" } }
                for h in hits {
                    {
                        let p = h.path.clone();
                        let line_n = h.line_no as usize;
                        let is_commit = h.kind == "commit" || !h.commit_oid.is_empty();
                        let csha = if h.commit_oid.is_empty() {
                            h.path.clone()
                        } else {
                            h.commit_oid.clone()
                        };
                        let rn = repo.full_name.clone();
                        let rf = cur_ref.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "gbox-row",
                                a {
                                    class: "row-link",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        let client = c.clone();
                                        let rname = rn.clone();
                                        let rref = rf.clone();
                                        let path = p.clone();
                                        let sha = csha.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            if is_commit && !sha.is_empty() {
                                                if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &sha).await {
                                                    st.active_commit = Some(detail);
                                                    st.active_tab = RepoTab::Commits;
                                                }
                                            } else {
                                                st.active_tab = RepoTab::Code;
                                                if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                                                    st.blob = Some(b);
                                                    st.pending_line = Some(line_n.max(1));
                                                }
                                            }
                                            store.set(st);
                                        });
                                    },
                                    if is_commit {
                                        "commit {h.commit_oid.chars().take(10).collect::<String>()}"
                                    } else {
                                        "{h.path}#L{h.line_no}"
                                    }
                                }
                                code { class: "mute", "{h.snippet}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RepoActivityView(
    repo: GitRepoSummary,
    can_admin: bool,
    transport: BrowserTransport,
    store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| "pulse".to_owned());
    let mut period = use_signal(|| "30d".to_owned());
    let current = store.read().clone();
    let commits = current.commits.data().cloned().unwrap_or_default();
    let issues = current.issues.data().cloned().unwrap_or_default();
    let patches = current.patches.data().cloned().unwrap_or_default();
    let releases = current.releases.data().cloned().unwrap_or_default();

    let mut authors: BTreeMap<String, usize> = BTreeMap::new();
    for c in &commits {
        *authors.entry(c.author.clone()).or_default() += 1;
    }
    let mut author_list: Vec<(String, usize)> = authors.into_iter().collect();
    author_list.sort_by_key(|a| std::cmp::Reverse(a.1));
    let max_author = author_list.first().map(|(_, n)| *n).unwrap_or(1).max(1);

    let open_p = patches.iter().filter(|p| p.state == "open").count();
    let merged_p = patches.iter().filter(|p| p.state == "merged").count();
    let open_i = issues.iter().filter(|i| i.state == "open").count();
    let closed_i = issues.iter().filter(|i| i.state != "open").count();
    let total_p = (open_p + merged_p).max(1);
    let total_i = (open_i + closed_i).max(1);
    let merged_pct = ((merged_p as f64 / total_p as f64) * 100.0).round() as u32;
    let closed_pct = ((closed_i as f64 / total_i as f64) * 100.0).round() as u32;

    let total_adds: u64 = commits.iter().map(|c| c.additions as u64).sum();
    let total_dels: u64 = commits.iter().map(|c| c.deletions as u64).sum();
    let mut day_counts: BTreeMap<String, (usize, u32, u32)> = BTreeMap::new();
    for c in &commits {
        let day = if c.date.len() >= 10 {
            c.date[..10].to_owned()
        } else {
            "unknown".to_owned()
        };
        let entry = day_counts.entry(day).or_default();
        entry.0 += 1;
        entry.1 += c.additions;
        entry.2 += c.deletions;
    }
    let freq_rows: Vec<(String, usize, u32, u32)> = day_counts
        .into_iter()
        .rev()
        .take(20)
        .map(|(d, (n, a, r))| (d, n, a, r))
        .collect();
    let max_day_commits = freq_rows
        .iter()
        .map(|(_, n, _, _)| *n)
        .max()
        .unwrap_or(1)
        .max(1);

    rsx! {
        div { class: "settings-layout",
            nav { class: "settings-menu", aria_label: "Activity",
                div { class: "sm-head", "Activity" }
                for (id, label) in [
                    ("pulse", "Pulse"),
                    ("contributors", "Contributors"),
                    ("frequency", "Code Frequency"),
                    ("commits", "Recent Commits"),
                    ("jj_ops", "JJ Op Log"),
                ].into_iter().chain(super::workspace::insights::TOOLS) {
                    button {
                        r#type: "button",
                        class: if sub() == id { "sm-item active" } else { "sm-item" },
                        onclick: move |_| sub.set(id.to_owned()),
                        span { "{label}" }
                    }
                }
            }
            div { class: "settings-content",
                if sub() == "jj_ops" {
                    visuals::JjOpLogPanel {
                        key: "{repo.full_name}",
                        repo: repo.full_name.clone(),
                        can_undo: can_admin,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                } else if super::workspace::insights::TOOLS.iter().any(|(id,_)|*id==sub()){
                    for section in [sub()]{super::workspace::insights::Insights{key:"{repo.full_name}:{section}",repo:repo.full_name.clone(),section}}
                } else if sub() == "contributors" {
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Contributors ({author_list.len()})" } }
                        if author_list.is_empty() {
                            div { class: "gbox-body empty", "No contributor data yet." }
                        } else {
                            for (author, cnt) in &author_list {
                                {
                                    let pct = ((*cnt as f64 / max_author as f64) * 100.0).round() as u32;
                                    rsx! {
                                        div { class: "gbox-row",
                                            span { class: "inline-actions", style: "gap:8px",
                                                {mini_avatar(author)}
                                                b { "{author}" }
                                            }
                                            div { class: "inline-actions", style: "gap:10px;min-width:200px",
                                                div { class: "pulse-bar", style: "flex:1",
                                                    i { style: "width:{pct}%;background:var(--accent)" }
                                                }
                                                span { class: "mute", "{cnt} commits" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "frequency" {
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Code Frequency — {repo.full_name}" } }
                        div { class: "gbox-body",
                            div { class: "kpis",
                                div { class: "kpi", span { class: "label", "Recent Commits" } span { class: "val", "{commits.len()}" } }
                                div { class: "kpi", span { class: "label", "Lines Added" } span { class: "val diff-stat-add", "+{total_adds}" } }
                                div { class: "kpi", span { class: "label", "Lines Removed" } span { class: "val diff-stat-del", "-{total_dels}" } }
                                div { class: "kpi", span { class: "label", "Active Days" } span { class: "val", "{freq_rows.len()}" } }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Daily Commit & Diff Activity" } }
                        if freq_rows.is_empty() {
                            div { class: "gbox-body empty", "No commit activity recorded yet." }
                        } else {
                            for (day, cnt, adds, dels) in freq_rows {
                                {
                                    let pct = ((cnt as f64 / max_day_commits as f64) * 100.0).round() as u32;
                                    rsx! {
                                        div { class: "gbox-row",
                                            code { style: "min-width:96px", "{day}" }
                                            div { class: "pulse-bar", style: "flex:1;margin:0 12px",
                                                i { style: "width:{pct}%;background:var(--ok)" }
                                            }
                                            span { class: "inline-actions", style: "gap:8px;font-size:var(--site-font-small)",
                                                span { "{cnt} commit(s)" }
                                                if adds > 0 || dels > 0 {
                                                    span { class: "diff-stat-add", "+{adds}" }
                                                    span { class: "diff-stat-del", "-{dels}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "commits" {
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Recent Commits ({commits.len()})" } }
                        if commits.is_empty() {
                            div { class: "gbox-body empty", "No recent commits." }
                        } else {
                            for c in commits.iter().take(25) {
                                div { class: "gbox-row",
                                    div {
                                        div { "{c.message}" }
                                        div { class: "mute", style: "font-size:var(--site-font-tiny)", "{c.author} · {rel_time(&c.date)}" }
                                    }
                                    span { class: "commit-sha", "{c.sha.chars().take(7).collect::<String>()}" }
                                }
                            }
                        }
                    }
                } else {
                    if let Some(pulse_data) = current.pulse.data().cloned() {
                        visuals::RepoPulsePanel { pulse: pulse_data }
                    }
                    div { class: "gbox",
                        div { class: "gbox-body",
                            div { class: "pulse-head",
                                div { class: "pulse-range",
                                    h3 { style: "margin:0;font-size:16px", "Pulse — {repo.full_name}" }
                                    span { class: "mute", "Activity summary ({period})" }
                                }
                                div { class: "pulse-period",
                                    select {
                                        value: "{period}",
                                        onchange: move |e| period.set(e.value()),
                                        option { value: "7d", "Last 7 days" }
                                        option { value: "30d", "Last 30 days" }
                                        option { value: "all", "All time" }
                                    }
                                }
                            }
                            div { class: "pulse-bars",
                                div { class: "pulse-bar", title: "{merged_p} merged / {open_p} open patches",
                                    i { style: "width:{merged_pct}%;background:var(--accent)" }
                                }
                                div { class: "pulse-bar", title: "{closed_i} closed / {open_i} open issues",
                                    i { style: "width:{closed_pct}%;background:var(--ok)" }
                                }
                            }
                            div { class: "pulse-stats-4",
                                div { class: "pulse-stat",
                                    b { "{merged_p}" }
                                    span { "Merged Patches" }
                                }
                                div { class: "pulse-stat",
                                    b { "{open_p}" }
                                    span { "Open Patches" }
                                }
                                div { class: "pulse-stat",
                                    b { "{closed_i}" }
                                    span { "Closed Issues" }
                                }
                                div { class: "pulse-stat",
                                    b { "{open_i}" }
                                    span { "Open Issues" }
                                }
                            }
                            div { class: "pulse-divider" }
                            div { class: "pulse-summary-row",
                                div {
                                    p { style: "margin:0 0 6px",
                                        "Excluding merges, "
                                        b { "{author_list.len()} author(s)" }
                                        " pushed "
                                        b { "{commits.len()} commit(s)" }
                                        " to "
                                        code { "{repo.default_branch}" }
                                        "."
                                    }
                                    if total_adds > 0 || total_dels > 0 {
                                        p { class: "mute", style: "margin:0",
                                            span { class: "diff-stat-add", "+{total_adds}" }
                                            " additions and "
                                            span { class: "diff-stat-del", "-{total_dels}" }
                                            " deletions."
                                        }
                                    }
                                }
                                if !author_list.is_empty() {
                                    div { class: "pulse-author-chart",
                                        for (author, cnt) in author_list.iter().take(6) {
                                            {
                                                let h_pct = ((*cnt as f64 / max_author as f64) * 100.0).round().max(12.0) as u32;
                                                rsx! {
                                                    div { class: "pulse-author-col",
                                                        div { class: "pulse-author-bar", style: "height:{h_pct}%", title: "{author}: {cnt} commits" }
                                                        span { class: "mute", "{author}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !releases.is_empty() {
                                div { class: "pulse-divider" }
                                div { class: "pulse-releases",
                                    h4 { style: "margin:0 0 8px;font-size:14px", "Published Releases ({releases.len()})" }
                                    for r in releases.iter().take(8) {
                                        div { class: "pulse-release-row",
                                            span { class: "inline-actions", style: "gap:8px",
                                                span { class: "pulse-pub-badge", "Published" }
                                                b { "{r.title}" }
                                                Badge { label: r.tag_name.clone(), tone: StatusTone::Ok }
                                            }
                                            span { class: "mute", "{rel_time(&r.published_at)}" }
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

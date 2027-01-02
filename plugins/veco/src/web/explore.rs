//! Explore, Profile, Org, Mirrors Hub, Radicle Hub, Global Issues/Patches, and Global Search views.

use crate::protocol::{
    CreateFolderReq, CreateOrgReq, CreateRepoReq, GitFolder, GitOrgSummary, GitRepoSummary,
    GitUserSummary, LiveEvent, OrgMemberReq, RenameFolderReq, RepoTab, SearchOptions,
    TrackerSearchOptions, VecoOverview,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{
    NavSection, VecoPage, file_icon, fmt_when, folder_subpath_of, mirror_badge, normalize_folder,
    rel_time, root_owner_of, settings::ScopedTokensPanel, short_did, short_rid, visuals,
};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, LiveStatusPill, copy_with_feedback},
    web::BrowserTransport,
};
use halo_protocol::{
    Flash, StatusTone,
    routes::{encode_path_segments, encode_segment},
};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Namespace Folder Tree Helpers (matching explore.ts FolderTreeNode)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct FolderNode {
    name: String,
    path: String,
    children: BTreeMap<String, FolderNode>,
    repo_count: usize,
    direct_count: usize,
    has_repo: bool,
}

fn split_ns(path: &str) -> Vec<&str> {
    path.trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect()
}

fn build_folder_tree(root: &str, folders: &[GitFolder], repos: &[&GitRepoSummary]) -> FolderNode {
    let mut tree = FolderNode {
        name: root.to_owned(),
        path: String::new(),
        children: BTreeMap::new(),
        repo_count: repos.iter().filter(|r| !r.is_root_repo).count(),
        direct_count: 0,
        has_repo: repos.iter().any(|r| r.full_name.eq_ignore_ascii_case(root)),
    };

    for f in folders {
        if !f.root.eq_ignore_ascii_case(root) || f.path.is_empty() {
            continue;
        }
        let mut cur = &mut tree;
        let mut acc = String::new();
        for seg in split_ns(&f.path) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            cur = cur
                .children
                .entry(seg.to_owned())
                .or_insert_with(|| FolderNode {
                    name: seg.to_owned(),
                    path: acc.clone(),
                    ..Default::default()
                });
        }
        if f.has_repo {
            cur.has_repo = true;
        }
    }

    for r in repos {
        if !super::repo_root_owner(r).eq_ignore_ascii_case(root) {
            continue;
        }
        if r.is_root_repo || r.full_name.eq_ignore_ascii_case(root) {
            tree.has_repo = true;
            continue;
        }
        if let Some(rel_full) = r
            .full_name
            .trim_matches('/')
            .split_once('/')
            .map(|(_, rest)| rest)
            && let Some(node) = find_folder_node_mut(&mut tree, rel_full)
        {
            node.has_repo = true;
        }
        let sub = folder_subpath_of(&r.owner);
        if sub.is_empty() {
            tree.direct_count += 1;
            continue;
        }
        let mut cur = &mut tree;
        let mut acc = String::new();
        for seg in split_ns(sub) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            cur = cur
                .children
                .entry(seg.to_owned())
                .or_insert_with(|| FolderNode {
                    name: seg.to_owned(),
                    path: acc.clone(),
                    ..Default::default()
                });
            cur.repo_count += 1;
        }
        cur.direct_count += 1;
    }

    tree
}

fn find_folder_node_mut<'a>(tree: &'a mut FolderNode, subpath: &str) -> Option<&'a mut FolderNode> {
    let mut cur = tree;
    for seg in split_ns(subpath) {
        let key = cur
            .children
            .keys()
            .find(|k| k.eq_ignore_ascii_case(seg))
            .cloned()?;
        cur = cur.children.get_mut(&key)?;
    }
    Some(cur)
}

fn find_folder_node<'a>(tree: &'a FolderNode, subpath: &str) -> Option<&'a FolderNode> {
    let mut cur = tree;
    for seg in split_ns(subpath) {
        cur = cur.children.get(seg).or_else(|| {
            cur.children
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(seg))
                .map(|(_, v)| v)
        })?;
    }
    Some(cur)
}

fn count_folders(node: &FolderNode) -> usize {
    let mut n = node.children.len();
    for child in node.children.values() {
        n += count_folders(child);
    }
    n
}

fn folder_href(root: &str, is_org: bool, subpath: &str) -> String {
    let base = if is_org {
        format!("/org/{}", encode_segment(root))
    } else {
        format!("/u/{}", encode_segment(root))
    };
    match normalize_folder(Some(subpath)) {
        Some(sub) => format!("{base}/-/folder/{}", encode_path_segments(&sub)),
        None => base,
    }
}

fn render_folder_nodes(
    root: &str,
    is_org: bool,
    node: &FolderNode,
    active_folder: &str,
    filter_q: &str,
    depth: usize,
    on_select: EventHandler<String>,
) -> Element {
    let active_lower = active_folder.to_ascii_lowercase();
    let fq = filter_q.trim().to_ascii_lowercase();
    let children: Vec<&FolderNode> = node.children.values().collect();
    rsx! {
        for child in children {
            {
                let child_lower = child.path.to_ascii_lowercase();
                let matches_self = fq.is_empty() || child_lower.contains(&fq);
                let has_matching_desc = child_matches_filter(child, &fq);
                if !matches_self && !has_matching_desc {
                    rsx! {}
                } else {
                    let is_active = active_lower == child_lower;
                    let is_anc = active_lower.starts_with(&format!("{child_lower}/"));
                    let c_path = child.path.clone();
                    let link_href = folder_href(root, is_org, &c_path);
                    let row_cls = if is_active {
                        "ns-tree-row on"
                    } else if is_anc {
                        "ns-tree-row is-ancestor"
                    } else {
                        "ns-tree-row"
                    };
                    let cnt_cls = if child.repo_count == 0 {
                        "ns-tree-cnt is-zero"
                    } else {
                        "ns-tree-cnt"
                    };
                    if !child.children.is_empty() {
                        let open = is_active || is_anc || depth == 0 || !fq.is_empty();
                        rsx! {
                            details { class: "ns-tree-dir", open,
                                summary { class: "{row_cls}",
                                    Icon { name: "chevron-right".to_owned(), size: 12, class: "ns-tree-chev".to_owned() }
                                    a {
                                        class: "ns-tree-link",
                                        href: "{link_href}",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            on_select.call(c_path.clone());
                                        },
                                        if is_active || is_anc {
                                            Icon { name: "folder-open".to_owned(), size: 15, class: "fi fi-dir".to_owned() }
                                        } else {
                                            {file_icon(&child.name, true)}
                                        }
                                        span { "{child.name}" }
                                    }
                                    span { class: "{cnt_cls}", "{child.repo_count}" }
                                }
                                div { class: "ns-tree-children",
                                    {render_folder_nodes(root, is_org, child, active_folder, filter_q, depth + 1, on_select)}
                                }
                            }
                        }
                    } else {
                        let leaf_cls = if is_active {
                            "ns-tree-row ns-tree-leaf on"
                        } else if is_anc {
                            "ns-tree-row ns-tree-leaf is-ancestor"
                        } else {
                            "ns-tree-row ns-tree-leaf"
                        };
                        rsx! {
                            div { class: "{leaf_cls}",
                                span { class: "ns-tree-spacer", aria_hidden: "true" }
                                a {
                                    class: "ns-tree-link",
                                    href: "{link_href}",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        on_select.call(c_path.clone());
                                    },
                                    if is_active {
                                        Icon { name: "folder-open".to_owned(), size: 15, class: "fi fi-dir".to_owned() }
                                    } else {
                                        {file_icon(&child.name, true)}
                                    }
                                    span { "{child.name}" }
                                }
                                span { class: "{cnt_cls}", "{child.repo_count}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn child_matches_filter(node: &FolderNode, fq: &str) -> bool {
    if fq.is_empty() || node.path.to_ascii_lowercase().contains(fq) {
        return true;
    }
    node.children.values().any(|c| child_matches_filter(c, fq))
}

pub(super) fn open_repo_action(
    repo_full_name: String,
    tab: RepoTab,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) {
    store.write().prepare_open_repo(&repo_full_name, tab);
    if let Some(mut pending) = try_consume_context::<super::PendingRepoOpen>() {
        pending.0.set(Some((repo_full_name, tab)));
    } else {
        spawn(async move {
            let mut st = store.read().clone();
            st.open_repo(&transport, repo_full_name, tab).await;
            store.set(st);
        });
    }
}

fn render_repo_flex_row(
    r: &GitRepoSummary,
    omit_root_owner: bool,
    strip_prefix: &str,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let primary_lang = crate::protocol::primary_language_share(&r.languages);
    let sub = folder_subpath_of(&r.owner);
    let rel_sub = if strip_prefix.is_empty() {
        sub.to_owned()
    } else if sub.eq_ignore_ascii_case(strip_prefix) {
        String::new()
    } else if sub
        .to_ascii_lowercase()
        .starts_with(&format!("{}/", strip_prefix.to_ascii_lowercase()))
    {
        sub[strip_prefix.len() + 1..].to_owned()
    } else {
        sub.to_owned()
    };
    let full = r.full_name.clone();
    let show_rad = !r.private && r.radicle_published;
    let has_badges = r.private || r.archived || show_rad || !r.mirrors.is_empty();

    rsx! {
        div { class: "flex-item open-row",
            div { class: "flex-item-main",
                div { class: "flex-item-title",
                    Icon { name: if r.private { "lock".to_owned() } else { "repo".to_owned() }, size: 16 }
                    a {
                        class: "row-target",
                        href: "#",
                        onclick: move |e| {
                            e.prevent_default();
                            open_repo_action(full.clone(), RepoTab::Code, transport.clone(), store);
                        },
                        if omit_root_owner {
                            if !rel_sub.is_empty() {
                                span { class: "repo-path-prefix", "{rel_sub}/" }
                            }
                            b { "{r.name}" }
                        } else if !r.owner.trim().is_empty() {
                            span { class: "repo-path-prefix", "{r.owner}/" }
                            b { "{r.name}" }
                        } else {
                            b { "{r.name}" }
                        }
                    }
                    if r.is_root_repo {
                        Badge { label: "root".to_owned(), tone: StatusTone::None }
                    }
                    if has_badges {
                        span { class: "tag-list",
                            if r.private { Badge { label: "private".to_owned(), tone: StatusTone::Warn } }
                            if r.archived { Badge { label: "archived".to_owned(), tone: StatusTone::None } }
                            if show_rad {
                                if let Some(ref rid) = r.radicle_rid {
                                    {
                                        let rid_nav = rid.clone();
                                        let nav_page = try_use_context::<Signal<VecoPage>>();
                                        let prefs = try_use_context::<Signal<super::radicle_explorer::RadicleViewerPrefs>>()
                                            .map(|s| s())
                                            .unwrap_or_default();
                                        let use_ext = prefs.mode == super::radicle_explorer::RadicleViewerMode::External;
                                        let ext_url = super::radicle_explorer::external_radicle_repo_url(&prefs.seed_host, rid);
                                        if use_ext {
                                            rsx! {
                                                a {
                                                    href: "{ext_url}",
                                                    target: "_blank",
                                                    rel: "noopener",
                                                    style: "text-decoration:none",
                                                    title: "Open on Radicle ({prefs.seed_host}): {rid}",
                                                    Badge { label: "radicle ↗".to_owned(), tone: StatusTone::Ok }
                                                }
                                            }
                                        } else {
                                            rsx! {
                                                a {
                                                    href: "/radicle/{rid}",
                                                    style: "text-decoration:none",
                                                    title: "Open in Radicle Explorer: {rid}",
                                                    onclick: move |e| {
                                                        if let Some(mut pg) = nav_page {
                                                            e.prevent_default();
                                                            store.write().active_repo = None;
                                                            pg.set(VecoPage::RadicleRepo(rid_nav.clone()));
                                                        }
                                                    },
                                                    Badge { label: "radicle".to_owned(), tone: StatusTone::Ok }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    Badge { label: "radicle".to_owned(), tone: StatusTone::Ok }
                                }
                            }
                            if !r.mirrors.is_empty() { Badge { label: "mirror".to_owned(), tone: StatusTone::None } }
                        }
                    }
                }
                if !r.description.is_empty() {
                    p { class: "flex-item-desc", span { "{r.description}" } }
                }
                if !r.topics.is_empty() {
                    div { class: "flex-item-topics",
                        for topic in r.topics.iter().take(4) {
                            span { class: "topic-pill", "{topic}" }
                        }
                    }
                }
                div { class: "flex-item-meta",
                    span { title: "{fmt_when(&r.updated_at)}", "Updated {rel_time(&r.updated_at)}" }
                }
            }
            div { class: "flex-item-side",
                div { class: "flex-item-stats",
                    span { title: "Stars", Icon { name: "star".to_owned(), size: 14 } " {r.stars}" }
                    span { title: "Patches", Icon { name: "pr".to_owned(), size: 14 } " {r.patches_count}" }
                    span { title: "Forks", Icon { name: "fork".to_owned(), size: 14 } " {r.forks}" }
                }
                if let Some(lang) = primary_lang {
                    div { class: "flex-item-lang",
                        span { class: "lang-dot", style: "background:{lang.color}" }
                        span { "{lang.name}" }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Universal Container Band Header, Git Init Panel, & Folder Settings Panel
// ---------------------------------------------------------------------------

#[component]
fn ContainerBandHeader(
    root: String,
    is_org: bool,
    active_folder: String,
    #[props(default)] visibility: String,
    has_git_repo: bool,
    in_git_init: bool,
    #[props(default)] on_root_list: Option<EventHandler<()>>,
    on_folder: EventHandler<String>,
    on_enter_container: EventHandler<()>,
    on_enter_git: EventHandler<()>,
    children: Element,
) -> Element {
    let clean_active = active_folder.trim_matches('/').to_owned();
    let segs: Vec<String> = split_ns(&clean_active)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let is_folder = !segs.is_empty();
    let icon_name = if is_folder {
        "folder-open"
    } else if is_org {
        "org"
    } else {
        "user"
    };
    let container_label = if is_folder {
        "Folder"
    } else if is_org {
        "Org"
    } else {
        "Profile"
    };
    let root_href = folder_href(&root, is_org, "");
    let show_vis = !is_folder && !visibility.is_empty() && visibility != "public";

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: icon_name.to_owned(), size: 18 }
                        if is_org && let Some(go_orgs) = on_root_list {
                            a {
                                class: "repo-owner",
                                href: "/orgs",
                                onclick: move |e| {
                                    e.prevent_default();
                                    go_orgs.call(());
                                },
                                "Organizations"
                            }
                            span { class: "repo-sep", aria_hidden: "true", "/" }
                        }
                        if segs.is_empty() {
                            span { class: "repo-name", "{root}" }
                        } else {
                            a {
                                class: "repo-owner",
                                href: "{root_href}",
                                onclick: move |e| {
                                    e.prevent_default();
                                    on_folder.call(String::new());
                                },
                                "{root}"
                            }
                            for (idx, seg) in segs.iter().enumerate() {
                                span { class: "repo-sep", aria_hidden: "true", "/" }
                                if idx == segs.len() - 1 {
                                    span { class: "repo-name", "{seg}" }
                                } else {
                                    {
                                        let target = segs[..=idx].join("/");
                                        let seg_href = folder_href(&root, is_org, &target);
                                        rsx! {
                                            a {
                                                class: "repo-owner",
                                                href: "{seg_href}",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    on_folder.call(target.clone());
                                                },
                                                "{seg}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if show_vis {
                        div { id: "repo-title-labels",
                            span { class: "repo-label-pill private", "{visibility}" }
                        }
                    }
                }
            }

            div { class: "band-tabs-row",
                {children}
                div { class: "band-tabs-end",
                    div { class: "entity-mode-seg", role: "group", aria_label: "View mode",
                        button {
                            r#type: "button",
                            class: if !in_git_init { "on" } else { "" },
                            aria_pressed: (!in_git_init).to_string(),
                            onclick: move |_| on_enter_container.call(()),
                            Icon { name: icon_name.to_owned(), size: 13 }
                            span { "{container_label}" }
                        }
                        button {
                            r#type: "button",
                            class: if in_git_init { "on" } else { "" },
                            aria_pressed: in_git_init.to_string(),
                            title: if has_git_repo { "Switch to Git repository view" } else { "Initialize Git repository here" },
                            onclick: move |_| on_enter_git.call(()),
                            Icon { name: "repo".to_owned(), size: 13 }
                            span { "Git" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ContainerGitInitPanel(
    container_path: String,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut desc = use_signal(String::new);
    let mut private = use_signal(|| false);
    let mut busy = use_signal(|| false);

    rsx! {
        div { class: "gbox", style: "max-width:680px",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:6px",
                    Icon { name: "repo".to_owned(), size: 15 }
                    strong { "{container_path}.git" }
                }
                span { class: "mute", style: "font-size:var(--site-font-tiny)", "Not initialized" }
            }
            div { class: "gbox-body stack",
                p { class: "mute",
                    "This container does not have a Git repository yet. Initialize "
                    code { "{container_path}.git" }
                    " to host a README, documentation, shared configuration, or code directly at this path."
                }
                if signed_in {
                    div { class: "fields",
                        label { "description" }
                        input {
                            placeholder: "Optional description…",
                            value: "{desc}",
                            oninput: move |e| desc.set(e.value()),
                        }
                    }
                    div { class: "options",
                        label { class: "choice",
                            input {
                                r#type: "radio",
                                name: "init_container_vis",
                                checked: !private(),
                                onchange: move |_| private.set(false),
                            }
                            b { "Public" }
                            span { "visible to everyone" }
                        }
                        label { class: "choice",
                            input {
                                r#type: "radio",
                                name: "init_container_vis",
                                checked: private(),
                                onchange: move |_| private.set(true),
                            }
                            b { "Private" }
                            span { "restricted to collaborators" }
                        }
                    }
                    div { class: "actions",
                        {
                            let target = container_path.clone();
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn primary",
                                    disabled: busy(),
                                    onclick: move |_| {
                                        let path = target.clone();
                                        let client = c.clone();
                                        let d = desc().trim().to_owned();
                                        let priv_flag = private();
                                        busy.set(true);
                                        spawn(async move {
                                            let req = CreateRepoReq {
                                                owner: String::new(),
                                                name: String::new(),
                                                container_path: Some(path.clone()),
                                                description: d,
                                                private: priv_flag,
                                                template: None,
                                                default_branch: Some("main".to_owned()),
                                            };
                                            let mut st = store.read().clone();
                                            match st.create_repo(&client, req).await {
                                                Ok(r) => {
                                                    busy.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                    store.set(st);
                                                    open_repo_action(path, RepoTab::Code, client, store);
                                                }
                                                Err(e) => {
                                                    busy.set(false);
                                                    on_flash.call(Flash::error(e.message));
                                                    store.set(st);
                                                }
                                            }
                                        });
                                    },
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { if busy() { "Initializing…" } else { "Initialize {container_path}.git" } }
                                }
                            }
                        }
                    }
                } else {
                    p { class: "mute", "Sign in to initialize a repository for this container." }
                }
            }
        }
    }
}

#[component]
fn FolderSettingsPanel(
    root: String,
    active_folder: String,
    has_container_repo: bool,
    is_empty: bool,
    on_folder: EventHandler<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let clean_active = active_folder.trim_matches('/').to_owned();
    let full_display = format!("{root}/{clean_active}");
    let mut rename_dst = use_signal(|| clean_active.clone());

    use_effect(use_reactive((&clean_active,), move |(next,)| {
        if *rename_dst.peek() != next {
            rename_dst.set(next);
        }
    }));

    let segs: Vec<String> = split_ns(&clean_active)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let parent_folder = if segs.len() <= 1 {
        String::new()
    } else {
        segs[..segs.len() - 1].join("/")
    };

    rsx! {
        div { class: "stack", style: "max-width:680px",
            div { class: "gbox",
                div { class: "gbox-head",
                    span { class: "inline-actions", style: "gap:6px",
                        Icon { name: "edit".to_owned(), size: 14 }
                        span { "Rename or Move Folder" }
                    }
                    code { "{full_display}" }
                }
                div { class: "gbox-body stack",
                    if has_container_repo {
                        p { class: "mute", style: "font-size:var(--site-font-tiny)",
                            "Attached repository "
                            code { "{full_display}.git" }
                            " will move automatically along with this folder and all child repositories."
                        }
                    }
                    div { class: "fields",
                        label { "new folder path (under {root}/)" }
                        input {
                            value: "{rename_dst}",
                            oninput: move |e| rename_dst.set(e.value()),
                        }
                    }
                    div { class: "actions",
                        {
                            let root_c = root.clone();
                            let src_full = full_display.clone();
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm primary",
                                    onclick: move |_| {
                                        let next = rename_dst().trim().trim_matches('/').to_owned();
                                        if next.is_empty() {
                                            return;
                                        }
                                        let dst_full = format!("{root_c}/{next}");
                                        let client = c.clone();
                                        let src = src_full.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.rename_folder(&client, RenameFolderReq { src, dst: dst_full }).await {
                                                Ok(r) => {
                                                    on_folder.call(next);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Rename folder"
                                }
                            }
                        }
                    }
                }
            }

            div { class: "gbox",
                div { class: "gbox-head",
                    span { class: "inline-actions", style: "gap:6px",
                        Icon { name: "trash".to_owned(), size: 14 }
                        span { "Delete Folder" }
                    }
                }
                div { class: "gbox-body",
                    if is_empty {
                        {
                            let del_path = full_display.clone();
                            let after_del = parent_folder.clone();
                            let c = transport.clone();
                            rsx! {
                                div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap;gap:12px",
                                    span { class: "mute", "This folder is empty and can be removed." }
                                    ConfirmButton {
                                        label: "Delete folder".to_owned(),
                                        class: "small danger".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c.clone();
                                            let p = del_path.clone();
                                            let up = after_del.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.delete_folder(&client, &p).await {
                                                    Ok(r) => {
                                                        on_folder.call(up);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                    }
                                }
                            }
                        }
                    } else {
                        span { class: "mute", "Move or delete all subfolders and child repositories before deleting this folder." }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Namespace Main Pane (shared by ProfilePage & OrgDetailPage)
// ---------------------------------------------------------------------------

#[component]
fn NamespaceMainPane(
    root: String,
    is_org: bool,
    ov: VecoOverview,
    signed_in: bool,
    active_folder: String,
    on_folder: EventHandler<String>,
    mut open_drawer: Signal<Option<String>>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut sort = use_signal(|| "updated".to_owned());
    let mut depth = use_signal(|| "direct".to_owned());

    let mut new_folder_name = use_signal(String::new);
    let mut new_repo_owner = use_signal(|| root.clone());
    let mut new_repo_folder = use_signal(String::new);
    let mut new_repo_name = use_signal(String::new);
    let mut new_repo_desc = use_signal(String::new);
    let mut new_repo_tpl = use_signal(String::new);
    let mut new_repo_branch = use_signal(|| "main".to_owned());
    let mut new_repo_priv = use_signal(|| false);
    let mut container_tree = use_signal(|| Option::<(String, crate::protocol::RepoTreeView)>::None);

    use_effect(use_reactive((&root,), move |(next_root,)| {
        if *new_repo_owner.peek() != next_root {
            new_repo_owner.set(next_root);
        }
    }));

    let root_repos: Vec<&GitRepoSummary> = ov
        .repos
        .iter()
        .filter(|r| super::repo_root_owner(r).eq_ignore_ascii_case(&root))
        .collect();
    let tree = build_folder_tree(&root, &ov.folders, &root_repos);
    let clean_active = active_folder.trim_matches('/').to_owned();
    let cur_node = if clean_active.is_empty() {
        Some(&tree)
    } else {
        find_folder_node(&tree, &clean_active)
    };
    let direct_folders: Vec<FolderNode> = cur_node
        .map(|n| n.children.values().cloned().collect())
        .unwrap_or_default();

    let full_display = if clean_active.is_empty() {
        root.clone()
    } else {
        format!("{root}/{clean_active}")
    };

    let container_repo: Option<&GitRepoSummary> = root_repos
        .iter()
        .copied()
        .find(|r| r.full_name.eq_ignore_ascii_case(&full_display));

    let cr_full = container_repo
        .map(|r| r.full_name.clone())
        .unwrap_or_default();
    let cr_branch = container_repo
        .map(|r| {
            if r.default_branch.trim().is_empty() {
                "main".to_owned()
            } else {
                r.default_branch.clone()
            }
        })
        .unwrap_or_default();
    let tr_readme = transport.clone();
    use_effect(use_reactive(
        (&cr_full, &cr_branch),
        move |(repo_name, br)| {
            if repo_name.is_empty() {
                container_tree.set(None);
                return;
            }
            if container_tree
                .peek()
                .as_ref()
                .is_some_and(|(k, _)| k.eq_ignore_ascii_case(&repo_name))
            {
                return;
            }
            let client = tr_readme.clone();
            spawn(async move {
                let st = store.peek().clone();
                match st.fetch_tree(&client, &repo_name, Some(&br), "").await {
                    Ok(tv) => container_tree.set(Some((repo_name, tv))),
                    Err(_) => container_tree.set(None),
                }
            });
        },
    ));

    let in_scope_all: Vec<&GitRepoSummary> = root_repos
        .iter()
        .copied()
        .filter(|r| {
            if r.full_name.eq_ignore_ascii_case(&full_display) {
                return false;
            }
            if r.is_root_repo {
                return false;
            }
            if clean_active.is_empty() {
                return true;
            }
            let sub = folder_subpath_of(&r.owner).to_ascii_lowercase();
            let tgt = clean_active.to_ascii_lowercase();
            sub == tgt || sub.starts_with(&format!("{tgt}/"))
        })
        .collect();
    let in_scope_direct: Vec<&GitRepoSummary> = root_repos
        .iter()
        .copied()
        .filter(|r| {
            !r.is_root_repo
                && !r.full_name.eq_ignore_ascii_case(&full_display)
                && folder_subpath_of(&r.owner).eq_ignore_ascii_case(&clean_active)
        })
        .collect();

    let direct_folder_repo_paths: std::collections::HashSet<String> = direct_folders
        .iter()
        .filter(|f| f.has_repo)
        .map(|f| format!("{root}/{}", f.path).to_ascii_lowercase())
        .collect();

    let pool = if depth() == "direct" {
        &in_scope_direct
    } else {
        &in_scope_all
    };
    let q_low = query().trim().to_ascii_lowercase();
    let mut shown: Vec<&GitRepoSummary> = pool
        .iter()
        .copied()
        .filter(|r| {
            if q_low.is_empty()
                && direct_folder_repo_paths.contains(&r.full_name.to_ascii_lowercase())
            {
                return false;
            }
            q_low.is_empty()
                || r.full_name.to_ascii_lowercase().contains(&q_low)
                || r.description.to_ascii_lowercase().contains(&q_low)
                || r.topics
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&q_low))
        })
        .collect();
    match sort().as_str() {
        "stars" => shown.sort_by_key(|a| std::cmp::Reverse(a.stars)),
        "name" => shown.sort_by(|a, b| a.full_name.cmp(&b.full_name)),
        _ => shown.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
    }

    let mut owner_opts: Vec<String> = vec![root.clone()];
    for o in &ov.orgs {
        if !owner_opts.contains(&o.name) {
            owner_opts.push(o.name.clone());
        }
    }

    let drawer_now = open_drawer();

    rsx! {
        // Drawers for New Folder / New Repo
        if signed_in && drawer_now.as_deref() == Some("folder") {
            div { class: "ns-drawer",
                div { class: "ns-drawer-head",
                    span {
                        Icon { name: "folder".to_owned(), size: 14 }
                        " New folder in "
                        code { "{full_display}/" }
                    }
                    button {
                        r#type: "button",
                        class: "ns-icon-btn",
                        aria_label: "Close form",
                        onclick: move |_| open_drawer.set(None),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "stack",
                    div { class: "fields",
                        label { "folder path" }
                        input {
                            placeholder: "e.g. infra/nix",
                            value: "{new_folder_name}",
                            oninput: move |e| new_folder_name.set(e.value()),
                        }
                    }
                    div { class: "actions",
                        {
                            let base = full_display.clone();
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    onclick: move |_| {
                                        let seg = new_folder_name().trim().trim_matches('/').to_owned();
                                        if seg.is_empty() {
                                            return;
                                        }
                                        let path = format!("{base}/{seg}");
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_folder(&client, CreateFolderReq { path }).await {
                                                Ok(r) => {
                                                    new_folder_name.set(String::new());
                                                    open_drawer.set(None);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create folder"
                                }
                            }
                        }
                    }
                }
            }
        }

        if signed_in && drawer_now.as_deref() == Some("repo") {
            div { class: "ns-drawer",
                div { class: "ns-drawer-head",
                    span {
                        Icon { name: "plus".to_owned(), size: 14 }
                        " New repository in "
                        code { "{full_display}/" }
                    }
                    button {
                        r#type: "button",
                        class: "ns-icon-btn",
                        aria_label: "Close form",
                        onclick: move |_| open_drawer.set(None),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "stack",
                    div { class: "fields",
                        label { "owner" }
                        select {
                            value: "{new_repo_owner}",
                            onchange: move |e| new_repo_owner.set(e.value()),
                            for o in &owner_opts {
                                option { value: "{o}", "{o}" }
                            }
                        }
                        label { "folder path (optional)" }
                        input {
                            placeholder: "infra/nix",
                            value: "{new_repo_folder}",
                            oninput: move |e| new_repo_folder.set(e.value()),
                        }
                        label { "repository name" }
                        input {
                            placeholder: "my-tool",
                            value: "{new_repo_name}",
                            oninput: move |e| new_repo_name.set(e.value()),
                        }
                        label { "description" }
                        input {
                            placeholder: "Short description",
                            value: "{new_repo_desc}",
                            oninput: move |e| new_repo_desc.set(e.value()),
                        }
                        label { "template repository (optional)" }
                        select {
                            value: "{new_repo_tpl}",
                            onchange: move |e| new_repo_tpl.set(e.value()),
                            option { value: "", "None (empty repository)" }
                            for (marked,label) in [(true,"Templates"),(false,"Other repositories")]{
                                if ov.repos.iter().any(|r|r.is_template==marked){
                                    optgroup{label,
                                        for r in ov.repos.iter().filter(|r|r.is_template==marked){
                                            option { value: "{r.full_name}", "{r.full_name}" }
                                        }
                                    }
                                }
                            }
                        }
                        label { "default branch" }
                        input {
                            placeholder: "main",
                            value: "{new_repo_branch}",
                            oninput: move |e| new_repo_branch.set(e.value()),
                        }
                    }
                    div { class: "options",
                        label { class: "choice",
                            input {
                                r#type: "radio",
                                name: "ns_priv",
                                checked: !new_repo_priv(),
                                onchange: move |_| new_repo_priv.set(false),
                            }
                            b { "Public" }
                            span { "visible to everyone, eligible for mirrors and Radicle" }
                        }
                        label { class: "choice",
                            input {
                                r#type: "radio",
                                name: "ns_priv",
                                checked: new_repo_priv(),
                                onchange: move |_| new_repo_priv.set(true),
                            }
                            b { "Private" }
                            span { "restricted to signed-in collaborators" }
                        }
                    }
                    div { class: "actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    onclick: move |_| {
                                        let folder = new_repo_folder().trim().trim_matches('/').to_owned();
                                        let owner = if folder.is_empty() {
                                            new_repo_owner()
                                        } else {
                                            format!("{}/{folder}", new_repo_owner())
                                        };
                                        let req = CreateRepoReq {
                                            owner,
                                            name: new_repo_name().trim().to_owned(),
                                            container_path: None,
                                            description: new_repo_desc().trim().to_owned(),
                                            private: new_repo_priv(),
                                            template: Some(new_repo_tpl().trim().to_owned())
                                                .filter(|s| !s.is_empty()),
                                            default_branch: Some(
                                                new_repo_branch().trim().to_owned(),
                                            )
                                            .filter(|s| !s.is_empty()),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_repo(&client, req).await {
                                                Ok(r) => {
                                                    new_repo_name.set(String::new());
                                                    new_repo_desc.set(String::new());
                                                    open_drawer.set(None);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create repository"
                                }
                            }
                        }
                    }
                }
            }
        }

        // Filter, Sort & Create Toolbar
        div { class: "toolbar ns-toolbar",
            halo_plugin::kit::FilterField {
                placeholder: "Filter repositories in {full_display}…",
                value: "{query}",
                on_filter: move |value| query.set(value),
            }
            div { class: "inline ghost-selects", style: "gap:var(--s2);flex-wrap:wrap",
                if !direct_folders.is_empty() {
                    div { class: "seg ns-depth-seg", role: "group",
                        button {
                            r#type: "button",
                            class: if depth() == "direct" { "on" } else { "" },
                            onclick: move |_| depth.set("direct".to_owned()),
                            "Here "
                            span { class: "ns-seg-n", "{in_scope_direct.len()}" }
                        }
                        button {
                            r#type: "button",
                            class: if depth() == "all" { "on" } else { "" },
                            onclick: move |_| depth.set("all".to_owned()),
                            "All "
                            span { class: "ns-seg-n", "{in_scope_all.len()}" }
                        }
                    }
                }
                select {
                    aria_label: "Sort repositories",
                    value: "{sort}",
                    onchange: move |e| sort.set(e.value()),
                    option { value: "updated", "Sort: Updated" }
                    option { value: "stars", "Sort: Stars" }
                    option { value: "name", "Sort: Name" }
                }
                if signed_in {
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| open_drawer.set(Some("folder".to_owned())),
                        Icon { name: "folder".to_owned(), size: 14 }
                        span { "New folder" }
                    }
                    {
                        let cf = clean_active.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "gbtn sm primary",
                                onclick: move |_| {
                                    new_repo_folder.set(cf.clone());
                                    open_drawer.set(Some("repo".to_owned()));
                                },
                                Icon { name: "plus".to_owned(), size: 14 }
                                span { "New repo" }
                            }
                        }
                    }
                }
            }
        }

        // Subfolder quick-jump cards
        if !direct_folders.is_empty() && q_low.is_empty() {
            div { class: "ns-subgrid", aria_label: "Subfolders",
                for child in &direct_folders {
                    {
                        let cpath = child.path.clone();
                        let child_repo_full = format!("{root}/{cpath}");
                        let child_has_repo = child.has_repo;
                        let sub_n = child.children.len();
                        let mut meta = format!(
                            "{} {}",
                            child.repo_count,
                            if child.repo_count == 1 { "repo" } else { "repos" }
                        );
                        if sub_n > 0 {
                            meta.push_str(&format!(
                                " · {} {}",
                                sub_n,
                                if sub_n == 1 { "folder" } else { "folders" }
                            ));
                        }
                        let sub_href = folder_href(&root, is_org, &cpath);
                        let tr_sub = transport.clone();
                        rsx! {
                            a {
                                class: "ns-subcard",
                                href: "{sub_href}",
                                onclick: move |e| {
                                    e.prevent_default();
                                    on_folder.call(cpath.clone());
                                },
                                span { class: "ns-subcard-icon", {file_icon(&child.name, true)} }
                                span { class: "ns-subcard-body",
                                    strong { class: "ns-subcard-name",
                                        "{child.name}"
                                        if child_has_repo {
                                            span { class: "tag", style: "margin-left:6px;font-size:10px", ".git" }
                                        }
                                    }
                                    span { class: "ns-subcard-meta", "{meta}" }
                                }
                                if child_has_repo {
                                    button {
                                        r#type: "button",
                                        class: "blob-icon-btn",
                                        title: "Open repository {child_repo_full}.git",
                                        onclick: move |ev| {
                                            ev.prevent_default();
                                            ev.stop_propagation();
                                            open_repo_action(child_repo_full.clone(), RepoTab::Code, tr_sub.clone(), store);
                                        },
                                        Icon { name: "repo".to_owned(), size: 13 }
                                    }
                                }
                                Icon { name: "chevron-right".to_owned(), size: 13, class: "ns-subcard-chev".to_owned() }
                            }
                        }
                    }
                }
            }
        }

        if shown.is_empty() {
            if direct_folders.is_empty() {
                div { class: "gbox",
                    EmptyState {
                        icon: "repo",
                        title: if !q_low.is_empty() { "No matching repositories" } else { "No visible repositories" },
                        hint: if !q_low.is_empty() { "Try a different search in {full_display}." } else { "There are no repositories to show in {full_display} yet." },
                    }
                }
            }
        } else {
            div { class: "gbox ns-repo-box",
                div { class: "flex-list",
                    for r in shown {
                        {render_repo_flex_row(r, true, &clean_active, transport.clone(), store)}
                    }
                }
            }
        }

        if let Some(cr) = container_repo
            && let Some((loaded_for, tv)) = container_tree()
            && loaded_for.eq_ignore_ascii_case(&cr.full_name)
            && let Some(html) = tv.readme_html
        {
            section { class: "readme-box gbox", style: "margin-top:var(--s4)", aria_label: "Container README",
                div { class: "readme-head",
                    span { class: "inline-actions", style: "gap:6px;padding:var(--s2) var(--s3)",
                        Icon { name: "book".to_owned(), size: 14 }
                        strong { "{tv.readme_name.as_deref().unwrap_or(\"README.md\")}" }
                    }
                }
                article {
                    class: "readme-body prose",
                    onmounted: move |_| halo_plugin::kit::document_mounted(),
                    dangerous_inner_html: "{html}"
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Profile Page (.profile-layout: rail + folder tree + tabs + namespace browser)
// ---------------------------------------------------------------------------

#[component]
pub fn ProfilePage(
    username: String,
    #[props(default)] folder: Option<String>,
    initial_sub: ReadSignal<String>,
    signed_in: bool,
    transport: BrowserTransport,
    store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tab = use_signal(|| initial_sub.peek().clone());
    let mut active_folder = use_signal(|| folder.clone().unwrap_or_default());
    let mut git_init_mode = use_signal(|| false);
    let mut tree_open = use_signal(|| false);
    let mut tree_filter = use_signal(String::new);
    let mut open_drawer = use_signal(|| Option::<String>::None);
    let mut hm_loaded_for = use_signal(String::new);
    let nav = try_use_context::<NavSection>();

    use_effect(use_reactive((&folder,), move |(next_folder,)| {
        let next = next_folder.unwrap_or_default();
        if *active_folder.peek() != next {
            active_folder.set(next);
            git_init_mode.set(false);
        }
    }));

    use_effect(move || {
        let next = initial_sub();
        if tab.peek().as_str() != next.as_str() {
            tab.set(next);
            git_init_mode.set(false);
        }
    });

    {
        let uname_hm = username.clone();
        let tr_hm = transport.clone();
        let mut st_hm = store;
        use_effect(move || {
            if hm_loaded_for.peek().as_str() == uname_hm.as_str() {
                return;
            }
            hm_loaded_for.set(uname_hm.clone());
            let client = tr_hm.clone();
            let owner = uname_hm.clone();
            spawn(async move {
                let mut st = st_hm.read().clone();
                st.load_global_heatmap(&client, Some(&owner)).await;
                st_hm.write().global_heatmap = st.global_heatmap;
            });
        });
    }

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading profile…" } } };
    };

    let user = ov
        .users
        .iter()
        .find(|u| u.username.eq_ignore_ascii_case(&username))
        .cloned()
        .unwrap_or_else(|| GitUserSummary {
            username: username.clone(),
            ..Default::default()
        });

    let user_repos: Vec<&GitRepoSummary> = ov
        .repos
        .iter()
        .filter(|r| super::repo_root_owner(r).eq_ignore_ascii_case(&user.username))
        .collect();
    let mut public_repos: Vec<_> = user_repos.iter().filter(|r| !r.private).collect();
    public_repos.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut starred_repos: Vec<&GitRepoSummary> = ov.repos.iter().filter(|r| r.starred).collect();
    starred_repos.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let user_orgs: Vec<&GitOrgSummary> = ov
        .orgs
        .iter()
        .filter(|o| {
            o.members
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&user.username))
        })
        .collect();

    let tree = build_folder_tree(&user.username, &ov.folders, &user_repos);
    let total_folders = count_folders(&tree);
    let clean_active = active_folder().trim_matches('/').to_owned();
    let is_folder = !clean_active.is_empty();
    let full_display = if is_folder {
        format!("{}/{clean_active}", user.username)
    } else {
        user.username.clone()
    };
    let cur_node = if is_folder {
        find_folder_node(&tree, &clean_active)
    } else {
        Some(&tree)
    };
    let folder_is_empty =
        is_folder && cur_node.is_some_and(|n| n.repo_count == 0 && n.children.is_empty());
    let has_container_repo = user_repos
        .iter()
        .any(|r| r.full_name.eq_ignore_ascii_case(&full_display));
    let avatar_ch = user
        .full_name
        .chars()
        .next()
        .or_else(|| user.username.chars().next())
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();

    let uname_hdr = user.username.clone();
    let full_git = full_display.clone();
    let tr_git = transport.clone();

    rsx! {
        ContainerBandHeader {
            root: user.username.clone(),
            is_org: false,
            active_folder: clean_active.clone(),
            has_git_repo: has_container_repo,
            in_git_init: git_init_mode(),
            on_folder: move |p: String| {
                git_init_mode.set(false);
                active_folder.set(p.clone());
                if (!p.is_empty() && !matches!(tab().as_str(), "repos" | "tokens" | "settings"))
                    || (p.is_empty() && tab() == "settings")
                {
                    tab.set("repos".to_owned());
                }
                page.set(VecoPage::User {
                    username: uname_hdr.clone(),
                    folder: normalize_folder(Some(&p)),
                });
            },
            on_enter_container: move |_| git_init_mode.set(false),
            on_enter_git: move |_| {
                if has_container_repo {
                    open_repo_action(full_git.clone(), RepoTab::Code, tr_git.clone(), store);
                } else {
                    git_init_mode.set(true);
                }
            },
            nav { class: "tabs", aria_label: if is_folder { "Folder navigation" } else { "Profile navigation" },
                if is_folder {
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "repos" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("repos".to_owned());
                        },
                        Icon { name: "folder-open".to_owned(), size: 15 }
                        span { class: "label", "Contents" }
                        span { class: "count", "{cur_node.map(|n| n.repo_count).unwrap_or(0)}" }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "tokens" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("tokens".to_owned());
                            },
                            Icon { name: "key".to_owned(), size: 15 }
                            span { class: "label", "Access Tokens" }
                        }
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "settings" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("settings".to_owned());
                            },
                            Icon { name: "settings".to_owned(), size: 15 }
                            span { class: "label", "Settings" }
                        }
                    }
                } else {
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "repos" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("repos".to_owned());
                        },
                        Icon { name: "repo".to_owned(), size: 15 }
                        span { class: "label", "Repositories" }
                        span { class: "count", "{user_repos.iter().filter(|r| !r.is_root_repo).count()}" }
                    }
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "activity" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("activity".to_owned());
                        },
                        Icon { name: "activity".to_owned(), size: 15 }
                        span { class: "label", "Activity" }
                    }
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "stars" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("stars".to_owned());
                        },
                        Icon { name: "star".to_owned(), size: 15 }
                        span { class: "label", "Stars" }
                        span { class: "count", "{starred_repos.len()}" }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "tokens" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("tokens".to_owned());
                            },
                            Icon { name: "key".to_owned(), size: 15 }
                            span { class: "label", "Access Tokens" }
                        }
                    }
                }
            }
        }

        if git_init_mode() {
            ContainerGitInitPanel {
                container_path: full_display.clone(),
                signed_in,
                transport: transport.clone(),
                store,
                on_flash,
            }
        } else {
        div { class: "profile-layout",
            div { class: "profile-rail",
                aside { class: "profile-card",
                    div { class: "profile-avatar-wrap",
                        div { class: "profile-avatar", "{avatar_ch}" }
                    }
                    div { class: "profile-identity",
                        h2 { class: "profile-name", "{user.username}" }
                        if !user.full_name.is_empty() && user.full_name != user.username {
                            div { class: "profile-handle", "{user.full_name}" }
                        }
                        if !user.bio.is_empty() {
                            p { class: "profile-bio", "{user.bio}" }
                        }
                        div { class: "profile-counts mute",
                            Icon { name: "repo".to_owned(), size: 13 }
                            span { if user_repos.len() == 1 { "1 repository" } else { "{user_repos.len()} repositories" } }
                            Icon { name: "folder".to_owned(), size: 13 }
                            span { if total_folders == 1 { "1 folder" } else { "{total_folders} folders" } }
                        }
                    }
                    div { class: "profile-divider-list",
                        if !user.location.is_empty() {
                            div { class: "profile-meta-row",
                                Icon { name: "pin".to_owned(), size: 14 }
                                span { "{user.location}" }
                            }
                        }
                        if !user.website.is_empty() {
                            div { class: "profile-meta-row",
                                Icon { name: "link".to_owned(), size: 14 }
                                a { href: "{user.website}", target: "_blank", rel: "noreferrer noopener", "{user.website}" }
                            }
                        }
                        if let Some(did) = &user.radicle_did {
                            {
                                let did_copy = did.clone();
                                rsx! {
                                    div { id: "radicle-profile-row", class: "profile-meta-row",
                                        button {
                                            r#type: "button",
                                            class: "profile-copy-row",
                                            title: "Copy {did}",
                                            onclick: move |_| {
                                                copy_with_feedback(&did_copy, on_flash, "Radicle DID copied");
                                            },
                                            Icon { name: "broadcast".to_owned(), size: 14 }
                                            span { "Radicle {short_did(did)}" }
                                        }
                                    }
                                }
                            }
                        }
                        if !user.created_at.is_empty() {
                            div { class: "profile-meta-row",
                                Icon { name: "calendar".to_owned(), size: 14 }
                                span { "Joined on {fmt_when(&user.created_at).chars().take(10).collect::<String>()}" }
                            }
                        }
                    }
                    if !user_orgs.is_empty() {
                        div { class: "profile-meta",
                            div { class: "profile-orgs-row",
                                for o in user_orgs {
                                    {
                                        let oname = o.name.clone();
                                        let ohref = format!("/org/{}", encode_segment(&o.name));
                                        let ch = o.name.chars().next().unwrap_or('O').to_ascii_uppercase().to_string();
                                        rsx! {
                                            a {
                                                class: "profile-org-tile",
                                                href: "{ohref}",
                                                title: "{o.name}",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    if let Some(n) = nav {
                                                        n.select("orgs");
                                                    }
                                                    page.set(VecoPage::Org {
                                                        org: oname.clone(),
                                                        folder: None,
                                                    });
                                                },
                                                "{ch}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if tab() == "repos" {
                    aside { class: "ns-tree-panel ns-tree-side", aria_label: "Folder explorer",
                        div { class: "ns-tree-head",
                            halo_plugin::kit::TreeToggle { expanded: tree_open, label: "Folders", current: active_folder() }
                            span { class: "ns-tree-title",
                                Icon { name: "folder".to_owned(), size: 14 }
                                span { "Folders" }
                                if total_folders > 0 {
                                    span { class: "ns-tree-badge", "{total_folders}" }
                                }
                            }
                            if signed_in {
                                button {
                                    r#type: "button",
                                    class: "ns-icon-btn",
                                    aria_label: "New folder",
                                    title: "New folder",
                                    onclick: move |_| open_drawer.set(Some("folder".to_owned())),
                                    Icon { name: "plus".to_owned(), size: 14 }
                                }
                            }
                        }
                        if total_folders >= 2 {
                            input {
                                r#type: "search",
                                class: "ns-tree-filter",
                                aria_label: "Filter folders",
                                placeholder: "Filter folders…",
                                value: "{tree_filter}",
                                oninput: move |e| tree_filter.set(e.value()),
                            }
                        }
                        nav { class: "ns-tree-list", aria_label: "Namespace folders",
                            div {
                                class: if active_folder().is_empty() { "ns-tree-row ns-tree-leaf ns-tree-root on" } else { "ns-tree-row ns-tree-leaf ns-tree-root" },
                                span { class: "ns-tree-spacer", aria_hidden: "true" }
                                {
                                    let uname_root = user.username.clone();
                                    let root_href = folder_href(&user.username, false, "");
                                    rsx! {
                                        a {
                                            class: "ns-tree-link",
                                            href: "{root_href}",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                tree_open.set(false);
                                                active_folder.set(String::new());
                                                page.set(VecoPage::User {
                                                    username: uname_root.clone(),
                                                    folder: None,
                                                });
                                            },
                                            Icon { name: "repo".to_owned(), size: 14 }
                                            span { "All repositories" }
                                        }
                                    }
                                }
                                span { class: "ns-tree-cnt", "{tree.repo_count}" }
                            }
                            if tree.children.is_empty() {
                                div { class: "ns-tree-empty mute", "No subfolders yet" }
                            } else {
                                {
                                    let uname_tree = user.username.clone();
                                    render_folder_nodes(
                                        &user.username,
                                        false,
                                        &tree,
                                        &active_folder(),
                                        &tree_filter(),
                                        0,
                                        EventHandler::new(move |p: String| {
                                            tree_open.set(false);
                                            active_folder.set(p.clone());
                                            page.set(VecoPage::User {
                                                username: uname_tree.clone(),
                                                folder: normalize_folder(Some(&p)),
                                            });
                                        }),
                                    )
                                }
                            }
                        }
                    }
                }
            }

            div { class: "profile-main",
                if tab() == "tokens" && signed_in {
                    ScopedTokensPanel {
                        scope_kind: if is_folder { "Folder".to_owned() } else { "User".to_owned() },
                        target_pattern: format!("{full_display}/*"),
                        editable_pattern: true,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                } else if tab() == "settings" && signed_in && is_folder {
                    {
                        let uname_set = user.username.clone();
                        rsx! {
                            FolderSettingsPanel {
                                root: user.username.clone(),
                                active_folder: clean_active.clone(),
                                has_container_repo,
                                is_empty: folder_is_empty,
                                on_folder: move |p: String| {
                                    active_folder.set(p.clone());
                                    if p.is_empty() {
                                        tab.set("repos".to_owned());
                                    }
                                    page.set(VecoPage::User {
                                        username: uname_set.clone(),
                                        folder: normalize_folder(Some(&p)),
                                    });
                                },
                                transport: transport.clone(),
                                store,
                                on_flash,
                            }
                        }
                    }
                } else if tab() == "stars" {
                    if starred_repos.is_empty() {
                        div { class: "gbox", EmptyState { icon: "star", title: "No starred repositories yet", hint: "Star a repository to find it here." } }
                    } else {
                        div { class: "gbox ns-repo-box",
                            div { class: "flex-list",
                                for r in starred_repos {
                                    {render_repo_flex_row(r, false, "", transport.clone(), store)}
                                }
                            }
                        }
                    }
                } else if tab() == "activity" {
                    for name in [&username]{super::workspace::discovery::ContributionProfile{key:"{name}",user:name.clone()}}
                    if let Some(daily) = current.global_heatmap.data() {
                        visuals::ContributionHeatmapCard {
                            title: format!("{}'s contributions (last 52 weeks)", user.username),
                            daily: daily.clone(),
                            total_commits: None,
                            current_streak: None,
                            longest_streak: None,
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions",
                                Icon { name: "activity".to_owned(), size: 15 }
                                span { "Public repositories ({public_repos.len()})" }
                            }
                        }
                        if public_repos.is_empty() {
                            div { class: "gbox-body empty", "No public repositories." }
                        } else {
                            div { class: "activity-list",
                                for r in public_repos.iter().take(20) {
                                    {
                                        let full = r.full_name.clone();
                                        let t = transport.clone();
                                        rsx! {
                                            div { class: "activity-item",
                                                span { class: "activity-avatar", "{avatar_ch}" }
                                                div { class: "activity-body",
                                                    div { class: "inline-actions", style: "gap:5px",
                                                        strong { "{user.username}" }
                                                        span { class: "mute", "updated" }
                                                        a {
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                open_repo_action(full.clone(), RepoTab::Code, t.clone(), store);
                                                            },
                                                            "{r.full_name}"
                                                        }
                                                    }
                                                    if !r.description.is_empty() {
                                                        div { class: "mute", "{r.description}" }
                                                    }
                                                }
                                                span { class: "activity-time", "{rel_time(&r.updated_at)}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    {
                        let uname_pane = user.username.clone();
                        rsx! {
                            NamespaceMainPane {
                                root: user.username,
                                is_org: false,
                                ov: ov.clone(),
                                signed_in,
                                active_folder: active_folder(),
                                on_folder: move |p: String| {
                                    active_folder.set(p.clone());
                                    page.set(VecoPage::User {
                                        username: uname_pane.clone(),
                                        folder: normalize_folder(Some(&p)),
                                    });
                                },
                                open_drawer,
                                transport,
                                store,
                                on_flash,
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
// Explore Page (01 EXPLORE: Repositories + Workspace Pulse + Live Activity + Workspace sub-tabs)
// ---------------------------------------------------------------------------

#[component]
pub fn ExplorePage(
    initial_sub: ReadSignal<String>,
    auto_open_new: ReadSignal<bool>,
    nav_seq: ReadSignal<u64>,
    signed_in: bool,
    current_user: Option<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| initial_sub.peek().clone());
    let mut query = use_signal(String::new);
    let mut kind = use_signal(|| "all".to_owned());
    let mut sort = use_signal(|| "updated".to_owned());
    let mut show_new_repo = use_signal(|| *auto_open_new.peek());

    let mut nr_owner = use_signal(|| current_user.clone().unwrap_or_default());
    let mut nr_folder = use_signal(String::new);
    let mut nr_name = use_signal(String::new);
    let mut nr_desc = use_signal(String::new);
    let mut nr_tpl = use_signal(String::new);
    let mut nr_branch = use_signal(|| "main".to_owned());
    let mut nr_priv = use_signal(|| false);

    use_effect(move || {
        let _seq = nav_seq();
        let next_sub = initial_sub();
        let auto = auto_open_new();
        if sub.peek().as_str() != next_sub.as_str() {
            sub.set(next_sub);
        }
        if auto {
            sub.set("repos".to_owned());
            show_new_repo.set(true);
        }
    });

    let cu_eff = current_user.clone();
    use_effect(move || {
        if nr_owner.peek().is_empty() {
            if let Some(u) = &cu_eff {
                nr_owner.set(u.clone());
            } else if let Some(first_org) = store
                .read()
                .overview
                .data()
                .and_then(|o| o.orgs.first())
                .map(|o| o.name.clone())
            {
                nr_owner.set(first_org);
            }
        }
    });

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return match current.overview {
            LoadState::Error(e) => {
                rsx! { div { class: "gbox", div { class: "gbox-body empty", "{e.message}" } } }
            }
            _ => {
                rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading repositories…" } } }
            }
        };
    };

    let repos = &ov.repos;
    let orgs = &ov.orgs;
    let mirrored_n = repos.iter().filter(|r| !r.mirrors.is_empty()).count();
    let radicle_n = repos
        .iter()
        .filter(|r| !r.private && r.radicle_published)
        .count();
    let private_n = repos.iter().filter(|r| r.private).count();

    let mut owners: Vec<String> = Vec::new();
    if let Some(u) = &current_user {
        owners.push(u.clone());
    }
    for o in orgs {
        if !owners.contains(&o.name) {
            owners.push(o.name.clone());
        }
    }

    let q_low = query().trim().to_ascii_lowercase();
    let mut filtered_repos: Vec<&GitRepoSummary> = repos
        .iter()
        .filter(|r| {
            if kind() == "mirrored" && r.mirrors.is_empty() {
                return false;
            }
            if kind() == "radicle" && (r.private || !r.radicle_published) {
                return false;
            }
            if kind() == "private" && !r.private {
                return false;
            }
            if !q_low.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    r.full_name,
                    r.description,
                    r.topics.join(" "),
                    r.radicle_rid.as_deref().unwrap_or("")
                )
                .to_ascii_lowercase();
                if !hay.contains(&q_low) {
                    return false;
                }
            }
            true
        })
        .collect();
    match sort().as_str() {
        "stars" => filtered_repos.sort_by_key(|a| std::cmp::Reverse(a.stars)),
        "name" => filtered_repos.sort_by(|a, b| a.full_name.cmp(&b.full_name)),
        _ => filtered_repos.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
    }

    let all_repo_names: Vec<String> = repos.iter().map(|r| r.full_name.clone()).collect();
    let viewer = current_user.clone().unwrap_or_default();
    let active_sub = if !signed_in && sub() != "activity" {
        "repos".to_owned()
    } else {
        sub()
    };

    let repo_column = rsx! {
        div { class: "toolbar",
            halo_plugin::kit::FilterField {
                placeholder: "Search repos…",
                value: "{query}",
                on_filter: move |value| query.set(value),
            }
            div { class: "inline ghost-selects",
                select {
                    aria_label: "Filter repositories",
                    value: "{kind}",
                    onchange: move |e| kind.set(e.value()),
                    option { value: "all", "Filter ({repos.len()})" }
                    option { value: "mirrored", "Mirrored ({mirrored_n})" }
                    option { value: "radicle", "Radicle ({radicle_n})" }
                    if signed_in {
                        option { value: "private", "Private ({private_n})" }
                    }
                }
                select {
                    aria_label: "Sort repositories",
                    value: "{sort}",
                    onchange: move |e| sort.set(e.value()),
                    option { value: "updated", "Sort: Updated" }
                    option { value: "stars", "Sort: Stars" }
                    option { value: "name", "Sort: Name" }
                }
            }
            if signed_in {
                button {
                    r#type: "button",
                    class: "gbtn sm primary",
                    onclick: move |_| show_new_repo.set(!show_new_repo()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New repository" }
                }
            }
        }

        if signed_in && show_new_repo() {
            div { class: "ns-drawer",
                div { class: "ns-drawer-head",
                    span { Icon { name: "plus".to_owned(), size: 14 } " New repository" }
                    button {
                        r#type: "button",
                        class: "ns-icon-btn",
                        aria_label: "Close form",
                        onclick: move |_| show_new_repo.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "stack",
                    div { class: "fields",
                        label { "owner" }
                        select {
                            value: "{nr_owner}",
                            onchange: move |e| nr_owner.set(e.value()),
                            for o in &owners {
                                option { value: "{o}", "{o}" }
                            }
                        }
                        label { "folder path (optional)" }
                        input { placeholder: "infra/nix", value: "{nr_folder}", oninput: move |e| nr_folder.set(e.value()) }
                        label { "repository name" }
                        input { placeholder: "my-tool", value: "{nr_name}", oninput: move |e| nr_name.set(e.value()) }
                        label { "description" }
                        input { placeholder: "Short description", value: "{nr_desc}", oninput: move |e| nr_desc.set(e.value()) }
                        label { "template repository (optional)" }
                        select {
                            value: "{nr_tpl}",
                            onchange: move |e| nr_tpl.set(e.value()),
                            option { value: "", "None (empty repository)" }
                            for (marked, label) in [(true, "Templates"), (false, "Other repositories")] {
                                if repos.iter().any(|r| r.is_template == marked) {
                                    optgroup { label,
                                        for r in repos.iter().filter(|r| r.is_template == marked) {
                                            option { value: "{r.full_name}", "{r.full_name}" }
                                        }
                                    }
                                }
                            }
                        }
                        label { "default branch" }
                        input { placeholder: "main", value: "{nr_branch}", oninput: move |e| nr_branch.set(e.value()) }
                    }
                    div { class: "options",
                        label { class: "choice",
                            input { r#type: "radio", name: "ex_priv", checked: !nr_priv(), onchange: move |_| nr_priv.set(false) }
                            b { "Public" }
                            span { "visible to everyone, eligible for GitHub two-way mirror and Radicle publishing" }
                        }
                        label { class: "choice",
                            input { r#type: "radio", name: "ex_priv", checked: nr_priv(), onchange: move |_| nr_priv.set(true) }
                            b { "Private" }
                            span { "restricted to signed-in collaborators; never mirrored or published to Radicle" }
                        }
                    }
                    div { class: "actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    onclick: move |_| {
                                        let folder = nr_folder().trim().trim_matches('/').to_owned();
                                        let owner = if folder.is_empty() {
                                            nr_owner()
                                        } else {
                                            format!("{}/{folder}", nr_owner())
                                        };
                                        let req = CreateRepoReq {
                                            owner,
                                            name: nr_name().trim().to_owned(),
                                            container_path: None,
                                            description: nr_desc().trim().to_owned(),
                                            private: nr_priv(),
                                            template: Some(nr_tpl().trim().to_owned())
                                                .filter(|s| !s.is_empty()),
                                            default_branch: Some(
                                                nr_branch().trim().to_owned(),
                                            )
                                            .filter(|s| !s.is_empty()),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_repo(&client, req).await {
                                                Ok(r) => {
                                                    nr_name.set(String::new());
                                                    nr_desc.set(String::new());
                                                    show_new_repo.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create repository"
                                }
                            }
                        }
                    }
                }
            }
        }

        if filtered_repos.is_empty() {
            div { class: "gbox", EmptyState { icon: "repo", title: "No matching repositories" } }
        } else {
            div { class: "gbox ns-repo-box",
                div { class: "flex-list",
                    for r in filtered_repos {
                        {render_repo_flex_row(r, false, "", transport.clone(), store)}
                    }
                }
            }
        }
    };

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "repo".to_owned(), size: 18 }
                        span { class: "repo-name", "Explore" }
                    }
                    div { id: "repo-title-labels",
                        span { class: "repo-label-pill",
                            if repos.len() == 1 { "1 repository" } else { "{repos.len()} repositories" }
                        }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "Explore sections",
                    button {
                        r#type: "button",
                        class: if active_sub == "repos" { "on" } else { "" },
                        onclick: move |_| sub.set("repos".to_owned()),
                        Icon { name: "repo".to_owned(), size: 15 }
                        span { class: "label", "Repositories" }
                        span { class: "count", "{repos.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: if active_sub == "activity" { "on" } else { "" },
                        onclick: move |_| sub.set("activity".to_owned()),
                        Icon { name: "activity".to_owned(), size: 15 }
                        span { class: "label", "Live Activity" }
                    }
                    if signed_in {
                        for (id, label, icon) in [
                            ("inbox", "Inbox", "comment"),
                            ("reviews", "Reviews", "pr"),
                            ("discover", "Discover", "globe"),
                            ("library", "Saved", "star"),
                            ("snippets", "Snippets", "code"),
                            ("projects", "Projects", "folder"),
                        ] {
                            button {
                                r#type: "button",
                                class: if active_sub == id { "on" } else { "" },
                                onclick: move |_| sub.set(id.to_owned()),
                                Icon { name: icon.to_owned(), size: 15 }
                                span { class: "label", "{label}" }
                            }
                        }
                    }
                }
            }
        }

        if signed_in {
            datalist { id: "ws-repos",
                for name in &all_repo_names {
                    option { value: "{name}" }
                }
            }
        }

        match active_sub.as_str() {
            "activity" => {
                if signed_in {
                    rsx! {
                        div { class: "dash-grid",
                            div { class: "dash-feed",
                                LiveActivityFeed { transport: transport.clone(), store }
                            }
                            div { class: "dash-side",
                                super::workspace::FollowingFeed {
                                    on_discover: EventHandler::new(move |_| sub.set("discover".to_owned())),
                                }
                            }
                        }
                    }
                } else {
                    rsx! { LiveActivityFeed { transport: transport.clone(), store } }
                }
            }
            "inbox" => rsx! { div { class: "ws stack", super::workspace::Inbox {} } },
            "reviews" => rsx! { div { class: "ws stack", super::workspace::Reviews {} } },
            "discover" => rsx! { div { class: "ws stack", super::workspace::Discovery { user: viewer } } },
            "library" => rsx! { div { class: "ws stack", super::workspace::Library { user: viewer } } },
            "snippets" => rsx! { div { class: "ws stack", super::workspace::Snippets { user: viewer } } },
            "projects" => rsx! { div { class: "ws stack", super::workspace::Projects { repos: all_repo_names } } },
            _ => {
                if signed_in {
                    rsx! {
                        div { class: "dash-grid",
                            div { class: "dash-feed", {repo_column} }
                            super::workspace::WorkspacePulseRail {
                                on_select: move |t: String| sub.set(t),
                            }
                        }
                    }
                } else {
                    rsx! { div { class: "ns-browser-main", {repo_column} } }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Organizations Directory Page (03 ORGANIZATIONS: signed-in root directory)
// ---------------------------------------------------------------------------

#[component]
pub fn OrganizationsPage(
    auto_open_new: ReadSignal<bool>,
    nav_seq: ReadSignal<u64>,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut tab = use_signal(|| "orgs".to_owned());
    let mut show_new_org = use_signal(|| *auto_open_new.peek());
    let mut no_name = use_signal(String::new);
    let mut no_full = use_signal(String::new);
    let mut no_desc = use_signal(String::new);
    let nav = try_use_context::<NavSection>();

    use_effect(move || {
        let _seq = nav_seq();
        if auto_open_new() {
            show_new_org.set(true);
        }
    });

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return match current.overview {
            LoadState::Error(e) => {
                rsx! { div { class: "gbox", div { class: "gbox-body empty", "{e.message}" } } }
            }
            _ => {
                rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading organizations…" } } }
            }
        };
    };

    let q_low = query().trim().to_ascii_lowercase();
    let mut filtered_orgs: Vec<&GitOrgSummary> = ov
        .orgs
        .iter()
        .filter(|o| {
            q_low.is_empty()
                || o.name.to_ascii_lowercase().contains(&q_low)
                || o.full_name.to_ascii_lowercase().contains(&q_low)
                || o.description.to_ascii_lowercase().contains(&q_low)
        })
        .collect();
    filtered_orgs.sort_by(|a, b| a.name.cmp(&b.name));

    let small_lbl = if ov.orgs.len() == 1 {
        "1 organization".to_owned()
    } else {
        format!("{} organizations", ov.orgs.len())
    };

    let org_names: std::collections::HashSet<String> = ov
        .orgs
        .iter()
        .map(|o| o.name.to_ascii_lowercase())
        .collect();
    let mut all_org_folders: Vec<(String, String, String)> = ov
        .folders
        .iter()
        .filter_map(|f| {
            let trimmed = f.full_path.trim_matches('/');
            let (root, sub) = trimmed.split_once('/')?;
            if org_names.contains(&root.to_ascii_lowercase()) && !sub.is_empty() {
                Some((root.to_owned(), sub.to_owned(), trimmed.to_owned()))
            } else {
                None
            }
        })
        .collect();
    all_org_folders.sort_by(|a, b| a.2.cmp(&b.2));
    all_org_folders.dedup_by(|a, b| a.2.eq_ignore_ascii_case(&b.2));
    let filtered_folders: Vec<(String, String, String)> = all_org_folders
        .iter()
        .filter(|(_, _, full)| q_low.is_empty() || full.to_ascii_lowercase().contains(&q_low))
        .cloned()
        .collect();

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "org".to_owned(), size: 18 }
                        span { class: "repo-name", "Organizations" }
                    }
                    div { id: "repo-title-labels",
                        span { class: "repo-label-pill", "{small_lbl}" }
                    }
                }
                if signed_in {
                    div { class: "repo-actions",
                        button {
                            r#type: "button",
                            class: "gbtn sm primary",
                            onclick: move |_| show_new_org.set(!show_new_org()),
                            Icon { name: "plus".to_owned(), size: 14 }
                            span { "New organization" }
                        }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "Organizations sections",
                    button {
                        r#type: "button",
                        class: if tab() == "orgs" { "on" } else { "" },
                        onclick: move |_| tab.set("orgs".to_owned()),
                        Icon { name: "org".to_owned(), size: 15 }
                        span { class: "label", "Organizations" }
                        span { class: "count", "{ov.orgs.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: if tab() == "folders" { "on" } else { "" },
                        onclick: move |_| tab.set("folders".to_owned()),
                        Icon { name: "folder".to_owned(), size: 15 }
                        span { class: "label", "Folders" }
                        span { class: "count", "{all_org_folders.len()}" }
                    }
                }
            }
        }

        div { class: "toolbar",
            halo_plugin::kit::FilterField {
                placeholder: if tab() == "folders" { "Search organization folders…" } else { "Search organizations…" },
                value: "{query}",
                on_filter: move |value| query.set(value),
            }
        }

        if signed_in && show_new_org() {
            div { class: "ns-drawer",
                div { class: "ns-drawer-head",
                    span { Icon { name: "org".to_owned(), size: 14 } " New organization" }
                    button {
                        r#type: "button",
                        class: "ns-icon-btn",
                        aria_label: "Close form",
                        onclick: move |_| show_new_org.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "stack",
                    div { class: "fields",
                        label { "slug" }
                        input { placeholder: "labs", value: "{no_name}", oninput: move |e| no_name.set(e.value()) }
                        label { "full name" }
                        input { placeholder: "Labs", value: "{no_full}", oninput: move |e| no_full.set(e.value()) }
                        label { "description" }
                        input { placeholder: "Experimental repos", value: "{no_desc}", oninput: move |e| no_desc.set(e.value()) }
                    }
                    div { class: "actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    onclick: move |_| {
                                        let req = CreateOrgReq {
                                            name: no_name().trim().to_owned(),
                                            display_name: no_full().trim().to_owned(),
                                            description: no_desc().trim().to_owned(),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_org(&client, req).await {
                                                Ok(r) => {
                                                    no_name.set(String::new());
                                                    no_full.set(String::new());
                                                    no_desc.set(String::new());
                                                    show_new_org.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create organization"
                                }
                            }
                        }
                    }
                }
            }
        }

        if tab() == "folders" {
            if filtered_folders.is_empty() {
                div { class: "gbox",
                    EmptyState {
                        icon: "folder",
                        title: if q_low.is_empty() { "No organization folders yet" } else { "No matching folders" },
                        hint: "Create folders inside any organization to organize repositories hierarchically.",
                    }
                }
            } else {
                div { class: "gbox ns-repo-box",
                    div { class: "flex-list org-dir-list",
                        for (root_org, sub_path, full_path) in filtered_folders {
                            {
                                let fhref = folder_href(&root_org, true, &sub_path);
                                let ro = root_org.clone();
                                let sp = sub_path.clone();
                                rsx! {
                                    div { class: "flex-item open-row",
                                        Icon { name: "folder-open".to_owned(), size: 16, class: "fi fi-dir".to_owned() }
                                        div { class: "flex-item-main",
                                            div { class: "flex-item-title",
                                                a {
                                                    class: "org-list-name row-target",
                                                    href: "{fhref}",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        if let Some(n) = nav {
                                                            n.select("orgs");
                                                        }
                                                        page.set(VecoPage::Org {
                                                            org: ro.clone(),
                                                            folder: Some(sp.clone()),
                                                        });
                                                    },
                                                    "{full_path}"
                                                }
                                            }
                                        }
                                        div { class: "flex-item-side",
                                            Icon { name: "chevron-right".to_owned(), size: 15, class: "mute".to_owned() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if filtered_orgs.is_empty() {
            div { class: "gbox",
                EmptyState {
                    icon: "org",
                    title: if q_low.is_empty() { "No organizations yet" } else { "No matching organizations" },
                    hint: if q_low.is_empty() { "Create an organization to group repositories and folder trees." } else { "Try a different organization name or description." },
                }
            }
        } else {
            div { class: "gbox ns-repo-box",
                div { class: "flex-list org-dir-list",
                    for o in filtered_orgs {
                        {
                            let oname = o.name.clone();
                            let ohref = format!("/org/{}", encode_segment(&o.name));
                            let ch = o.name.chars().next().unwrap_or('O').to_ascii_uppercase().to_string();
                            let org_repos: Vec<&GitRepoSummary> = ov
                                .repos
                                .iter()
                                .filter(|r| root_owner_of(&r.owner).eq_ignore_ascii_case(&o.name))
                                .collect();
                            let rcnt = org_repos.len();
                            let fcnt = count_folders(&build_folder_tree(&o.name, &ov.folders, &org_repos));
                            let mcnt = o.members.len();
                            rsx! {
                                div { class: "flex-item open-row",
                                    span { class: "org-avatar", "{ch}" }
                                    div { class: "flex-item-main",
                                        div { class: "flex-item-title",
                                            a {
                                                class: "org-list-name row-target",
                                                href: "{ohref}",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    if let Some(n) = nav {
                                                        n.select("orgs");
                                                    }
                                                    page.set(VecoPage::Org {
                                                        org: oname.clone(),
                                                        folder: None,
                                                    });
                                                },
                                                "{o.name}"
                                            }
                                            if !o.full_name.is_empty() && o.full_name != o.name {
                                                span { class: "mute", "{o.full_name}" }
                                            }
                                            if o.visibility != "public" && !o.visibility.is_empty() {
                                                Badge { label: o.visibility.clone(), tone: StatusTone::None }
                                            }
                                        }
                                        if !o.description.is_empty() {
                                            p { class: "flex-item-desc", span { "{o.description}" } }
                                        }
                                        div { class: "flex-item-meta org-dir-meta",
                                            span {
                                                Icon { name: "repo".to_owned(), size: 13 }
                                                if rcnt == 1 { " 1 repository" } else { " {rcnt} repositories" }
                                            }
                                            span {
                                                Icon { name: "folder".to_owned(), size: 13 }
                                                if fcnt == 1 { " 1 folder" } else { " {fcnt} folders" }
                                            }
                                            span {
                                                Icon { name: "user".to_owned(), size: 13 }
                                                if mcnt == 1 { " 1 member" } else { " {mcnt} members" }
                                            }
                                        }
                                    }
                                    div { class: "flex-item-side",
                                        Icon { name: "chevron-right".to_owned(), size: 15, class: "mute".to_owned() }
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

// ---------------------------------------------------------------------------
// Org Detail Page (.org-header + hierarchical folder browser + Members / Teams)
// ---------------------------------------------------------------------------

#[component]
pub fn OrgDetailPage(
    org_name: String,
    #[props(default)] folder: Option<String>,
    #[props(default)] initial_tab: String,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tab = use_signal(|| {
        if initial_tab.is_empty() {
            "repos".to_owned()
        } else {
            initial_tab.clone()
        }
    });
    let mut active_folder = use_signal(|| folder.clone().unwrap_or_default());
    let mut git_init_mode = use_signal(|| false);
    let mut tree_open = use_signal(|| false);
    let mut tree_filter = use_signal(String::new);
    let mut open_drawer = use_signal(|| Option::<String>::None);
    let mut new_member = use_signal(String::new);
    let mut new_role = use_signal(|| "member".to_owned());
    let nav = try_use_context::<NavSection>();

    use_effect(use_reactive(
        (&folder, &initial_tab),
        move |(next_folder, next_tab)| {
            let next = next_folder.unwrap_or_default();
            if *active_folder.peek() != next {
                active_folder.set(next);
                git_init_mode.set(false);
            }
            if !next_tab.is_empty() && next_tab == "settings" && *tab.peek() != "settings" {
                tab.set("settings".to_owned());
                git_init_mode.set(false);
            }
        },
    ));

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading organization…" } } };
    };
    let Some(org) = ov
        .orgs
        .iter()
        .find(|o| o.name.eq_ignore_ascii_case(&org_name))
        .cloned()
    else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Organization not found." } } };
    };

    let org_repos: Vec<&GitRepoSummary> = ov
        .repos
        .iter()
        .filter(|r| super::repo_root_owner(r).eq_ignore_ascii_case(&org.name))
        .collect();
    let tree = build_folder_tree(&org.name, &ov.folders, &org_repos);
    let total_folders = count_folders(&tree);
    let clean_active = active_folder().trim_matches('/').to_owned();
    let is_folder = !clean_active.is_empty();
    let full_display = if is_folder {
        format!("{}/{clean_active}", org.name)
    } else {
        org.name.clone()
    };
    let cur_node = if is_folder {
        find_folder_node(&tree, &clean_active)
    } else {
        Some(&tree)
    };
    let folder_is_empty =
        is_folder && cur_node.is_some_and(|n| n.repo_count == 0 && n.children.is_empty());
    let has_container_repo = org_repos
        .iter()
        .any(|r| r.full_name.eq_ignore_ascii_case(&full_display));

    let oname_hdr = org.name.clone();
    let oname_repos_tab = org.name.clone();
    let oname_mem_tab = org.name.clone();
    let oname_team_tab = org.name.clone();
    let oname_tok_tab = org.name.clone();
    let oname_set_tab = org.name.clone();
    let full_git = full_display.clone();
    let tr_git = transport.clone();

    rsx! {
        ContainerBandHeader {
            root: org.name.clone(),
            is_org: true,
            active_folder: clean_active.clone(),
            visibility: org.visibility.clone(),
            has_git_repo: has_container_repo,
            in_git_init: git_init_mode(),
            on_root_list: Some(EventHandler::new(move |_| {
                if let Some(n) = nav {
                    n.select("orgs");
                }
                page.set(VecoPage::Orgs);
            })),
            on_folder: move |p: String| {
                git_init_mode.set(false);
                active_folder.set(p.clone());
                if (!p.is_empty() && !matches!(tab().as_str(), "repos" | "tokens" | "settings"))
                    || (p.is_empty() && tab() == "settings")
                {
                    tab.set("repos".to_owned());
                }
                page.set(VecoPage::Org {
                    org: oname_hdr.clone(),
                    folder: normalize_folder(Some(&p)),
                });
            },
            on_enter_container: move |_| git_init_mode.set(false),
            on_enter_git: move |_| {
                if has_container_repo {
                    open_repo_action(full_git.clone(), RepoTab::Code, tr_git.clone(), store);
                } else {
                    git_init_mode.set(true);
                }
            },
            nav { class: "tabs", aria_label: if is_folder { "Folder navigation" } else { "Organization navigation" },
                if is_folder {
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "repos" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("repos".to_owned());
                        },
                        Icon { name: "folder-open".to_owned(), size: 15 }
                        span { class: "label", "Contents" }
                        span { class: "count", "{cur_node.map(|n| n.repo_count).unwrap_or(0)}" }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "tokens" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("tokens".to_owned());
                            },
                            Icon { name: "key".to_owned(), size: 15 }
                            span { class: "label", "Access Tokens" }
                        }
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "settings" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("settings".to_owned());
                            },
                            Icon { name: "settings".to_owned(), size: 15 }
                            span { class: "label", "Settings" }
                        }
                    }
                } else {
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "repos" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("repos".to_owned());
                            if matches!(page(), VecoPage::OrgSettings(_)) {
                                page.set(VecoPage::Org {
                                    org: oname_repos_tab.clone(),
                                    folder: None,
                                });
                            }
                        },
                        Icon { name: "repo".to_owned(), size: 15 }
                        span { class: "label", "Repositories" }
                        span { class: "count", "{org_repos.iter().filter(|r| !r.is_root_repo).count()}" }
                    }
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "members" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("members".to_owned());
                            if matches!(page(), VecoPage::OrgSettings(_)) {
                                page.set(VecoPage::Org {
                                    org: oname_mem_tab.clone(),
                                    folder: None,
                                });
                            }
                        },
                        Icon { name: "user".to_owned(), size: 15 }
                        span { class: "label", "Members" }
                        span { class: "count", "{org.members.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: if !git_init_mode() && tab() == "teams" { "on" } else { "" },
                        onclick: move |_| {
                            git_init_mode.set(false);
                            tab.set("teams".to_owned());
                            if matches!(page(), VecoPage::OrgSettings(_)) {
                                page.set(VecoPage::Org {
                                    org: oname_team_tab.clone(),
                                    folder: None,
                                });
                            }
                        },
                        Icon { name: "org".to_owned(), size: 15 }
                        span { class: "label", "Teams" }
                        span { class: "count", "{org.teams.len()}" }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "tokens" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("tokens".to_owned());
                                if matches!(page(), VecoPage::OrgSettings(_)) {
                                    page.set(VecoPage::Org {
                                        org: oname_tok_tab.clone(),
                                        folder: None,
                                    });
                                }
                            },
                            Icon { name: "key".to_owned(), size: 15 }
                            span { class: "label", "Access Tokens" }
                        }
                        button {
                            r#type: "button",
                            class: if !git_init_mode() && tab() == "settings" { "on" } else { "" },
                            onclick: move |_| {
                                git_init_mode.set(false);
                                tab.set("settings".to_owned());
                                page.set(VecoPage::OrgSettings(oname_set_tab.clone()));
                            },
                            Icon { name: "settings".to_owned(), size: 15 }
                            span { class: "label", "Settings" }
                        }
                    }
                }
            }
        }

        div {
            if git_init_mode() {
                ContainerGitInitPanel {
                    container_path: full_display.clone(),
                    signed_in,
                    transport: transport.clone(),
                    store,
                    on_flash,
                }
            } else if tab() == "tokens" && signed_in {
                ScopedTokensPanel {
                    scope_kind: if is_folder { "Folder".to_owned() } else { "Organization".to_owned() },
                    target_pattern: format!("{full_display}/*"),
                    editable_pattern: true,
                    transport: transport.clone(),
                    store,
                    on_flash,
                }
            } else if tab() == "settings" && signed_in && !is_folder {
                super::settings::OrgSettingsContent {
                    org_name: org.name.clone(),
                    signed_in,
                    transport: transport.clone(),
                    store,
                    page,
                    on_flash,
                }
            } else if tab() == "settings" && signed_in && is_folder {
                {
                    let oname_fset = org.name.clone();
                    rsx! {
                        FolderSettingsPanel {
                            root: org.name.clone(),
                            active_folder: clean_active.clone(),
                            has_container_repo,
                            is_empty: folder_is_empty,
                            on_folder: move |p: String| {
                                active_folder.set(p.clone());
                                if p.is_empty() {
                                    tab.set("repos".to_owned());
                                }
                                page.set(VecoPage::Org {
                                    org: oname_fset.clone(),
                                    folder: normalize_folder(Some(&p)),
                                });
                            },
                            transport: transport.clone(),
                            store,
                            on_flash,
                        }
                    }
                }
            } else if tab() == "members" {
                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions",
                            Icon { name: "user".to_owned(), size: 15 }
                            span { "Members ({org.members.len()})" }
                        }
                    }
                    if signed_in {
                        div { class: "gbox-row",
                            div { class: "inline-actions", style: "gap:8px;flex:1",
                                input {
                                    placeholder: "Username to add…",
                                    value: "{new_member}",
                                    oninput: move |e| new_member.set(e.value()),
                                }
                                select {
                                    value: "{new_role}",
                                    onchange: move |e| new_role.set(e.value()),
                                    option { value: "member", "member" }
                                    option { value: "owner", "owner" }
                                }
                                {
                                    let oname = org.name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm primary",
                                            onclick: move |_| {
                                                let req = OrgMemberReq {
                                                    username: new_member().trim().to_owned(),
                                                    role: new_role(),
                                                };
                                                if req.username.is_empty() {
                                                    return;
                                                }
                                                let client = c.clone();
                                                let o = oname.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.add_org_member(&client, &o, req).await {
                                                        Ok(r) => {
                                                            new_member.set(String::new());
                                                            on_flash.call(Flash::success(r.message));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Add member"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if org.members.is_empty() {
                        div { class: "gbox-body empty", "No public members listed." }
                    } else {
                        for uname in &org.members {
                            {
                                let u = ov.users.iter().find(|x| x.username.eq_ignore_ascii_case(uname));
                                let uch = uname.chars().next().unwrap_or('?').to_ascii_uppercase().to_string();
                                let u_click = uname.clone();
                                let u_rm = uname.clone();
                                let o_rm = org.name.clone();
                                let c = transport.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        div { class: "inline-actions", style: "gap:10px",
                                            span { class: "org-avatar sm", "{uch}" }
                                            div {
                                                a {
                                                    class: "row-link",
                                                    href: "/u/{u_click}",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        page.set(VecoPage::User {
                                                            username: u_click.clone(),
                                                            folder: None,
                                                        });
                                                    },
                                                    "{u.filter(|x| !x.full_name.is_empty()).map(|x| x.full_name.as_str()).unwrap_or(uname)}"
                                                }
                                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "@{uname}" }
                                            }
                                        }
                                        div { class: "inline-actions",
                                            if let Some(did) = u.and_then(|x| x.radicle_did.as_deref()) {
                                                Badge { label: short_did(did), tone: StatusTone::Ok }
                                            }
                                            if signed_in {
                                                ConfirmButton {
                                                    label: "Remove".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c.clone();
                                                        let o = o_rm.clone();
                                                        let usr = u_rm.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.remove_org_member(&client, &o, &usr).await {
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
            } else if tab() == "teams" {
                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions",
                            Icon { name: "org".to_owned(), size: 15 }
                            span { "Teams ({org.teams.len()})" }
                        }
                    }
                    if org.teams.is_empty() {
                        div { class: "gbox-body empty", "No teams configured." }
                    } else {
                        for t in &org.teams {
                            div { class: "gbox-row",
                                div { style: "display:grid;gap:4px",
                                    div { class: "inline-actions", style: "gap:8px",
                                        b { "{t.name}" }
                                        Badge {
                                            label: t.permission.clone(),
                                            tone: if t.permission == "admin" { StatusTone::Ok } else { StatusTone::None },
                                        }
                                    }
                                    div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                        "Members: {t.members.join(\", \")}"
                                    }
                                }
                                span { class: "mute", style: "font-size:var(--site-font-tiny)", "{t.members.len()} member(s)" }
                            }
                        }
                    }
                }
            } else {
                div { class: "ns-browser-grid",
                    aside { class: "ns-tree-panel ns-tree-side", aria_label: "Folder explorer",
                        if signed_in {
                            a {
                                class: "ns-tree-back",
                                href: "/orgs",
                                onclick: move |e| {
                                    e.prevent_default();
                                    tree_open.set(false);
                                    if let Some(n) = nav {
                                        n.select("orgs");
                                    }
                                    page.set(VecoPage::Orgs);
                                },
                                "← All organizations"
                            }
                        }
                        div { class: "ns-tree-head",
                            halo_plugin::kit::TreeToggle { expanded: tree_open, label: "Folders", current: active_folder() }
                            span { class: "ns-tree-title",
                                Icon { name: "folder".to_owned(), size: 14 }
                                span { "Folders" }
                                if total_folders > 0 {
                                    span { class: "ns-tree-badge", "{total_folders}" }
                                }
                            }
                            if signed_in {
                                button {
                                    r#type: "button",
                                    class: "ns-icon-btn",
                                    aria_label: "New folder",
                                    onclick: move |_| open_drawer.set(Some("folder".to_owned())),
                                    Icon { name: "plus".to_owned(), size: 14 }
                                }
                            }
                        }
                        if total_folders >= 2 {
                            input {
                                r#type: "search",
                                class: "ns-tree-filter",
                                aria_label: "Filter folders",
                                placeholder: "Filter folders…",
                                value: "{tree_filter}",
                                oninput: move |e| tree_filter.set(e.value()),
                            }
                        }
                        nav { class: "ns-tree-list",
                            div {
                                class: if active_folder().is_empty() { "ns-tree-row ns-tree-leaf ns-tree-root on" } else { "ns-tree-row ns-tree-leaf ns-tree-root" },
                                span { class: "ns-tree-spacer", aria_hidden: "true" }
                                {
                                    let oname_root = org.name.clone();
                                    let root_href = folder_href(&org.name, true, "");
                                    rsx! {
                                        a {
                                            class: "ns-tree-link",
                                            href: "{root_href}",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                tree_open.set(false);
                                                active_folder.set(String::new());
                                                page.set(VecoPage::Org {
                                                    org: oname_root.clone(),
                                                    folder: None,
                                                });
                                            },
                                            Icon { name: "repo".to_owned(), size: 14 }
                                            span { "All repositories" }
                                        }
                                    }
                                }
                                span { class: "ns-tree-cnt", "{tree.repo_count}" }
                            }
                            if tree.children.is_empty() {
                                div { class: "ns-tree-empty mute", "No subfolders yet" }
                            } else {
                                {
                                    let oname_tree = org.name.clone();
                                    render_folder_nodes(
                                        &org.name,
                                        true,
                                        &tree,
                                        &active_folder(),
                                        &tree_filter(),
                                        0,
                                        EventHandler::new(move |p: String| {
                                            tree_open.set(false);
                                            active_folder.set(p.clone());
                                            page.set(VecoPage::Org {
                                                org: oname_tree.clone(),
                                                folder: normalize_folder(Some(&p)),
                                            });
                                        }),
                                    )
                                }
                            }
                        }
                    }
                    div { class: "ns-browser-main",
                        {
                            let oname_pane = org.name.clone();
                            rsx! {
                                NamespaceMainPane {
                                    root: org.name,
                                    is_org: true,
                                    ov: ov.clone(),
                                    signed_in,
                                    active_folder: active_folder(),
                                    on_folder: move |p: String| {
                                        active_folder.set(p.clone());
                                        page.set(VecoPage::Org {
                                            org: oname_pane.clone(),
                                            folder: normalize_folder(Some(&p)),
                                        });
                                    },
                                    open_drawer,
                                    transport,
                                    store,
                                    on_flash,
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
// Global Issues & Patches (/issues, /pulls)
// ---------------------------------------------------------------------------

#[component]
pub fn GlobalWorkPage(
    is_issues: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut state_filter = use_signal(|| "open".to_owned());
    let nav = try_use_context::<NavSection>();
    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading…" } } };
    };
    let q_low = query().trim().to_ascii_lowercase();

    if is_issues {
        let matched: Vec<&crate::protocol::GlobalIssueItem> = ov
            .issues
            .iter()
            .filter(|item| {
                q_low.is_empty()
                    || item.repo.to_ascii_lowercase().contains(&q_low)
                    || item.issue.title.to_ascii_lowercase().contains(&q_low)
                    || item.issue.author.to_ascii_lowercase().contains(&q_low)
                    || item
                        .issue
                        .labels
                        .iter()
                        .any(|l| l.to_ascii_lowercase().contains(&q_low))
            })
            .collect();
        let open_n = matched.iter().filter(|i| i.issue.state == "open").count();
        let closed_n = matched.iter().filter(|i| i.issue.state != "open").count();
        let shown: Vec<&crate::protocol::GlobalIssueItem> = matched
            .into_iter()
            .filter(|i| {
                if state_filter() == "closed" {
                    i.issue.state != "open"
                } else {
                    i.issue.state == "open"
                }
            })
            .collect();

        return rsx! {
            div { class: "band repo-band",
                div { class: "repo-title-row",
                    div { class: "repo-title-main",
                        div { class: "repo-title-name",
                            Icon { name: "issue".to_owned(), size: 18 }
                            span { class: "repo-name", "Issues" }
                        }
                        div { id: "repo-title-labels",
                            span { class: "repo-label-pill", "Across repositories" }
                        }
                    }
                }
                div { class: "band-tabs-row",
                    nav { class: "tabs", aria_label: "Work sections",
                        button {
                            r#type: "button",
                            class: "on",
                            onclick: move |_| {
                                if let Some(n) = nav {
                                    n.select("issues");
                                }
                            },
                            Icon { name: "issue".to_owned(), size: 15 }
                            span { class: "label", "Issues" }
                            span { class: "count", "{ov.issues.len()}" }
                        }
                        button {
                            r#type: "button",
                            onclick: move |_| {
                                if let Some(n) = nav {
                                    n.select("pulls");
                                }
                            },
                            Icon { name: "pr".to_owned(), size: 15 }
                            span { class: "label", "Patches" }
                            span { class: "count", "{ov.patches.len()}" }
                        }
                    }
                }
            }
            div { class: "toolbar work-filter",
                halo_plugin::kit::FilterField {
                    placeholder: "Filter issues across repositories…",
                    value: "{query}",
                    on_filter: move |value| query.set(value),
                }
                div { class: "seg", role: "group",
                    button {
                        r#type: "button",
                        aria_pressed: state_filter() != "closed",
                        class: if state_filter() != "closed" { "on" } else { "" },
                        onclick: move |_| state_filter.set("open".to_owned()),
                        Icon { name: "issue".to_owned(), size: 14 }
                        span { " {open_n} Open" }
                    }
                    button {
                        r#type: "button",
                        aria_pressed: state_filter() == "closed",
                        class: if state_filter() == "closed" { "on" } else { "" },
                        onclick: move |_| state_filter.set("closed".to_owned()),
                        Icon { name: "issue-closed".to_owned(), size: 14 }
                        span { " {closed_n} Closed" }
                    }
                }
            }
            div { class: "issue-box",
                if shown.is_empty() {
                    EmptyState {
                        icon: "issue",
                        title: "No matching issues",
                        hint: if q_low.is_empty() { "No issues in this state across your repositories." } else { "Try another repository, title or author." },
                    }
                } else {
                    for item in shown {
                        {
                            let full = item.repo.clone();
                            let num = item.issue.number;
                            let is_open = item.issue.state == "open";
                            let t = transport.clone();
                            rsx! {
                                div { class: "issue-row open-row",
                                    span { class: if is_open { "issue-icon open" } else { "issue-icon closed" },
                                        Icon { name: if is_open { "issue".to_owned() } else { "issue-closed".to_owned() }, size: 16 }
                                    }
                                    div { class: "issue-main",
                                        div { class: "issue-title-line",
                                            span { class: "mute", "{item.repo}" }
                                            a {
                                                class: "issue-title row-target",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    let client = t.clone();
                                                    let rn = full.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.open_repo_issue(&client, rn, num).await;
                                                        store.set(st);
                                                    });
                                                },
                                                "{item.issue.title}"
                                            }
                                            span { class: "mute", "#{item.issue.number}" }
                                            if !item.issue.labels.is_empty() {
                                                span { class: "tag-list",
                                                    for l in &item.issue.labels {
                                                        Badge { label: l.clone(), tone: StatusTone::None }
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "issue-sub",
                                            span { "opened {rel_time(&item.issue.created_at)} by {item.issue.author}" }
                                        }
                                    }
                                    div { class: "issue-meta",
                                        span { class: "mute inline-actions", style: "gap:4px",
                                            Icon { name: "comment".to_owned(), size: 14 }
                                            span { "{item.issue.comments.len()}" }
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

    let matched: Vec<&crate::protocol::GlobalPatchItem> = ov
        .patches
        .iter()
        .filter(|item| {
            q_low.is_empty()
                || item.repo.to_ascii_lowercase().contains(&q_low)
                || item.patch.title.to_ascii_lowercase().contains(&q_low)
                || item.patch.author.to_ascii_lowercase().contains(&q_low)
                || item.patch.head_branch.to_ascii_lowercase().contains(&q_low)
        })
        .collect();
    let open_n = matched.iter().filter(|p| p.patch.state == "open").count();
    let merged_n = matched.iter().filter(|p| p.patch.state == "merged").count();
    let closed_n = matched.iter().filter(|p| p.patch.state == "closed").count();
    let shown: Vec<&crate::protocol::GlobalPatchItem> = matched
        .into_iter()
        .filter(|p| p.patch.state == state_filter())
        .collect();

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "pr".to_owned(), size: 18 }
                        span { class: "repo-name", "Patches" }
                    }
                    div { id: "repo-title-labels",
                        span { class: "repo-label-pill", "Across repositories" }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "Work sections",
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            if let Some(n) = nav {
                                n.select("issues");
                            }
                        },
                        Icon { name: "issue".to_owned(), size: 15 }
                        span { class: "label", "Issues" }
                        span { class: "count", "{ov.issues.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: "on",
                        onclick: move |_| {
                            if let Some(n) = nav {
                                n.select("pulls");
                            }
                        },
                        Icon { name: "pr".to_owned(), size: 15 }
                        span { class: "label", "Patches" }
                        span { class: "count", "{ov.patches.len()}" }
                    }
                }
            }
        }
            div { class: "toolbar work-filter",
                halo_plugin::kit::FilterField {
                    placeholder: "Filter patches across repositories…",
                    value: "{query}",
                    on_filter: move |value| query.set(value),
                }
            div { class: "seg", role: "group",
                button {
                    r#type: "button",
                    aria_pressed: state_filter() == "open",
                        class: if state_filter() == "open" { "on" } else { "" },
                    onclick: move |_| state_filter.set("open".to_owned()),
                    Icon { name: "pr".to_owned(), size: 14 }
                    span { " {open_n} Open" }
                }
                button {
                    r#type: "button",
                    aria_pressed: state_filter() == "merged",
                        class: if state_filter() == "merged" { "on" } else { "" },
                    onclick: move |_| state_filter.set("merged".to_owned()),
                    Icon { name: "pr-merged".to_owned(), size: 14 }
                    span { " {merged_n} Merged" }
                }
                button {
                    r#type: "button",
                    aria_pressed: state_filter() == "closed",
                        class: if state_filter() == "closed" { "on" } else { "" },
                    onclick: move |_| state_filter.set("closed".to_owned()),
                    Icon { name: "pr-closed".to_owned(), size: 14 }
                    span { " {closed_n} Closed" }
                }
            }
        }
        div { class: "issue-box",
            if shown.is_empty() {
                EmptyState {
                        icon: "pr",
                        title: "No matching patches",
                        hint: if q_low.is_empty() { "No patches in this state across your repositories." } else { "Try another repository, title or author." },
                    }
            } else {
                for item in shown {
                    {
                        let full = item.repo.clone();
                        let num = item.patch.number;
                        let icon = match item.patch.state.as_str() {
                            "merged" => "pr-merged",
                            "closed" => "pr-closed",
                            _ => "pr",
                        };
                        let tone = match item.patch.state.as_str() {
                            "open" => StatusTone::Ok,
                            "closed" => StatusTone::Fail,
                            _ => StatusTone::None,
                        };
                        let t = transport.clone();
                        rsx! {
                            div { class: "issue-row open-row",
                                span { class: "issue-icon {item.patch.state}",
                                    Icon { name: icon.to_owned(), size: 16 }
                                }
                                div { class: "issue-main",
                                    div { class: "issue-title-line",
                                        span { class: "mute", "{item.repo}" }
                                        a {
                                            class: "issue-title row-target",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                let client = t.clone();
                                                let rn = full.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.open_repo_patch(&client, rn, num).await;
                                                    store.set(st);
                                                });
                                            },
                                            "{item.patch.title}"
                                        }
                                        span { class: "mute", "#{item.patch.number}" }
                                        Badge { label: item.patch.state.clone(), tone }
                                    }
                                    div { class: "issue-sub",
                                        code { "{item.patch.head_branch}" }
                                        " → "
                                        code { "{item.patch.base_branch}" }
                                        " · by {item.patch.author} · updated {rel_time(&item.patch.updated_at)}"
                                    }
                                }
                                div { class: "issue-meta",
                                    span { class: "mute inline-actions", style: "gap:4px",
                                        Icon { name: "comment".to_owned(), size: 14 }
                                        span { "{item.patch.comments.len() + item.patch.reviews.len()}" }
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

// ---------------------------------------------------------------------------
// Mirrors Hub & Radicle Hub (matching settings.ts mirrors/radicle overview)
// ---------------------------------------------------------------------------

#[component]
pub fn MirrorsHubPage(
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading mirrors…" } } };
    };
    let mut rows: Vec<(&GitRepoSummary, &crate::protocol::MirrorLink)> = Vec::new();
    for r in &ov.repos {
        for m in &r.mirrors {
            rows.push((r, m));
        }
    }
    let ok_n = rows
        .iter()
        .filter(|(_, m)| m.status == "ok" || m.status == "synced")
        .count();
    let warn_n = rows
        .iter()
        .filter(|(_, m)| matches!(m.status.as_str(), "diverged" | "ahead" | "pending"))
        .count();
    let err_n = rows
        .iter()
        .filter(|(_, m)| matches!(m.status.as_str(), "unreachable" | "hostkey" | "error"))
        .count();

    rsx! {
        div { class: "band",
            div { class: "head",
                div { class: "title",
                    Icon { name: "mirror".to_owned(), size: 18 }
                    strong { "Git Mirrors" }
                }
            }
            nav { class: "tabs", aria_label: "Replication",
                button { r#type: "button", class: "on", onclick: move |_| page.set(VecoPage::MirrorsHub),
                    Icon { name: "mirror".to_owned(), size: 15 }
                    span { class: "label", "Mirrors" }
                    span { class: "count", "{rows.len()}" }
                }
                button { r#type: "button", onclick: move |_| page.set(VecoPage::RadicleHub),
                    Icon { name: "radicle".to_owned(), size: 15 }
                    span { class: "label", "Radicle" }
                }
            }
        }

        div { class: "kpis",
            div { class: "kpi", span { class: "label", "Configured links" } span { class: "val", "{rows.len()}" } }
            div { class: "kpi", span { class: "label", "Synced" } span { class: "val", "{ok_n}" } }
            div { class: "kpi", span { class: "label", "Pending / Diverged" } span { class: "val", "{warn_n}" } }
            div { class: "kpi", span { class: "label", "Unreachable" } span { class: "val", "{err_n}" } }
        }

        div { class: "gbox",
            div { class: "gbox-head",
                span { class: "inline-actions", Icon { name: "mirror".to_owned(), size: 15 } span { "Mirrored Repositories" } }
            }
            if rows.is_empty() {
                div { class: "gbox-body empty", "No Git mirrors configured on any visible repository." }
            } else {
                table {
                    thead {
                        tr { th { "Repository" } th { "Remote" } th { "Status" } th { "Last sync" } th { "" } }
                    }
                    tbody {
                        for (repo, m) in rows {
                            {
                                let full = repo.full_name.clone();
                                let full_sync = repo.full_name.clone();
                                let t_open = transport.clone();
                                let t_sync = transport.clone();
                                rsx! {
                                    tr {
                                        td {
                                            a {
                                                class: "row-link",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    open_repo_action(full.clone(), RepoTab::Mirrors, t_open.clone(), store);
                                                },
                                                "{repo.full_name}"
                                            }
                                        }
                                        td { code { "{m.url}" } }
                                        td { {mirror_badge(m)} }
                                        td { class: "mute", "{m.last_sync.as_deref().map(rel_time).unwrap_or_else(|| \"—\".into())}" }
                                        td { class: "num",
                                            if signed_in {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm ghost",
                                                    onclick: move |_| {
                                                        let c = t_sync.clone();
                                                        let rn = full_sync.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.sync_mirror(&c, &rn).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            st.load_overview(&c).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    Icon { name: "refresh".to_owned(), size: 13 }
                                                    span { "Sync" }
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

        if !ov.known_hosts.is_empty() {
            div { class: "gbox", style: "margin-top:var(--s4)",
                div { class: "gbox-head",
                    span { class: "inline-actions", Icon { name: "shield".to_owned(), size: 15 } span { "Pinned SSH Host Keys ({ov.known_hosts.len()})" } }
                }
                table {
                    thead { tr { th { "Host" } th { "Type" } th { "Fingerprint" } } }
                    tbody {
                        for kh in &ov.known_hosts {
                            tr {
                                td { b { "{kh.host}" } }
                                td { code { "{kh.key_type}" } }
                                td { code { class: "mute", "{kh.fingerprint}" } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn RadicleHubPage(
    signed_in: bool,
    is_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut filter_kind = use_signal(|| "all".to_owned());
    let mut query = use_signal(String::new);
    let mut loaded_node = use_signal(|| false);
    let mut reconciling = use_signal(|| false);
    let viewer_prefs_ctx = try_use_context::<Signal<super::radicle_explorer::RadicleViewerPrefs>>();
    let local_viewer_prefs = use_signal(super::radicle_explorer::load_radicle_viewer_prefs);
    let mut viewer_prefs = viewer_prefs_ctx.unwrap_or(local_viewer_prefs);
    let mut custom_seed_in = use_signal(|| viewer_prefs.peek().seed_host.clone());

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded_node() {
            loaded_node.set(true);
            let client = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                let _ = st.load_radicle_node(&client).await;
                store.write().radicle_node = st.radicle_node;
            });
        }
    });

    let current = store.read().clone();
    let ov = current.overview.data().cloned();
    let details = current.radicle_node.data().cloned();

    let rs = details
        .as_ref()
        .map(|d| d.status.clone())
        .or_else(|| ov.as_ref().map(|o| o.radicle_status.clone()))
        .unwrap_or_default();
    let sessions = details
        .as_ref()
        .map(|d| d.sessions.clone())
        .unwrap_or_default();
    let raw_seeded = details
        .as_ref()
        .map(|d| d.repos.clone())
        .unwrap_or_default();
    let published_local: Vec<GitRepoSummary> = ov
        .as_ref()
        .map(|o| {
            o.repos
                .iter()
                .filter(|r| !r.private && r.radicle_published)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    // Merge live Radicle storage entries with any published local repos missing from storage.
    let mut all_seeded: Vec<crate::protocol::RadicleSeededRepoView> = raw_seeded;
    let existing_rids: std::collections::BTreeSet<String> =
        all_seeded.iter().map(|r| r.rid.clone()).collect();
    for repo in &published_local {
        let Some(ref rid) = repo.radicle_rid else {
            continue;
        };
        if existing_rids.contains(rid) {
            continue;
        }
        all_seeded.push(crate::protocol::RadicleSeededRepoView {
            rid: rid.clone(),
            kind: "local_hosted".to_owned(),
            veco_path: Some(repo.full_name.clone()),
            name: Some(repo.name.clone()),
            description: (!repo.description.is_empty()).then(|| repo.description.clone()),
            default_branch: Some(repo.default_branch.clone()),
            head: None,
            delegates: repo.radicle_delegates.clone(),
            visibility: "public".to_owned(),
            threshold: 1,
            policy: "allow".to_owned(),
            scope: "all".to_owned(),
            remotes_count: 0,
            disk_bytes: 0,
            in_storage: false,
        });
    }
    all_seeded.sort_by(|a, b| {
        b.in_storage
            .cmp(&a.in_storage)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| {
                let la = a
                    .veco_path
                    .as_deref()
                    .or(a.name.as_deref())
                    .unwrap_or(&a.rid);
                let lb = b
                    .veco_path
                    .as_deref()
                    .or(b.name.as_deref())
                    .unwrap_or(&b.rid);
                la.cmp(lb)
            })
    });

    let stored_count = all_seeded.iter().filter(|r| r.in_storage).count();
    let missing_count = all_seeded.iter().filter(|r| !r.in_storage).count();
    let users = ov.as_ref().map(|o| o.users.clone()).unwrap_or_default();
    let node_online = rs.node_online || ov.as_ref().is_some_and(|o| o.radicle_online);
    let pinned_set: std::collections::BTreeSet<&str> =
        rs.pinned_repos.iter().map(String::as_str).collect();
    let q_low = query().trim().to_ascii_lowercase();
    let cur_viewer = viewer_prefs();

    let filtered_seeded: Vec<&crate::protocol::RadicleSeededRepoView> = all_seeded
        .iter()
        .filter(|r| match filter_kind().as_str() {
            "pinned" => pinned_set.contains(r.rid.as_str()),
            "local" => r.kind == "local_hosted",
            "external" => r.kind == "external_seeded",
            "missing" => !r.in_storage,
            _ => true,
        })
        .filter(|r| {
            q_low.is_empty()
                || r.rid.to_ascii_lowercase().contains(&q_low)
                || r.name
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&q_low)
                || r.description
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&q_low)
                || r.veco_path
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&q_low)
                || r.delegates
                    .iter()
                    .any(|d| d.to_ascii_lowercase().contains(&q_low))
        })
        .collect();

    let connect_str = rs
        .nid
        .as_deref()
        .and_then(|nid| rs.external_addresses.first().map(|a| format!("{nid}@{a}")));

    rsx! {
        div { class: "band",
            div { class: "head",
                div { class: "title",
                    Icon { name: "radicle".to_owned(), size: 18 }
                    strong { "Radicle Seed Node" }
                    Badge {
                        label: if node_online { "online".to_owned() } else { "offline".to_owned() },
                        tone: if node_online { StatusTone::Ok } else { StatusTone::Warn },
                    }
                }
                div { class: "summary inline-actions", style: "gap:6px;flex-wrap:wrap",
                    if let Some(ref nid) = rs.nid {
                        code { title: "{nid}", "{short_did(nid)}" }
                        CopyButton { text: nid.clone(), title: format!("Copy NID {nid}") }
                    }
                    if let Some(ref cs) = connect_str {
                        CopyButton { text: cs.clone(), title: format!("Copy peer address {cs}") }
                    }
                    Badge {
                        label: format!(
                            "policy: {} ({})",
                            if rs.seeding_policy.is_empty() { "block" } else { &rs.seeding_policy },
                            if rs.seeding_scope.is_empty() { "followed" } else { &rs.seeding_scope }
                        ),
                        tone: StatusTone::None,
                    }
                    Badge {
                        label: format!("relay: {}", if rs.relay.is_empty() { "auto" } else { &rs.relay }),
                        tone: StatusTone::None,
                    }
                    if !rs.onion_mode.is_empty() && rs.onion_mode != "drop" {
                        Badge { label: format!("tor: {}", rs.onion_mode), tone: StatusTone::Ok }
                    }
                    if !rs.i2p_mode.is_empty() && rs.i2p_mode != "drop" {
                        Badge { label: format!("i2p: {}", rs.i2p_mode), tone: StatusTone::Ok }
                    }
                }
            }
            nav { class: "tabs", aria_label: "Replication",
                button { r#type: "button", onclick: move |_| page.set(VecoPage::MirrorsHub),
                    Icon { name: "mirror".to_owned(), size: 15 }
                    span { class: "label", "Mirrors" }
                }
                button { r#type: "button", class: "on", onclick: move |_| page.set(VecoPage::RadicleHub),
                    Icon { name: "radicle".to_owned(), size: 15 }
                    span { class: "label", "Radicle" }
                    span { class: "count", "{all_seeded.len().max(published_local.len())}" }
                }
            }
        }

        if let LoadState::Error(ref err) = current.radicle_node {
            div { class: "alert-banner", style: "margin-bottom:var(--s4);justify-content:space-between",
                div { class: "inline-actions", style: "gap:8px",
                    Icon { name: "warning".to_owned(), size: 15 }
                    span { "Failed to load Radicle node details: {err.message}" }
                }
                {
                    let c = transport.clone();
                    rsx! {
                        button {
                            r#type: "button",
                            class: "gbtn sm ghost",
                            onclick: move |_| {
                                let client = c.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    let _ = st.load_radicle_node(&client).await;
                                    store.write().radicle_node = st.radicle_node;
                                });
                            },
                            "Retry"
                        }
                    }
                }
            }
        }

        div { class: "kpis",
            div { class: "kpi", span { class: "label", "Node status" } span { class: "val", if node_online { "Online" } else { "Offline" } } }
            div { class: "kpi", span { class: "label", "Connected peers" } span { class: "val", "{rs.connected_peers} ({rs.inbound_peers} in / {rs.outbound_peers} out)" } }
            div { class: "kpi", span { class: "label", "Seeded repos" } span { class: "val",
                if missing_count > 0 {
                    "{stored_count}/{all_seeded.len()} ({missing_count} unsynced)"
                } else {
                    "{all_seeded.len().max(rs.seeded_repos)} ({rs.external_seeded_repos} ext)"
                }
            } }
            div { class: "kpi", span { class: "label", "Routing entries" } span { class: "val", "{rs.routing_entries}" } }
            {
                let shown_storage = if is_admin {
                    Some(rs.storage_bytes)
                } else {
                    let vis_bytes: u64 = all_seeded.iter().map(|r| r.disk_bytes).sum();
                    (vis_bytes > 0).then_some(vis_bytes)
                };
                rsx! {
                    if let Some(sb) = shown_storage {
                        div { class: "kpi", span { class: "label", "Storage" } span { class: "val", "{halo_core::format::format_bytes(sb)}" } }
                    }
                }
            }
        }

        visuals::RadicleTopologySvg {
            status: rs.clone(),
            published_repos: published_local.clone(),
            sessions: sessions.clone(),
            seeded_repos: all_seeded.clone(),
            on_select_rid: Some(EventHandler::new(move |rid: String| {
                let prefs = viewer_prefs_ctx.map(|s| s()).unwrap_or_default();
                if prefs.mode == super::radicle_explorer::RadicleViewerMode::External {
                    super::radicle_explorer::open_external_radicle_repo(&prefs.seed_host, &rid);
                } else {
                    page.set(VecoPage::RadicleRepo(rid));
                }
            })),
        }

        div { class: "toolbar work-filter", style: "margin-top:var(--s4);flex-wrap:wrap;gap:8px",
            halo_plugin::kit::FilterField {
                placeholder: "Filter seeded repos by name, RID, description, or delegate…",
                value: "{query}",
                on_filter: move |v| query.set(v),
            }
            div { class: "seg", role: "group",
                for (id, lbl) in [
                    ("all", "All"),
                    ("pinned", "Pinned"),
                    ("local", "Local"),
                    ("external", "External"),
                ] {
                    button {
                        r#type: "button",
                        class: if filter_kind() == id { "on" } else { "" },
                        onclick: move |_| filter_kind.set(id.to_owned()),
                        "{lbl}"
                    }
                }
                if missing_count > 0 {
                    button {
                        r#type: "button",
                        class: if filter_kind() == "missing" { "on" } else { "" },
                        onclick: move |_| filter_kind.set("missing".to_owned()),
                        "Unsynced ({missing_count})"
                    }
                }
            }
            div { class: "inline-actions", style: "gap:6px;margin-left:auto;flex-wrap:wrap",
                span { class: "mute", style: "font-size:var(--site-font-tiny)", "Viewer:" }
                div { class: "seg", role: "group",
                    button {
                        r#type: "button",
                        class: if cur_viewer.mode == super::radicle_explorer::RadicleViewerMode::External { "on" } else { "" },
                        onclick: move |_| {
                            let mut next = viewer_prefs();
                            next.mode = super::radicle_explorer::RadicleViewerMode::External;
                            super::radicle_explorer::save_radicle_viewer_prefs(&next);
                            viewer_prefs.set(next);
                        },
                        "app.radicle.xyz ↗"
                    }
                    button {
                        r#type: "button",
                        class: if cur_viewer.mode == super::radicle_explorer::RadicleViewerMode::Builtin { "on" } else { "" },
                        onclick: move |_| {
                            let mut next = viewer_prefs();
                            next.mode = super::radicle_explorer::RadicleViewerMode::Builtin;
                            super::radicle_explorer::save_radicle_viewer_prefs(&next);
                            viewer_prefs.set(next);
                        },
                        "Veco"
                    }
                }
                select {
                    title: "External Radicle seed node host",
                    value: if super::radicle_explorer::RADICLE_SEED_PRESETS.contains(&cur_viewer.seed_host.as_str()) {
                        cur_viewer.seed_host.clone()
                    } else {
                        "custom".to_owned()
                    },
                    onchange: move |e| {
                        let v = e.value();
                        if v != "custom" {
                            custom_seed_in.set(v.clone());
                            let mut next = viewer_prefs();
                            next.seed_host = v;
                            super::radicle_explorer::save_radicle_viewer_prefs(&next);
                            viewer_prefs.set(next);
                        }
                    },
                    for preset in super::radicle_explorer::RADICLE_SEED_PRESETS {
                        option { value: "{preset}", "{preset}" }
                    }
                    if !super::radicle_explorer::RADICLE_SEED_PRESETS.contains(&cur_viewer.seed_host.as_str()) {
                        option { value: "custom", "{cur_viewer.seed_host}" }
                    }
                }
                input {
                    style: "width:165px",
                    placeholder: "Custom seed host or URL",
                    value: "{custom_seed_in}",
                    oninput: move |e| {
                        let val = e.value();
                        custom_seed_in.set(val.clone());
                        let trimmed = val.trim().to_owned();
                        if !trimmed.is_empty() {
                            let mut next = viewer_prefs();
                            next.seed_host = trimmed;
                            super::radicle_explorer::save_radicle_viewer_prefs(&next);
                            viewer_prefs.set(next);
                        }
                    },
                }
            }
        }

        div { class: "gbox",
            div { class: "gbox-head",
                span { class: "inline-actions", Icon { name: "radicle".to_owned(), size: 15 } span { "Seeded Repositories ({filtered_seeded.len()})" } }
                div { class: "inline-actions", style: "gap:6px",
                    if is_admin {
                        {
                            let c_rec = transport.clone();
                            let c_reinit = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if missing_count > 0 { "gbtn sm primary" } else { "gbtn sm ghost" },
                                    disabled: reconciling(),
                                    onclick: move |_| {
                                        let client = c_rec.clone();
                                        reconciling.set(true);
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.radicle_reconcile(&client, false).await {
                                                Ok(res) => on_flash.call(if res.ok { Flash::success(res.message) } else { Flash::warn(res.message) }),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            let mut w = store.write();
                                            w.radicle_node = st.radicle_node;
                                            w.overview = st.overview;
                                            reconciling.set(false);
                                        });
                                    },
                                    if reconciling() {
                                        "Reconciling…"
                                    } else if missing_count > 0 {
                                        "Reconcile ({missing_count})"
                                    } else {
                                        "Reconcile"
                                    }
                                }
                                if missing_count > 0 {
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        disabled: reconciling(),
                                        title: "Fetch from peers first, then re-initialize any repositories no peer holds",
                                        onclick: move |_| {
                                            let client = c_reinit.clone();
                                            reconciling.set(true);
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.radicle_reconcile(&client, true).await {
                                                    Ok(res) => on_flash.call(if res.ok { Flash::success(res.message) } else { Flash::warn(res.message) }),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                let mut w = store.write();
                                                w.radicle_node = st.radicle_node;
                                                w.overview = st.overview;
                                                reconciling.set(false);
                                            });
                                        },
                                        "Reinit missing"
                                    }
                                }
                            }
                        }
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "gbtn sm ghost",
                                onclick: move |_| {
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        let _ = st.load_radicle_node(&client).await;
                                        store.write().radicle_node = st.radicle_node;
                                    });
                                },
                                "Refresh"
                            }
                        }
                    }
                }
            }
            if filtered_seeded.is_empty() && !published_local.is_empty() && all_seeded.is_empty() {
                table {
                    thead { tr { th { "Repository" } th { "RID" } th { "Delegates" } th { "" } } }
                    tbody {
                        for repo in &published_local {
                            {
                                let full = repo.full_name.clone();
                                let t_open = transport.clone();
                                let rid_opt = repo.radicle_rid.clone();
                                rsx! {
                                    tr {
                                        td {
                                            a {
                                                class: "row-link",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    open_repo_action(full.clone(), RepoTab::Radicle, t_open.clone(), store);
                                                },
                                                "{repo.full_name}"
                                            }
                                        }
                                        td { code { "{rid_opt.as_deref().map(short_rid).unwrap_or_else(|| \"—\".into())}" } }
                                        td { class: "mute", "{repo.radicle_delegates.len()}" }
                                        td { class: "num",
                                            if let Some(ref rid) = rid_opt {
                                                {
                                                    let rn = rid.clone();
                                                    let use_ext = cur_viewer.mode == super::radicle_explorer::RadicleViewerMode::External;
                                                    let ext_url = super::radicle_explorer::external_radicle_repo_url(&cur_viewer.seed_host, rid);
                                                    rsx! {
                                                        if use_ext {
                                                            a {
                                                                class: "gbtn sm ghost",
                                                                href: "{ext_url}",
                                                                target: "_blank",
                                                                rel: "noopener",
                                                                "app.radicle.xyz ↗"
                                                            }
                                                        } else {
                                                            button {
                                                                r#type: "button",
                                                                class: "gbtn sm ghost",
                                                                onclick: move |_| page.set(VecoPage::RadicleRepo(rn.clone())),
                                                                "Explore"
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
            } else if filtered_seeded.is_empty() {
                div { class: "gbox-body empty", "No matching seeded repositories." }
            } else {
                table {
                    thead {
                        tr {
                            th { "Repository" }
                            th { "Origin" }
                            th { "RID" }
                            th { "Delegates" }
                            th { "Peers / Disk" }
                            th { "Actions" }
                        }
                    }
                    tbody {
                        for repo in filtered_seeded {
                            {
                                let rid_nav = repo.rid.clone();
                                let rid_copy = repo.rid.clone();
                                let clone_cmd = format!("rad clone {}", repo.rid);
                                let veco_path = repo.veco_path.clone();
                                let veco_path_sync = repo.veco_path.clone();
                                let t_open = transport.clone();
                                let t_sync = transport.clone();
                                let is_pinned = pinned_set.contains(repo.rid.as_str());
                                let in_storage = repo.in_storage;
                                let use_ext = cur_viewer.mode == super::radicle_explorer::RadicleViewerMode::External;
                                let ext_url = super::radicle_explorer::external_radicle_repo_url(&cur_viewer.seed_host, &repo.rid);
                                let title_lbl = repo
                                    .veco_path
                                    .clone()
                                    .or_else(|| repo.name.clone())
                                    .unwrap_or_else(|| short_rid(&repo.rid));
                                rsx! {
                                    tr {
                                        td {
                                            div { class: "inline-actions", style: "gap:6px",
                                                if use_ext {
                                                    a {
                                                        class: "row-link",
                                                        href: "{ext_url}",
                                                        target: "_blank",
                                                        rel: "noopener",
                                                        strong { "{title_lbl}" }
                                                    }
                                                } else {
                                                    a {
                                                        class: "row-link",
                                                        href: "/radicle/{repo.rid}",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            page.set(VecoPage::RadicleRepo(rid_nav.clone()));
                                                        },
                                                        strong { "{title_lbl}" }
                                                    }
                                                }
                                                if is_pinned {
                                                    Badge { label: "pinned".to_owned(), tone: StatusTone::Ok }
                                                }
                                                if !in_storage {
                                                    Badge { label: "needs sync".to_owned(), tone: StatusTone::Warn }
                                                }
                                            }
                                            if let Some(ref desc) = repo.description && !desc.is_empty() {
                                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "{desc}" }
                                            }
                                        }
                                        td {
                                            Badge {
                                                label: if repo.kind == "external_seeded" { "external".to_owned() } else { "local".to_owned() },
                                                tone: if repo.kind == "external_seeded" { StatusTone::None } else { StatusTone::Ok },
                                            }
                                        }
                                        td {
                                            div { class: "inline-actions", style: "gap:4px",
                                                code { title: "{repo.rid}", "{short_rid(&repo.rid)}" }
                                                CopyButton { text: rid_copy, title: format!("Copy {}", repo.rid) }
                                            }
                                        }
                                        td { class: "mute", "{repo.delegates.len()} (q={repo.threshold})" }
                                        td { class: "mute",
                                            if in_storage {
                                                "{repo.remotes_count} rem · {halo_core::format::format_bytes(repo.disk_bytes)}"
                                            } else {
                                                "missing in storage"
                                            }
                                        }
                                        td {
                                            div { class: "inline-actions", style: "gap:6px",
                                                a {
                                                    class: "gbtn sm ghost",
                                                    href: "{ext_url}",
                                                    target: "_blank",
                                                    rel: "noopener",
                                                    title: "Open on app.radicle.xyz ({cur_viewer.seed_host})",
                                                    "↗"
                                                }
                                                CopyButton { text: clone_cmd, title: "Copy rad clone command".to_owned() }
                                                if !in_storage && (signed_in || is_admin) && let Some(vp_s) = veco_path_sync {
                                                    button {
                                                        r#type: "button",
                                                        class: "gbtn sm primary",
                                                        onclick: move |_| {
                                                            let client = t_sync.clone();
                                                            let rname = vp_s.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.radicle_sync(&client, &rname).await {
                                                                    Ok(res) => {
                                                                        on_flash.call(Flash::success(res.message));
                                                                        let _ = st.load_radicle_node(&client).await;
                                                                        st.load_overview(&client).await;
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                let mut w = store.write();
                                                                w.radicle_node = st.radicle_node;
                                                                w.overview = st.overview;
                                                            });
                                                        },
                                                        "Sync"
                                                    }
                                                }
                                                if signed_in && let Some(vp) = veco_path {
                                                    button {
                                                        r#type: "button",
                                                        class: "gbtn sm ghost",
                                                        onclick: move |_| open_repo_action(vp.clone(), RepoTab::Radicle, t_open.clone(), store),
                                                        "Manage"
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

        if !rs.seeds.is_empty() {
            div { class: "gbox", style: "margin-top:var(--s4)",
                div { class: "gbox-head",
                    span { class: "inline-actions", Icon { name: "server".to_owned(), size: 15 } span { "Configured Seed Nodes ({rs.seeds.len()})" } }
                }
                for seed in &rs.seeds {
                    div { class: "gbox-row",
                        code { "{seed}" }
                        div { class: "inline-actions", style: "gap:6px",
                            CopyButton { text: seed.clone(), title: format!("Copy seed {seed}") }
                            Badge { label: "seed".to_owned(), tone: StatusTone::Ok }
                        }
                    }
                }
            }
        }

        {
            let linked_users: Vec<&GitUserSummary> = users
                .iter()
                .filter(|u| u.radicle_did.is_some())
                .collect();
            if !linked_users.is_empty() {
                rsx! {
                    div { class: "gbox", style: "margin-top:var(--s4)",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "user".to_owned(), size: 15 } span { "Linked Radicle Identities ({linked_users.len()})" } }
                        }
                        for u in linked_users {
                            div { class: "gbox-row",
                                if let Some(did) = &u.radicle_did {
                                    super::radicle_explorer::RadicleDidBadge {
                                        did_or_nid: did.clone(),
                                        users: users.clone(),
                                        on_open_user: Some(EventHandler::new(move |un| {
                                            page.set(VecoPage::User {
                                                username: un,
                                                folder: None,
                                            })
                                        })),
                                        on_flash: Some(on_flash),
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                rsx! {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Live SSE Activity Feed (/bff/v1/veco/events)
// ---------------------------------------------------------------------------

fn classify_event_category(event_type: &str) -> &'static str {
    let low = event_type.to_ascii_lowercase();
    if low.contains("radicle")
        || low.contains("peer_")
        || low.contains("seed_")
        || low.contains("refs_fetched")
        || low.contains("refs_synced")
        || low.contains("local_refs_announced")
    {
        "radicle"
    } else if low.contains("push")
        || low.contains("commit")
        || low.contains("ref")
        || low.contains("tag")
    {
        "push"
    } else if low.contains("issue")
        || low.contains("patch")
        || low.contains("cob")
        || low.contains("comment")
        || low.contains("review")
    {
        "cob"
    } else if low.contains("ci") || low.contains("status") || low.contains("check") {
        "ci"
    } else {
        "repo"
    }
}

fn parse_live_event_msg(val: &serde_json::Value) -> Option<LiveEvent> {
    let ev_name = val
        .get("event")
        .and_then(|v| v.as_str())
        .unwrap_or("message");
    let raw_data = val.get("data").and_then(|v| v.as_str()).unwrap_or("");
    let parsed = serde_json::from_str::<serde_json::Value>(raw_data).ok();
    let obj = parsed.as_ref();
    let event_type = obj
        .and_then(|o| {
            o.get("kind")
                .or_else(|| o.get("type"))
                .or_else(|| o.get("event"))
                .and_then(|v| v.as_str())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or(ev_name)
        .to_owned();
    let repo = obj
        .and_then(|o| {
            o.get("repo_path")
                .or_else(|| o.get("new_path"))
                .or_else(|| o.get("repo"))
                .or_else(|| o.get("path"))
                .or_else(|| o.get("rid"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_owned();
    let actor = obj
        .and_then(|o| {
            o.get("actor")
                .or_else(|| o.get("user"))
                .or_else(|| o.get("pusher"))
                .or_else(|| o.get("remote"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_owned();
    let first_update = obj
        .and_then(|o| o.get("updates"))
        .and_then(|u| u.as_array())
        .and_then(|arr| arr.first());
    let ref_name = obj
        .and_then(|o| {
            o.get("ref")
                .or_else(|| o.get("branch"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| {
            first_update
                .and_then(|u| u.get("ref_name"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_owned();
    let commit_sha = obj
        .and_then(|o| {
            o.get("commit")
                .or_else(|| o.get("sha"))
                .or_else(|| o.get("oid"))
                .or_else(|| o.get("after"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| {
            first_update
                .and_then(|u| u.get("new_oid"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_owned();
    let summary = obj
        .and_then(|o| {
            o.get("summary")
                .or_else(|| o.get("detail"))
                .or_else(|| o.get("message"))
                .or_else(|| o.get("title"))
                .and_then(|v| v.as_str())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if !ref_name.is_empty() {
                format!("{event_type} on {ref_name}")
            } else if !raw_data.is_empty() {
                raw_data.chars().take(120).collect()
            } else {
                event_type.clone()
            }
        });
    let timestamp = obj
        .and_then(|o| {
            o.get("timestamp")
                .or_else(|| o.get("at"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_owned();
    let id = val
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{event_type}:{repo}:{commit_sha}:{timestamp}"));
    Some(LiveEvent {
        id,
        category: classify_event_category(&event_type).to_owned(),
        event_type,
        repo,
        actor,
        summary,
        ref_name,
        commit_sha,
        timestamp,
    })
}

#[component]
fn LiveActivityFeed(transport: BrowserTransport, mut store: Signal<VecoStore>) -> Element {
    let mut events = use_signal(Vec::<LiveEvent>::new);
    let mut filter = use_signal(|| "all".to_owned());
    let mut live_active = use_signal(|| true);
    let mut conn_state = use_signal(|| "connecting".to_owned());
    let mut reconnect_seq = use_signal(|| 0u64);

    let sse_slot: std::rc::Rc<std::cell::RefCell<Option<halo_plugin::kit::SseHandle>>> =
        use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None)));

    let sse_eff = std::rc::Rc::clone(&sse_slot);
    use_effect(move || {
        let active = live_active();
        let _seq = reconnect_seq();
        sse_eff.borrow_mut().take();
        if !active {
            conn_state.set("paused".to_owned());
            return;
        }
        conn_state.set("connecting".to_owned());
        let handle = halo_plugin::kit::open_sse(
            "/bff/v1/veco/events",
            &[
                "push",
                "repo_created",
                "repo_trashed",
                "repo_restored",
                "repo_moved",
                "cob_changed",
                "ci_status_updated",
                "radicle",
                "repo",
                "repo.created",
                "repo.deleted",
                "repo.updated",
                "issue",
                "patch",
                "cob",
                "ci",
                "ci.status",
                "release",
                "tag",
                "mirror",
            ],
            move || conn_state.set("live".to_owned()),
            move || conn_state.set("reconnecting".to_owned()),
            move |ev_name, id, data| {
                if !live_active() {
                    return;
                }
                conn_state.set("live".to_owned());
                let msg = serde_json::json!({
                    "kind": "event",
                    "event": ev_name,
                    "id": id,
                    "data": data,
                });
                if let Some(ev) = parse_live_event_msg(&msg) {
                    let mut list = events.write();
                    list.insert(0, ev);
                    if list.len() > 100 {
                        list.truncate(100);
                    }
                }
            },
        );
        *sse_eff.borrow_mut() = handle;
    });

    let all_ev = events();
    let f_now = filter();
    let shown: Vec<LiveEvent> = all_ev
        .iter()
        .filter(|e| f_now == "all" || e.category == f_now)
        .cloned()
        .collect();
    let push_n = all_ev.iter().filter(|e| e.category == "push").count();
    let cob_n = all_ev.iter().filter(|e| e.category == "cob").count();
    let ci_n = all_ev.iter().filter(|e| e.category == "ci").count();
    let rad_n = all_ev.iter().filter(|e| e.category == "radicle").count();
    let repo_n = all_ev.iter().filter(|e| e.category == "repo").count();

    let (pill_label, pill_tone) = match conn_state().as_str() {
        "live" => ("Live stream".to_owned(), StatusTone::Ok),
        "paused" => ("Paused".to_owned(), StatusTone::None),
        "reconnecting" => ("Reconnecting…".to_owned(), StatusTone::Warn),
        _ => ("Connecting…".to_owned(), StatusTone::Warn),
    };

    rsx! {
        div { class: "toolbar live-feed-toolbar",
            div { class: "filter-pills", style: "margin:0",
                for (id, label, cnt) in [
                    ("all", "All", all_ev.len()),
                    ("push", "Push", push_n),
                    ("cob", "COB", cob_n),
                    ("ci", "CI", ci_n),
                    ("radicle", "Radicle", rad_n),
                    ("repo", "Repo", repo_n),
                ] {
                    button {
                        r#type: "button",
                        class: if filter() == id { "fpill on" } else { "fpill" },
                        onclick: move |_| filter.set(id.to_owned()),
                        span { "{label}" }
                        b { "{cnt}" }
                    }
                }
            }
            div { class: "inline-actions", style: "gap:8px;margin-left:auto",
                LiveStatusPill {
                    label: pill_label,
                    active: live_active(),
                    tone: pill_tone,
                    on_toggle: EventHandler::new(move |_| live_active.set(!live_active())),
                    on_refresh: EventHandler::new(move |_| {
                        live_active.set(true);
                        reconnect_seq.set(reconnect_seq() + 1);
                    }),
                }
                if !all_ev.is_empty() {
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| events.set(Vec::new()),
                        "Clear"
                    }
                }
            }
        }

        div { class: "gbox",
            div { class: "gbox-head",
                span { class: "inline-actions",
                    Icon { name: "activity".to_owned(), size: 15 }
                    span { "Live Repository & Forge Events ({shown.len()})" }
                }
            }
            if shown.is_empty() {
                EmptyState {
                    icon: "activity".to_owned(),
                    title: "Listening for live events".to_owned(),
                    hint: "Pushes, issues, patches, CI checks, and repository changes stream here in real time via SSE.".to_owned(),
                }
            } else {
                div { class: "activity-list",
                    for ev in shown {
                        {
                            let tone = match ev.category.as_str() {
                                "push" => StatusTone::Ok,
                                "ci" => StatusTone::Warn,
                                _ => StatusTone::None,
                            };
                            let repo_open = ev.repo.clone();
                            let repo_for_sha = ev.repo.clone();
                            let sha_open = ev.commit_sha.clone();
                            let t_repo = transport.clone();
                            let t_sha = transport.clone();
                            let avatar = ev
                                .actor
                                .chars()
                                .next()
                                .or_else(|| ev.event_type.chars().next())
                                .unwrap_or('V')
                                .to_ascii_uppercase()
                                .to_string();
                            let sha7: String = ev.commit_sha.chars().take(7).collect();
                            rsx! {
                                div { class: "activity-item",
                                    span { class: "activity-avatar", "{avatar}" }
                                    div { class: "activity-body",
                                        div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                            Badge { label: ev.event_type.clone(), tone }
                                            if !ev.actor.is_empty() {
                                                strong { "{ev.actor}" }
                                            }
                                            if !ev.repo.is_empty() {
                                                {
                                                    let nav_page = try_use_context::<Signal<VecoPage>>();
                                                    let viewer_prefs = try_use_context::<Signal<super::radicle_explorer::RadicleViewerPrefs>>()
                                                        .map(|s| s())
                                                        .unwrap_or_default();
                                                    let is_rid = repo_open.starts_with("rad:z");
                                                    let use_ext = viewer_prefs.mode == super::radicle_explorer::RadicleViewerMode::External;
                                                    if is_rid && use_ext {
                                                        let ext_url = super::radicle_explorer::external_radicle_repo_url(
                                                            &viewer_prefs.seed_host,
                                                            &repo_open,
                                                        );
                                                        rsx! {
                                                            a {
                                                                class: "row-link",
                                                                href: "{ext_url}",
                                                                target: "_blank",
                                                                rel: "noopener",
                                                                "{ev.repo}"
                                                            }
                                                        }
                                                    } else {
                                                        let href_val = if is_rid {
                                                            format!("/radicle/{repo_open}")
                                                        } else {
                                                            "#".to_owned()
                                                        };
                                                        rsx! {
                                                            a {
                                                                class: "row-link",
                                                                href: "{href_val}",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    if is_rid {
                                                                        if let Some(mut pg) = nav_page {
                                                                            store.write().active_repo = None;
                                                                            pg.set(VecoPage::RadicleRepo(repo_open.clone()));
                                                                        }
                                                                    } else {
                                                                        open_repo_action(
                                                                            repo_open.clone(),
                                                                            RepoTab::Code,
                                                                            t_repo.clone(),
                                                                            store,
                                                                        );
                                                                    }
                                                                },
                                                                "{ev.repo}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if !ev.commit_sha.is_empty() && !ev.repo.is_empty() {
                                                a {
                                                    class: "commit-sha",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let c = t_sha.clone();
                                                        let rn = repo_for_sha.clone();
                                                        let sha = sha_open.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.open_repo(&c, rn.clone(), RepoTab::Commits).await;
                                                            if let Ok(detail) = st.fetch_commit_detail(&c, &rn, &sha).await {
                                                                st.active_commit = Some(detail);
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{sha7}"
                                                }
                                            }
                                        }
                                        div { class: "mute", "{ev.summary}" }
                                    }
                                    if !ev.timestamp.is_empty() {
                                        span { class: "activity-time", "{rel_time(&ev.timestamp)}" }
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

// ---------------------------------------------------------------------------
// Global Code Search (/search)
// ---------------------------------------------------------------------------

#[component]
pub fn GlobalSearchPage(
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut scope_repo = use_signal(String::new);
    let mut use_regex = use_signal(|| false);
    let mut mode = use_signal(|| "code".to_owned());
    let mut issue_state = use_signal(|| "open".to_owned());
    let mut patch_state = use_signal(|| "all".to_owned());
    let mut tracker_label = use_signal(String::new);
    let current = store.read().clone();
    let repos: Vec<String> = current
        .overview
        .data()
        .map(|o| o.repos.iter().map(|r| r.full_name.clone()).collect())
        .unwrap_or_default();

    let mut run_search = {
        let c = transport.clone();
        move || {
            let cur_mode = mode();
            let q = query().trim().to_owned();
            let repo_opt = Some(scope_repo()).filter(|s| !s.is_empty());
            let client = c.clone();
            match cur_mode.as_str() {
                "issues" => {
                    store.write().search_issue_hits = LoadState::Loading;
                    let opts = TrackerSearchOptions {
                        query: q,
                        repo: repo_opt,
                        state: Some(issue_state()),
                        label: Some(tracker_label().trim().to_owned()).filter(|s| !s.is_empty()),
                        limit: Some(100),
                        ..Default::default()
                    };
                    spawn(async move {
                        let mut st = store.read().clone();
                        if let Err(e) = st.search_issues(&client, &opts).await {
                            on_flash.call(Flash::error(e.message));
                        }
                        store.set(st);
                    });
                }
                "patches" => {
                    store.write().search_patch_hits = LoadState::Loading;
                    let opts = TrackerSearchOptions {
                        query: q,
                        repo: repo_opt,
                        state: Some(patch_state()),
                        label: Some(tracker_label().trim().to_owned()).filter(|s| !s.is_empty()),
                        limit: Some(100),
                        ..Default::default()
                    };
                    spawn(async move {
                        let mut st = store.read().clone();
                        if let Err(e) = st.search_patches(&client, &opts).await {
                            on_flash.call(Flash::error(e.message));
                        }
                        store.set(st);
                    });
                }
                _ => {
                    if q.is_empty() {
                        return;
                    }
                    store.write().search_hits = LoadState::Loading;
                    let opts = SearchOptions {
                        query: q,
                        repo: repo_opt,
                        commits: cur_mode == "commits",
                        regex: use_regex(),
                        limit: Some(100),
                    };
                    spawn(async move {
                        let mut st = store.read().clone();
                        if let Err(e) = st.search_with(&client, &opts).await {
                            on_flash.call(Flash::error(e.message));
                        }
                        store.set(st);
                    });
                }
            }
        }
    };

    let cur_mode = mode();
    let is_tracker_mode = cur_mode == "issues" || cur_mode == "patches";

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "search".to_owned(), size: 18 }
                        span { class: "repo-name",
                            match cur_mode.as_str() {
                                "commits" => "Commit Search",
                                "issues" => "Issue Search",
                                "patches" => "Patch Search",
                                _ => "Code Search",
                            }
                        }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "Search scope",
                    button {
                        r#type: "button",
                        class: if cur_mode == "code" { "on" } else { "" },
                        onclick: move |_| mode.set("code".to_owned()),
                        Icon { name: "code".to_owned(), size: 15 }
                        span { class: "label", "Code" }
                    }
                    button {
                        r#type: "button",
                        class: if cur_mode == "commits" { "on" } else { "" },
                        onclick: move |_| mode.set("commits".to_owned()),
                        Icon { name: "commit".to_owned(), size: 15 }
                        span { class: "label", "Commits" }
                    }
                    button {
                        r#type: "button",
                        class: if cur_mode == "issues" { "on" } else { "" },
                        onclick: move |_| mode.set("issues".to_owned()),
                        Icon { name: "issue".to_owned(), size: 15 }
                        span { class: "label", "Issues" }
                    }
                    button {
                        r#type: "button",
                        class: if cur_mode == "patches" { "on" } else { "" },
                        onclick: move |_| mode.set("patches".to_owned()),
                        Icon { name: "pr".to_owned(), size: 15 }
                        span { class: "label", "Patches" }
                    }
                }
            }
        }
        div { class: "toolbar",
            div { class: "joined",
                input {
                    placeholder: match cur_mode.as_str() {
                        "commits" => "Search commit messages…",
                        "issues" => "Search issues across repositories…",
                        "patches" => "Search patches across repositories…",
                        _ if use_regex() => "Regex pattern across repositories…",
                        _ => "Search across all repositories…",
                    },
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                    onkeydown: {
                        let mut rs = run_search.clone();
                        move |e| {
                            if e.key() == Key::Enter {
                                rs();
                            }
                        }
                    },
                }
                select {
                    aria_label: "Repository scope",
                    value: "{scope_repo}",
                    onchange: move |e| scope_repo.set(e.value()),
                    option { value: "", "All repositories" }
                    for r in &repos {
                        option { value: "{r}", "{r}" }
                    }
                }
                if is_tracker_mode {
                    if cur_mode == "patches" {
                        select {
                            aria_label: "Patch state filter",
                            value: "{patch_state}",
                            onchange: move |e| patch_state.set(e.value()),
                            option { value: "all", "All states" }
                            option { value: "open", "Open" }
                            option { value: "draft", "Draft" }
                            option { value: "merged", "Merged" }
                            option { value: "closed", "Closed" }
                        }
                    } else {
                        select {
                            aria_label: "Issue state filter",
                            value: "{issue_state}",
                            onchange: move |e| issue_state.set(e.value()),
                            option { value: "open", "Open" }
                            option { value: "closed", "Closed" }
                            option { value: "all", "All states" }
                        }
                    }
                    input {
                        placeholder: "label filter",
                        style: "max-width:130px",
                        value: "{tracker_label}",
                        oninput: move |e| tracker_label.set(e.value()),
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    aria_label: "Search",
                    onclick: move |_| run_search(),
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }
            if !is_tracker_mode {
                button {
                    r#type: "button",
                    class: if use_regex() { "gbtn sm on" } else { "gbtn sm" },
                    title: "Toggle regular expression matching",
                    onclick: move |_| use_regex.set(!use_regex()),
                    code { ".*" }
                    span { "Regex" }
                }
            }
        }
        if cur_mode == "issues" {
            match &current.search_issue_hits {
                LoadState::Ready(hits) if !hits.is_empty() => rsx! {
                    div { class: "gbox",
                        div { class: "gbox-head", span { "{hits.len()} matching issue(s)" } }
                        for h in hits {
                            {
                                let r_full = h.repo.clone();
                                let num = h.issue.number;
                                let is_open = h.issue.state == "open";
                                let t = transport.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        div { style: "display:grid;gap:4px;min-width:0",
                                            div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                Badge {
                                                    label: h.issue.state.clone(),
                                                    tone: if is_open { StatusTone::Ok } else { StatusTone::None },
                                                }
                                                a {
                                                    class: "row-link",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let c = t.clone();
                                                        let rn = r_full.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.open_repo_issue(&c, rn, num).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{h.repo}#{h.issue.number} · {h.issue.title}"
                                                }
                                                for l in &h.issue.labels {
                                                    Badge { label: l.clone(), tone: StatusTone::None }
                                                }
                                            }
                                            span { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                "by {h.issue.author} · updated {rel_time(&h.issue.updated_at)}"
                                                if let Some(ms) = &h.issue.milestone {
                                                    " · milestone: {ms}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                LoadState::Loading => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Searching issues…" } } },
                LoadState::Error(err) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "{err.message}" } } },
                LoadState::Ready(_) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "No matching issues found." } } },
                LoadState::Idle => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Run a search to find issues across repositories." } } },
            }
        } else if cur_mode == "patches" {
            match &current.search_patch_hits {
                LoadState::Ready(hits) if !hits.is_empty() => rsx! {
                    div { class: "gbox",
                        div { class: "gbox-head", span { "{hits.len()} matching patch(es)" } }
                        for h in hits {
                            {
                                let r_full = h.repo.clone();
                                let num = h.patch.number;
                                let tone = match h.patch.state.as_str() {
                                    "open" => StatusTone::Ok,
                                    "draft" => StatusTone::Warn,
                                    "closed" => StatusTone::Fail,
                                    _ => StatusTone::None,
                                };
                                let t = transport.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        div { style: "display:grid;gap:4px;min-width:0",
                                            div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                Badge { label: h.patch.state.clone(), tone }
                                                a {
                                                    class: "row-link",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let c = t.clone();
                                                        let rn = r_full.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.open_repo_patch(&c, rn, num).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{h.repo}!{h.patch.number} · {h.patch.title}"
                                                }
                                                for l in &h.patch.labels {
                                                    Badge { label: l.clone(), tone: StatusTone::None }
                                                }
                                            }
                                            span { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                code { "{h.patch.head_branch}" }
                                                " → "
                                                code { "{h.patch.base_branch}" }
                                                " · by {h.patch.author} · updated {rel_time(&h.patch.updated_at)}"
                                                if let Some(ms) = &h.patch.milestone {
                                                    " · milestone: {ms}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                LoadState::Loading => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Searching patches…" } } },
                LoadState::Error(err) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "{err.message}" } } },
                LoadState::Ready(_) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "No matching patches found." } } },
                LoadState::Idle => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Run a search to find patches across repositories." } } },
            }
        } else {
            match &current.search_hits {
                LoadState::Ready(hits) if !hits.is_empty() => rsx! {
                    div { class: "gbox",
                        div { class: "gbox-head", span { "{hits.len()} matching result(s)" } }
                        for h in hits {
                            {
                                let r_full = h.repo.clone();
                                let f_path = h.path.clone();
                                let line_n = h.line_no as usize;
                                let is_commit = h.kind == "commit" || !h.commit_oid.is_empty();
                                let commit_sha = if h.commit_oid.is_empty() {
                                    h.path.clone()
                                } else {
                                    h.commit_oid.clone()
                                };
                                let t = transport.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        div { style: "display:grid;gap:4px;min-width:0",
                                            a {
                                                class: "row-link",
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    let c = t.clone();
                                                    let rn = r_full.clone();
                                                    let fp = f_path.clone();
                                                    let csha = commit_sha.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        if is_commit && !csha.is_empty() {
                                                            st.open_repo(&c, rn.clone(), RepoTab::Commits).await;
                                                            if let Ok(detail) = st.fetch_commit_detail(&c, &rn, &csha).await {
                                                                st.active_commit = Some(detail);
                                                            }
                                                        } else {
                                                            st.open_repo(&c, rn.clone(), RepoTab::Code).await;
                                                            let gref = st.active_ref.clone();
                                                            if let Ok(b) = st.fetch_blob(&c, &rn, gref.as_deref(), &fp).await {
                                                                st.blob = Some(b);
                                                                st.pending_line = Some(line_n.max(1));
                                                            }
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                if is_commit {
                                                    "{h.repo} · commit {h.commit_oid.chars().take(10).collect::<String>()}"
                                                } else {
                                                    "{h.repo} · {h.path}#L{h.line_no}"
                                                }
                                            }
                                            code { class: "mute", "{h.snippet}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                LoadState::Loading => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Searching…" } } },
                LoadState::Error(err) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "{err.message}" } } },
                LoadState::Ready(_) => rsx! { div { class: "gbox", div { class: "gbox-body empty", "No matches found." } } },
                LoadState::Idle => rsx! { div { class: "gbox", div { class: "gbox-body empty", "Enter a query to search repository source code or commits." } } },
            }
        }
    }
}

#[cfg(test)]
mod radicle_event_tests {
    use super::{
        GitFolder, GitRepoSummary, build_folder_tree, classify_event_category, find_folder_node,
        parse_live_event_msg,
    };

    #[test]
    fn find_folder_node_matches_segments_case_insensitively() {
        let folders = vec![GitFolder {
            root: "acme".to_owned(),
            path: "Infra/Nix".to_owned(),
            full_path: "acme/Infra/Nix".to_owned(),
            has_repo: true,
        }];
        let root_repo = GitRepoSummary {
            is_root_repo: true,
            owner: String::new(),
            name: "acme".to_owned(),
            full_name: "acme".to_owned(),
            ..Default::default()
        };
        let repo = GitRepoSummary {
            owner: "acme/Infra/Nix".to_owned(),
            name: "flake".to_owned(),
            full_name: "acme/Infra/Nix/flake".to_owned(),
            ..Default::default()
        };
        let tree = build_folder_tree("acme", &folders, &[&root_repo, &repo]);
        assert!(tree.has_repo);
        assert!(find_folder_node(&tree, "Infra/Nix").is_some());
        assert_eq!(
            find_folder_node(&tree, "infra/nix").map(|n| (n.repo_count, n.has_repo)),
            Some((1, true))
        );
        assert_eq!(
            find_folder_node(&tree, "INFRA/NIX").map(|n| n.path.as_str()),
            Some("Infra/Nix")
        );
        assert!(find_folder_node(&tree, "infra/missing").is_none());
    }

    #[test]
    fn classifies_and_parses_all_radicle_live_events() {
        for kind in [
            "refs_fetched",
            "refs_synced",
            "seed_discovered",
            "seed_dropped",
            "peer_connected",
            "peer_disconnected",
            "local_refs_announced",
        ] {
            assert_eq!(classify_event_category(kind), "radicle");
        }
        let msg = serde_json::json!({
            "event": "radicle",
            "data": "{\"kind\":\"local_refs_announced\",\"rid\":\"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5\",\"remote\":\"z6MkPeer\",\"detail\":\"local refs announced\"}"
        });
        let ev = parse_live_event_msg(&msg).expect("radicle event should parse");
        assert_eq!(ev.category, "radicle");
        assert_eq!(ev.event_type, "local_refs_announced");
        assert_eq!(ev.repo, "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5");
        assert_eq!(ev.actor, "z6MkPeer");
        assert_eq!(ev.summary, "local refs announced");
    }

    #[test]
    fn parses_veco_snake_case_live_events() {
        let push_msg = serde_json::json!({
            "event": "push",
            "data": "{\"repo_path\":\"alice/demo\",\"actor\":\"alice\",\"updates\":[{\"ref_name\":\"refs/heads/main\",\"new_oid\":\"deadbeef123456\"}]}"
        });
        let push_ev = parse_live_event_msg(&push_msg).expect("push event should parse");
        assert_eq!(push_ev.category, "push");
        assert_eq!(push_ev.repo, "alice/demo");
        assert_eq!(push_ev.ref_name, "refs/heads/main");
        assert_eq!(push_ev.commit_sha, "deadbeef123456");

        let moved_msg = serde_json::json!({
            "event": "repo_moved",
            "data": "{\"new_path\":\"org/moved-demo\",\"actor\":\"alice\"}"
        });
        let moved_ev = parse_live_event_msg(&moved_msg).expect("repo_moved should parse");
        assert_eq!(moved_ev.category, "repo");
        assert_eq!(moved_ev.repo, "org/moved-demo");

        assert_eq!(classify_event_category("repo_created"), "repo");
        assert_eq!(classify_event_category("cob_changed"), "cob");
        assert_eq!(classify_event_category("ci_status_updated"), "ci");
    }
}

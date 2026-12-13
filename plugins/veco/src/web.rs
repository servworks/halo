//! Dioxus web plugin for `veco` (Git, Radicle & Forge) with lazy per-tab repo hydration.

use crate::protocol::{CreateIssueReq, CreatePatReq, CreateRepoReq, GitRepoSummary, RepoTab};
use crate::state::{LoadState, VecoStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, SshKeysPanel},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default)]
pub struct VecoWebPlugin;

impl HaloWebPlugin for VecoWebPlugin {
    fn id(&self) -> &'static str {
        "veco"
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

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        let mut items = vec![
            ("tokens".to_owned(), "Tokens & SSH".to_owned()),
            ("trash".to_owned(), "Trash".to_owned()),
        ];
        if is_admin {
            items.push(("ops".to_owned(), "Site Administration".to_owned()));
        }
        items
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let signed_in = host
            .session
            .as_ref()
            .and_then(|s| s.identity.user.as_deref())
            .is_some_and(|u| !u.is_empty());
        rsx! {
            VecoView {
                transport: host.transport,
                active_tab: host.active_tab,
                signed_in,
                on_flash,
            }
        }
    }
}

fn fmt_when(iso: &str) -> String {
    if iso.len() >= 16 {
        iso[..16].replace('T', " ")
    } else if !iso.is_empty() {
        iso.to_owned()
    } else {
        "—".to_owned()
    }
}

#[derive(Clone, Default)]
struct NsNode {
    name: String,
    path: String,
    repo_count: usize,
    children: BTreeMap<String, NsNode>,
}

fn build_namespace_tree(repos: &[GitRepoSummary]) -> NsNode {
    let mut root = NsNode {
        name: String::new(),
        path: String::new(),
        repo_count: repos.len(),
        children: BTreeMap::new(),
    };
    for r in repos {
        let owner = r.owner.trim_matches('/');
        if owner.is_empty() {
            continue;
        }
        let mut cur = &mut root;
        let mut acc = String::new();
        for seg in owner.split('/').filter(|s| !s.is_empty()) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            cur = cur
                .children
                .entry(seg.to_owned())
                .or_insert_with(|| NsNode {
                    name: seg.to_owned(),
                    path: acc.clone(),
                    repo_count: 0,
                    children: BTreeMap::new(),
                });
            cur.repo_count += 1;
        }
    }
    root
}

fn render_ns_nodes(
    node: &NsNode,
    active_ns: &str,
    ns_filter: &str,
    mut selected_ns: Signal<String>,
) -> Element {
    let q = ns_filter.trim().to_lowercase();
    let kids: Vec<&NsNode> = node
        .children
        .values()
        .filter(|c| q.is_empty() || c.path.to_lowercase().contains(&q))
        .collect();
    rsx! {
        for child in kids {
            {
                let p = child.path.clone();
                let is_active = active_ns.eq_ignore_ascii_case(&child.path);
                let row_cls = if is_active { "ns-tree-row on" } else { "ns-tree-row" };
                let cnt_cls = if child.repo_count == 0 { "ns-tree-cnt is-zero" } else { "ns-tree-cnt" };
                if !child.children.is_empty() {
                    rsx! {
                        details { class: "ns-tree-dir", open: true,
                            summary { class: "{row_cls}",
                                a {
                                    class: "ns-tree-link",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        selected_ns.set(p.clone());
                                    },
                                    Icon { name: "folder".to_owned(), size: 14 }
                                    span { "{child.name}" }
                                }
                                span { class: "{cnt_cls}", "{child.repo_count}" }
                            }
                            div { class: "ns-tree-children",
                                {render_ns_nodes(child, active_ns, ns_filter, selected_ns)}
                            }
                        }
                    }
                } else {
                    let leaf_cls = if is_active { "ns-tree-row ns-tree-leaf on" } else { "ns-tree-row ns-tree-leaf" };
                    rsx! {
                        div { class: "{leaf_cls}",
                            span { class: "ns-tree-spacer", aria_hidden: "true" }
                            a {
                                class: "ns-tree-link",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    selected_ns.set(p.clone());
                                },
                                Icon { name: "folder".to_owned(), size: 14 }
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

#[component]
pub fn VecoView(
    transport: BrowserTransport,
    active_tab: String,
    signed_in: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(VecoStore::default);
    let mut loaded = use_signal(|| false);
    let mut explore_subtab = use_signal(|| "repos".to_owned());
    let mut selected_ns = use_signal(String::new);
    let mut ns_filter = use_signal(String::new);
    let mut kind_filter = use_signal(|| "all".to_owned());
    let mut sort_by = use_signal(|| "updated".to_owned());
    let mut repo_owner = use_signal(String::new);
    let mut repo_name = use_signal(String::new);
    let mut repo_desc = use_signal(String::new);
    let mut repo_private = use_signal(|| false);
    let mut search_q = use_signal(String::new);
    let mut pat_name = use_signal(String::new);
    let mut issue_title = use_signal(String::new);
    let mut issue_body = use_signal(String::new);

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();

    if active_tab == "tokens" {
        return rsx! {
            PageBand {
                title: "Tokens & SSH Keys".to_owned(),
                icon: "key".to_owned(),
                summary: rsx! { span { "Personal access tokens and SSH public keys for git.bresilla.com" } },
            }
            if let Some(pat) = &current.last_pat {
                div { class: "token-banner",
                    b { "New personal access token ({pat.name}) — copy now, it is never shown again" }
                    div { class: "cmd", pre { "{pat.token}" } }
                }
            }
            section { class: "set",
                h3 { "Personal Access Tokens" }
                div {
                    div { class: "toolbar",
                        details { class: "reveal",
                            summary {
                                Icon { name: "plus".to_owned(), size: 15 }
                                "Create PAT"
                            }
                            div { class: "panel",
                                div { class: "stack",
                                    div { class: "fields",
                                        label { "token name" }
                                        input { placeholder: "ci-read", value: "{pat_name}", oninput: move |e| pat_name.set(e.value()) }
                                    }
                                    div { class: "actions",
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let req = CreatePatReq { name: pat_name(), scopes: vec!["repo:read".to_owned()] };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.create_pat(&client, req).await {
                                                                Ok(_) => {
                                                                    pat_name.set(String::new());
                                                                    on_flash.call(Flash::success("PAT created"));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Create PAT"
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
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    if active_tab == "search" {
        return rsx! {
            PageBand {
                title: "Code Search".to_owned(),
                icon: "search".to_owned(),
                summary: rsx! { span { "Full-text search across all indexed repositories" } },
            }
            div { class: "toolbar",
                div { class: "joined",
                    input {
                        placeholder: "Search across repositories…",
                        value: "{search_q}",
                        oninput: move |e| search_q.set(e.value()),
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "ghost",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let q = search_q();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.search(&client, &q).await {
                                            Ok(_) => store.set(st),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                },
                                Icon { name: "search".to_owned(), size: 15 }
                            }
                        }
                    }
                }
            }
            if let LoadState::Ready(hits) = &current.search_hits {
                div { class: "gbox",
                    div { class: "gbox-head", b { "Matches ({hits.len()})" } }
                    if hits.is_empty() {
                        div { class: "gbox-body empty", "No matching code found." }
                    } else {
                        div { class: "flex-list",
                            for h in hits {
                                div { class: "flex-item",
                                    div { class: "flex-item-main",
                                        div { class: "flex-item-title",
                                            b { "{h.repo}" }
                                            span { class: "mute", "{h.path}:{h.line_no}" }
                                        }
                                        pre { style: "margin-top:6px", "{h.snippet}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
    }

    if active_tab == "trash" {
        let count = current.overview.data().map(|o| o.trash.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Trash".to_owned(),
                icon: "trash".to_owned(),
                summary: rsx! { span { "{count} soft-deleted repositories" } },
            }
            if let Some(ov) = current.overview.data() {
                section { class: "set",
                    h3 { "Repository trash" span { class: "note", "{ov.trash.len()}" } }
                    div {
                        if ov.trash.is_empty() {
                            div { class: "empty", "Trash is empty." }
                        } else {
                            table {
                                thead { tr { th { "Repository" } th { "Deleted" } th { class: "num", "Actions" } } }
                                tbody {
                                    for item in &ov.trash {
                                        {
                                            let tid1 = item.id.clone();
                                            let tid2 = item.id.clone();
                                            let c1 = transport.clone();
                                            let c2 = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { b { "{item.full_name}" } }
                                                    td { class: "mute", "{item.deleted_at}" }
                                                    td { class: "num",
                                                        div { class: "inline-actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    let client = c1.clone();
                                                                    let id = tid1.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.restore_trash(&client, &id).await {
                                                                            Ok(res) => {
                                                                                store.set(st);
                                                                                on_flash.call(Flash::success(res.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    });
                                                                },
                                                                "Restore"
                                                            }
                                                            ConfirmButton {
                                                                label: "Purge".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c2.clone();
                                                                    let id = tid2.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.purge_trash(&client, &id).await {
                                                                            Ok(res) => {
                                                                                store.set(st);
                                                                                on_flash.call(Flash::success(res.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    });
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
        };
    }

    if active_tab == "ops" {
        let c1 = transport.clone();
        let c2 = transport.clone();
        return rsx! {
            PageBand {
                title: "Site Administration".to_owned(),
                icon: "settings".to_owned(),
                summary: rsx! { span { "Forge health diagnostics and access control audit log" } },
            }
            div { class: "toolbar",
                div { class: "inline-actions",
                    button {
                        r#type: "button",
                        class: "gbtn",
                        onclick: move |_| {
                            let client = c1.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.load_doctor(&client).await {
                                    Ok(_) => store.set(st),
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                            });
                        },
                        "Run Doctor & Stats"
                    }
                    button {
                        r#type: "button",
                        class: "gbtn ghost",
                        onclick: move |_| {
                            let client = c2.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.load_acl_audit(&client).await {
                                    Ok(_) => store.set(st),
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                            });
                        },
                        "Load ACL Audit"
                    }
                }
            }
            if let LoadState::Ready(doc) = &current.doctor {
                section { class: "set",
                    h3 { "Doctor report" }
                    div { pre { "{serde_json::to_string_pretty(doc).unwrap_or_default()}" } }
                }
            }
            if let LoadState::Ready(entries) = &current.acl_audit {
                section { class: "set",
                    h3 { "ACL Audit" span { class: "note", "{entries.len()} entries" } }
                    div {
                        table {
                            thead { tr { th { "At" } th { "Actor" } th { "Action" } th { "Resource" } th { "Allowed" } } }
                            tbody {
                                for e in entries {
                                    tr {
                                        td { class: "mute", "{e.at}" }
                                        td { "{e.actor}" }
                                        td { code { "{e.action}" } }
                                        td { code { "{e.resource}" } }
                                        td { Badge { label: if e.allowed { "allow" } else { "deny" }, tone: if e.allowed { StatusTone::Ok } else { StatusTone::Fail } } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
    }

    // Active repository workspace view (.band.repo-band + .tabs + .cols)
    if let Some(active) = &current.active_repo {
        let active_clone = active.clone();
        let owner_click = active.owner.clone();
        return rsx! {
            div { class: "band repo-band",
                div { class: "head",
                    div { class: "repo-title-row",
                        div { class: "repo-title-name",
                            Icon { name: if active.private { "private".to_owned() } else { "repo".to_owned() }, size: 19 }
                            a {
                                class: "repo-owner",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    selected_ns.set(owner_click.clone());
                                    let mut st = store.write();
                                    st.active_repo = None;
                                    st.blob = None;
                                },
                                "{active.owner}"
                            }
                            span { class: "repo-sep", "/" }
                            span { class: "repo-name", "{active.name}" }
                            span { class: "repo-label-pill", if active.private { "Private" } else { "Public" } }
                        }
                        div { class: "repo-header-actions",
                            button {
                                r#type: "button",
                                class: "gbtn sm",
                                onclick: move |_| {
                                    let mut st = store.write();
                                    st.active_repo = None;
                                    st.blob = None;
                                },
                                "← Explore"
                            }
                        }
                    }
                }
                nav { class: "tabs", aria_label: "Repository tabs",
                    for (tab_val, label) in [
                        (RepoTab::Code, "Code"),
                        (RepoTab::Commits, "Commits"),
                        (RepoTab::Issues, "Issues"),
                        (RepoTab::Patches, "Patches"),
                        (RepoTab::Releases, "Releases"),
                        (RepoTab::Wiki, "Wiki"),
                        (RepoTab::Mirrors, "Mirrors"),
                        (RepoTab::Radicle, "Radicle"),
                        (RepoTab::Settings, "Settings"),
                    ] {
                        {
                            let c = transport.clone();
                            let cls = if current.active_tab == tab_val { "on" } else { "" };
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "{cls}",
                                    onclick: move |_| {
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.active_tab = tab_val;
                                            st.load_active_tab(&client).await;
                                            store.set(st);
                                        });
                                    },
                                    span { class: "label", "{label}" }
                                }
                            }
                        }
                    }
                }
            }

            match current.active_tab {
                RepoTab::Code => rsx! {
                    div { class: "cols",
                        div {
                            if let LoadState::Ready(tree) = &current.tree {
                                div { class: "gbox",
                                    div { class: "gbox-head",
                                        span {
                                            Icon { name: "repo".to_owned(), size: 14 }
                                            " "
                                            b { "{tree.git_ref}" }
                                            if !tree.path.is_empty() {
                                                span { class: "mute", " / {tree.path}" }
                                            }
                                        }
                                        span { class: "mute", "{tree.entries.len()} items" }
                                    }
                                    table { class: "tree-table",
                                        tbody {
                                            if !tree.path.is_empty() {
                                                {
                                                    let parent = tree
                                                        .path
                                                        .rsplit_once('/')
                                                        .map(|(p, _)| p.to_owned())
                                                        .unwrap_or_default();
                                                    let rfull = active_clone.full_name.clone();
                                                    let gref = current.active_ref.clone();
                                                    let c = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { colspan: "3",
                                                                a {
                                                                    href: "#",
                                                                    onclick: move |e| {
                                                                        e.prevent_default();
                                                                        let client = c.clone();
                                                                        let repo = rfull.clone();
                                                                        let rref = gref.clone();
                                                                        let p = parent.clone();
                                                                        spawn(async move {
                                                                            let st = store.read().clone();
                                                                            if let Ok(t) = st.fetch_tree(&client, &repo, rref.as_deref(), &p).await {
                                                                                let mut w = store.write();
                                                                                w.tree = LoadState::Ready(t);
                                                                                w.blob = None;
                                                                            }
                                                                        });
                                                                    },
                                                                    ".."
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            for entry in &tree.entries {
                                                {
                                                    let epath = entry.path.clone();
                                                    let is_tree = entry.kind == "tree";
                                                    let rfull = active_clone.full_name.clone();
                                                    let gref = current.active_ref.clone();
                                                    let c = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                a {
                                                                    href: "#",
                                                                    onclick: move |e| {
                                                                        e.prevent_default();
                                                                        let client = c.clone();
                                                                        let repo = rfull.clone();
                                                                        let rref = gref.clone();
                                                                        let p = epath.clone();
                                                                        spawn(async move {
                                                                            let st = store.read().clone();
                                                                            if is_tree {
                                                                                if let Ok(t) = st.fetch_tree(&client, &repo, rref.as_deref(), &p).await {
                                                                                    let mut w = store.write();
                                                                                    w.tree = LoadState::Ready(t);
                                                                                    w.blob = None;
                                                                                }
                                                                            } else if let Ok(b) = st.fetch_blob(&client, &repo, rref.as_deref(), &p).await {
                                                                                store.write().blob = Some(b);
                                                                            }
                                                                        });
                                                                    },
                                                                    Icon { name: if is_tree { "folder".to_owned() } else { "code".to_owned() }, size: 15 }
                                                                    " {entry.name}"
                                                                }
                                                            }
                                                            td { class: "mute", "{entry.kind}" }
                                                            td { class: "num mute", "{format_bytes(entry.size)}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(blob) = &current.blob {
                                    div { class: "gbox", style: "margin-top:16px",
                                        div { class: "gbox-head",
                                            b { "{blob.path}" }
                                            span { class: "mute", "{format_bytes(blob.size)}" }
                                        }
                                        div { class: "gbox-body",
                                            if let Some(md) = &blob.markdown_html {
                                                div { class: "markdown-body", dangerous_inner_html: "{md}" }
                                            } else if let Some(hl) = &blob.highlighted_html {
                                                div { dangerous_inner_html: "{hl}" }
                                            } else if let Some(raw) = &blob.raw_text {
                                                pre { "{raw}" }
                                            }
                                        }
                                    }
                                } else if let Some(md) = &tree.readme_html {
                                    div { class: "gbox", style: "margin-top:16px",
                                        div { class: "gbox-head", b { "README.md" } }
                                        div { class: "gbox-body markdown-body", dangerous_inner_html: "{md}" }
                                    }
                                }
                            } else {
                                div { class: "gbox", div { class: "gbox-body empty", "Loading repository tree…" } }
                            }
                        }
                        aside { class: "side",
                            div { class: "gbox",
                                div { class: "gbox-head", b { "About" } }
                                div { class: "gbox-body",
                                    if active.description.is_empty() {
                                        p { class: "mute", style: "margin:0", "No description provided." }
                                    } else {
                                        p { style: "margin:0 0 10px", "{active.description}" }
                                    }
                                    div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                        "Default branch: " code { "{active.default_branch}" }
                                    }
                                }
                            }
                            if !active.languages.is_empty() {
                                div { class: "gbox",
                                    div { class: "gbox-head", b { "Languages" } }
                                    div { class: "gbox-body",
                                        div { class: "lang-bar",
                                            for lang in &active.languages {
                                                i { style: "width: {lang.percent}%; background: {lang.color};" }
                                            }
                                        }
                                        div { class: "lang-legend",
                                            for lang in &active.languages {
                                                span {
                                                    i { class: "lang-dot", style: "background: {lang.color};" }
                                                    b { "{lang.name}" }
                                                    " {lang.percent:.1}%"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Commits => rsx! {
                    if let LoadState::Ready(commits) = &current.commits {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Commits ({commits.len()})" } }
                            if commits.is_empty() {
                                div { class: "gbox-body empty", "No commits yet." }
                            } else {
                                div { class: "flex-list",
                                    for cm in commits {
                                        div { class: "flex-item",
                                            div { class: "flex-item-main",
                                                div { class: "flex-item-title", b { "{cm.message}" } }
                                                div { class: "flex-item-meta", span { "{cm.author} · {fmt_when(&cm.date)}" } }
                                            }
                                            div { class: "flex-item-side", code { "{cm.short_sha}" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Issues => rsx! {
                    if signed_in {
                        div { class: "toolbar",
                            details { class: "reveal",
                                summary { Icon { name: "plus".to_owned(), size: 15 } "New issue" }
                                div { class: "panel",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "title" }
                                            input { placeholder: "Issue title", value: "{issue_title}", oninput: move |e| issue_title.set(e.value()) }
                                            label { "body" }
                                            input { placeholder: "Description", value: "{issue_body}", oninput: move |e| issue_body.set(e.value()) }
                                        }
                                        div { class: "actions",
                                            {
                                                let rfull = active_clone.full_name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let repo = rfull.clone();
                                                            let req = CreateIssueReq { title: issue_title(), body: issue_body(), labels: Vec::new() };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_issue(&client, repo, req).await {
                                                                    Ok(res) => {
                                                                        issue_title.set(String::new());
                                                                        issue_body.set(String::new());
                                                                        on_flash.call(Flash::success(res.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Open issue"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let LoadState::Ready(issues) = &current.issues {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Issues ({issues.len()})" } }
                            if issues.is_empty() {
                                div { class: "gbox-body empty", "No issues yet." }
                            } else {
                                div { class: "flex-list",
                                    for iss in issues {
                                        div { class: "flex-item",
                                            div { class: "flex-item-main",
                                                div { class: "flex-item-title", b { "#{iss.number} {iss.title}" } }
                                                div { class: "flex-item-meta", span { "{iss.state} by {iss.author}" } }
                                            }
                                            div { class: "flex-item-side",
                                                Badge { label: iss.state.clone(), tone: if iss.state == "open" { StatusTone::Ok } else { StatusTone::None } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Patches => rsx! {
                    if let LoadState::Ready(patches) = &current.patches {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Patches ({patches.len()})" } }
                            if patches.is_empty() {
                                div { class: "gbox-body empty", "No patches yet." }
                            } else {
                                div { class: "flex-list",
                                    for p in patches {
                                        div { class: "flex-item",
                                            div { class: "flex-item-main",
                                                div { class: "flex-item-title", b { "!{p.number} {p.title}" } }
                                                div { class: "flex-item-meta", span { "{p.head_branch} → {p.base_branch} · {p.author}" } }
                                            }
                                            div { class: "flex-item-side",
                                                Badge { label: p.state.clone(), tone: if p.state == "open" { StatusTone::Ok } else { StatusTone::None } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Releases => rsx! {
                    if let LoadState::Ready(rels) = &current.releases {
                        if rels.is_empty() {
                            div { class: "gbox", div { class: "gbox-body empty", "No releases published yet." } }
                        } else {
                            for rel in rels {
                                div { class: "gbox", style: "margin-bottom:14px",
                                    div { class: "gbox-head",
                                        b { "{rel.tag_name} — {rel.title}" }
                                        span { class: "mute", "{fmt_when(&rel.published_at)}" }
                                    }
                                    div { class: "gbox-body",
                                        if let Some(html) = &rel.body_html {
                                            div { class: "markdown-body", dangerous_inner_html: "{html}" }
                                        }
                                        for asset in &rel.assets {
                                            div {
                                                a { href: "{asset.download_url}", "{asset.name} ({format_bytes(asset.size_bytes)})" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Wiki => rsx! {
                    if let LoadState::Ready(pages) = &current.wiki {
                        if pages.is_empty() {
                            div { class: "gbox", div { class: "gbox-body empty", "No wiki pages yet." } }
                        } else {
                            for pg in pages {
                                div { class: "gbox", style: "margin-bottom:14px",
                                    div { class: "gbox-head", b { "{pg.title}" } }
                                    if let Some(html) = &pg.html {
                                        div { class: "gbox-body markdown-body", dangerous_inner_html: "{html}" }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Mirrors => rsx! {
                    if let LoadState::Ready(mirrors) = &current.mirrors {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Mirrors ({mirrors.len()})" } }
                            if mirrors.is_empty() {
                                div { class: "gbox-body empty", "No mirrors configured for this repository." }
                            } else {
                                div { class: "flex-list",
                                    for m in mirrors {
                                        div { class: "flex-item",
                                            div { class: "flex-item-main", code { "{m.url}" } }
                                            div { class: "flex-item-side",
                                                Badge { label: format!("{} ({})", m.mode, m.status), tone: if m.status == "ok" { StatusTone::Ok } else { StatusTone::Warn } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Radicle => rsx! {
                    if let LoadState::Ready(rad) = &current.radicle {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Radicle P2P" } }
                            div { class: "gbox-body",
                                p { b { "RID: " } code { "{rad.rid.as_deref().unwrap_or(\"unpublished\")}" } }
                                p { class: "mute", "Node online: {rad.node_online} · Seeds: {rad.seeds.join(\", \")}" }
                            }
                        }
                    }
                },
                RepoTab::Settings => rsx! {
                    if let LoadState::Ready(set) = &current.settings {
                        div { class: "gbox",
                            div { class: "gbox-head", b { "Webhooks ({set.webhooks.len()})" } }
                            if set.webhooks.is_empty() {
                                div { class: "gbox-body empty", "No webhooks configured." }
                            } else {
                                div { class: "flex-list",
                                    for hook in &set.webhooks {
                                        {
                                            let rfull = active_clone.full_name.clone();
                                            let hid = hook.id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "flex-item",
                                                    div { class: "flex-item-main", code { "{hook.url}" } }
                                                    div { class: "flex-item-side",
                                                        button {
                                                            r#type: "button",
                                                            class: "gbtn sm",
                                                            onclick: move |_| {
                                                                let client = c.clone();
                                                                let repo = rfull.clone();
                                                                let id = hid.clone();
                                                                spawn(async move {
                                                                    let st = store.read().clone();
                                                                    match st.replay_webhook(&client, &repo, &id).await {
                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "Replay"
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
                },
            }
        };
    }

    // Default Explore (/): centered .band.band-center + 2-column .ns-browser-grid + .gbox.ns-repo-box .flex-list
    let all_repos = current
        .overview
        .data()
        .map(|o| o.repos.as_slice())
        .unwrap_or(&[]);
    let all_orgs = current
        .overview
        .data()
        .map(|o| o.orgs.as_slice())
        .unwrap_or(&[]);
    let ns_tree = build_namespace_tree(all_repos);
    let active_ns = selected_ns();
    let kind = kind_filter();
    let sort = sort_by();
    let q = current.repo_filter.trim().to_lowercase();

    let count_mirrored = all_repos.iter().filter(|r| r.mirrors_count > 0).count();
    let count_radicle = all_repos.iter().filter(|r| r.radicle_published).count();
    let count_private = all_repos.iter().filter(|r| r.private).count();

    let mut filtered: Vec<&GitRepoSummary> = all_repos
        .iter()
        .filter(|r| {
            if !active_ns.is_empty() {
                let low_owner = r.owner.to_lowercase();
                let low_ns = active_ns.to_lowercase();
                if low_owner != low_ns && !low_owner.starts_with(&format!("{low_ns}/")) {
                    return false;
                }
            }
            match kind.as_str() {
                "mirrored" if r.mirrors_count == 0 => return false,
                "radicle" if !r.radicle_published => return false,
                "private" if !r.private => return false,
                _ => {}
            }
            if !q.is_empty() {
                let hay = format!("{} {} {}", r.full_name, r.description, r.topics.join(" "))
                    .to_lowercase();
                if !hay.contains(&q) {
                    return false;
                }
            }
            true
        })
        .collect();

    match sort.as_str() {
        "stars" => filtered.sort_by(|a, b| {
            b.stars
                .cmp(&a.stars)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        }),
        "name" => filtered.sort_by(|a, b| a.full_name.cmp(&b.full_name)),
        _ => filtered.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
    }

    let sub = explore_subtab();

    rsx! {
        div { class: "band band-center",
            nav { class: "tabs", aria_label: "Explore navigation",
                button {
                    r#type: "button",
                    class: if sub == "repos" { "on" } else { "" },
                    onclick: move |_| explore_subtab.set("repos".to_owned()),
                    Icon { name: "repo".to_owned(), size: 15 }
                    span { class: "label", "Repositories" }
                }
                button {
                    r#type: "button",
                    class: if sub == "orgs" { "on" } else { "" },
                    onclick: move |_| explore_subtab.set("orgs".to_owned()),
                    Icon { name: "org".to_owned(), size: 15 }
                    span { class: "label", "Organizations" }
                }
            }
        }

        if sub == "orgs" {
            div { class: "gbox",
                if all_orgs.is_empty() {
                    div { class: "gbox-body empty", "No organizations yet." }
                } else {
                    div { class: "flex-list",
                        for org in all_orgs {
                            {
                                let oname = org.name.clone();
                                rsx! {
                                    div { class: "flex-item",
                                        div { class: "flex-item-main",
                                            div { class: "flex-item-title",
                                                Icon { name: "org".to_owned(), size: 16 }
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        selected_ns.set(oname.clone());
                                                        explore_subtab.set("repos".to_owned());
                                                    },
                                                    b { "{org.name}" }
                                                }
                                                if !org.visibility.is_empty() {
                                                    Badge { label: org.visibility.clone(), tone: StatusTone::None }
                                                }
                                            }
                                            if !org.description.is_empty() {
                                                p { class: "flex-item-desc", "{org.description}" }
                                            }
                                        }
                                        div { class: "flex-item-side",
                                            span { "{org.members.len()} members" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            div { class: "ns-browser-grid",
                aside { class: "ns-tree-panel ns-tree-side", aria_label: "Namespaces",
                    div { class: "ns-tree-head",
                        span { class: "ns-tree-title",
                            Icon { name: "folder".to_owned(), size: 14 }
                            span { "Namespaces" }
                        }
                    }
                    input {
                        r#type: "search",
                        class: "ns-tree-filter",
                        placeholder: "Filter namespaces…",
                        value: "{ns_filter}",
                        oninput: move |e| ns_filter.set(e.value()),
                    }
                    nav { class: "ns-tree-list", aria_label: "All namespaces",
                        div {
                            class: if active_ns.is_empty() { "ns-tree-row ns-tree-leaf ns-tree-root on" } else { "ns-tree-row ns-tree-leaf ns-tree-root" },
                            span { class: "ns-tree-spacer", aria_hidden: "true" }
                            a {
                                class: "ns-tree-link",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    selected_ns.set(String::new());
                                },
                                Icon { name: "repo".to_owned(), size: 14 }
                                span { "All repositories" }
                            }
                            span { class: "ns-tree-cnt", "{all_repos.len()}" }
                        }
                        {render_ns_nodes(&ns_tree, &active_ns, &ns_filter(), selected_ns)}
                    }
                }
                div { class: "ns-browser-main",
                    if !active_ns.is_empty() {
                        div { class: "ns-path-bar",
                            div { class: "ns-crumbs",
                                Icon { name: "folder".to_owned(), size: 15 }
                                a {
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        selected_ns.set(String::new());
                                    },
                                    "All"
                                }
                                span { class: "mute", "/" }
                                b { "{active_ns}" }
                            }
                        }
                    }
                    div { class: "toolbar",
                        div { class: "joined",
                            input {
                                placeholder: "Search repos...",
                                value: "{current.repo_filter}",
                                oninput: move |e| store.write().repo_filter = e.value(),
                            }
                            button { r#type: "button", class: "ghost", aria_label: "Search", Icon { name: "search".to_owned(), size: 15 } }
                        }
                        div { class: "inline ghost-selects",
                            select {
                                aria_label: "Filter repositories",
                                value: "{kind}",
                                onchange: move |e| kind_filter.set(e.value()),
                                option { value: "all", "Filter ({all_repos.len()})" }
                                option { value: "mirrored", "Mirrored ({count_mirrored})" }
                                option { value: "radicle", "Radicle ({count_radicle})" }
                                if signed_in {
                                    option { value: "private", "Private ({count_private})" }
                                }
                            }
                            select {
                                aria_label: "Sort repositories",
                                value: "{sort}",
                                onchange: move |e| sort_by.set(e.value()),
                                option { value: "updated", "Sort: Updated" }
                                option { value: "stars", "Sort: Stars" }
                                option { value: "name", "Sort: Name" }
                            }
                        }
                        if signed_in {
                            details { class: "reveal",
                                summary {
                                    Icon { name: "plus".to_owned(), size: 15 }
                                    "New repository"
                                }
                                div { class: "panel",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "owner" }
                                            input { placeholder: "bresilla", value: "{repo_owner}", oninput: move |e| repo_owner.set(e.value()) }
                                            label { "repository name" }
                                            input { placeholder: "my-tool", value: "{repo_name}", oninput: move |e| repo_name.set(e.value()) }
                                            label { "description" }
                                            input { placeholder: "Short description", value: "{repo_desc}", oninput: move |e| repo_desc.set(e.value()) }
                                        }
                                        div { class: "options",
                                            label { class: "choice",
                                                input { r#type: "radio", name: "vis", checked: !repo_private(), onchange: move |_| repo_private.set(false) }
                                                b { "Public" }
                                                span { "visible to everyone, eligible for GitHub mirror and Radicle publishing" }
                                            }
                                            label { class: "choice",
                                                input { r#type: "radio", name: "vis", checked: repo_private(), onchange: move |_| repo_private.set(true) }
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
                                                            let client = c.clone();
                                                            let req = CreateRepoReq { owner: repo_owner(), name: repo_name(), description: repo_desc(), private: repo_private() };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_repo(&client, req).await {
                                                                    Ok(res) => {
                                                                        repo_name.set(String::new());
                                                                        repo_desc.set(String::new());
                                                                        on_flash.call(Flash::success(res.message));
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
                        }
                    }
                    div { class: "gbox ns-repo-box",
                        if filtered.is_empty() {
                            div { class: "gbox-body empty", "No repositories match this filter." }
                        } else {
                            div { class: "flex-list",
                                for r in filtered {
                                    {
                                        let full = r.full_name.clone();
                                        let c = transport.clone();
                                        let primary_lang = r.languages.first();
                                        rsx! {
                                            div { class: "flex-item",
                                                div { class: "flex-item-main",
                                                    div { class: "flex-item-title",
                                                        Icon { name: if r.private { "private".to_owned() } else { "repo".to_owned() }, size: 16 }
                                                        a {
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                let client = c.clone();
                                                                let f = full.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    st.open_repo(&client, f, RepoTab::Code).await;
                                                                    store.set(st);
                                                                });
                                                            },
                                                            if !r.owner.is_empty() {
                                                                span { class: "repo-path-prefix", "{r.owner}/" }
                                                            }
                                                            b { "{r.name}" }
                                                        }
                                                        span { class: "tag-list",
                                                            if r.private { Badge { label: "private", tone: StatusTone::Warn } }
                                                            if r.archived { Badge { label: "archived", tone: StatusTone::None } }
                                                            if r.radicle_published { Badge { label: "radicle", tone: StatusTone::Ok } }
                                                            if r.mirrors_count > 0 { Badge { label: "mirror", tone: StatusTone::None } }
                                                        }
                                                    }
                                                    if !r.description.is_empty() {
                                                        p { class: "flex-item-desc", "{r.description}" }
                                                    }
                                                    if !r.topics.is_empty() {
                                                        div { class: "flex-item-topics",
                                                            for topic in r.topics.iter().take(4) {
                                                                span { class: "topic-pill", "{topic}" }
                                                            }
                                                        }
                                                    }
                                                    div { class: "flex-item-meta",
                                                        span { "Updated {fmt_when(&r.updated_at)}" }
                                                    }
                                                }
                                                div { class: "flex-item-side",
                                                    if let Some(lang) = primary_lang {
                                                        span {
                                                            span { class: "lang-dot", style: "background: {lang.color};" }
                                                            "{lang.name}"
                                                        }
                                                    }
                                                    span { class: "mute", "{r.default_branch}" }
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

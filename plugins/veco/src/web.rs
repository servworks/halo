//! Dioxus web plugin for `veco` (Git, Radicle & Forge) with lazy per-tab repo hydration.

use crate::protocol::{CreateIssueReq, CreatePatReq, CreateRepoReq, RepoTab};
use crate::state::{LoadState, VecoStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, SshKeysPanel},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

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

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            VecoView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

#[component]
pub fn VecoView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(VecoStore::default);
    let mut loaded = use_signal(|| false);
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
                div { class: "box",
                    div { class: "bh", b { "Matches ({hits.len()})" } }
                    if hits.is_empty() {
                        div { class: "empty", "No matching code found." }
                    } else {
                        for h in hits {
                            div { class: "it",
                                div {
                                    b { "{h.repo}" }
                                    span { class: "mute", " · {h.path}:{h.line_no}" }
                                    pre { style: "margin-top:6px", "{h.snippet}" }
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
                icon: "repo".to_owned(),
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
                title: "Doctor & ACL Audit".to_owned(),
                icon: "shield".to_owned(),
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
                    h3 { "ACL Audit ({entries.len()})" }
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

    // Active repository workspace view (with exact .band.repo-band header + .tabs + .cols)
    if let Some(active) = &current.active_repo {
        let active_clone = active.clone();
        return rsx! {
            div { class: "band repo-band",
                div { class: "head",
                    div { class: "repo-title-row",
                        div { class: "repo-title-name",
                            Icon { name: if active.private { "lock".to_owned() } else { "repo".to_owned() }, size: 19 }
                            a {
                                class: "repo-owner",
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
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
                                "← All repos"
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
                                div { class: "box",
                                    div { class: "bh",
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
                                                                    "{entry.name}"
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
                                    div { class: "box", style: "margin-top:16px",
                                        div { class: "bh",
                                            b { "{blob.path}" }
                                            span { class: "mute", "{format_bytes(blob.size)}" }
                                        }
                                        div { class: "bb",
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
                                    div { class: "box", style: "margin-top:16px",
                                        div { class: "bh", b { "README.md" } }
                                        div { class: "bb markdown-body", dangerous_inner_html: "{md}" }
                                    }
                                }
                            } else {
                                div { class: "box", div { class: "empty", "Loading repository tree…" } }
                            }
                        }
                        aside { class: "side",
                            div { class: "box",
                                div { class: "bh", b { "About" } }
                                div { class: "bb",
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
                                div { class: "box",
                                    div { class: "bh", b { "Languages" } }
                                    div { class: "bb",
                                        div { class: "langbar",
                                            for lang in &active.languages {
                                                span { style: "width: {lang.percent}%; background: {lang.color};" }
                                            }
                                        }
                                        div { style: "display:flex;flex-wrap:wrap;gap:8px;margin-top:8px;font-size:var(--site-font-tiny)",
                                            for lang in &active.languages {
                                                span {
                                                    span { class: "lang-dot", style: "background: {lang.color};" }
                                                    " {lang.name} "
                                                    span { class: "mute", "{lang.percent:.1}%" }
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
                        div { class: "box",
                            div { class: "bh", b { "Commits ({commits.len()})" } }
                            if commits.is_empty() {
                                div { class: "empty", "No commits yet." }
                            } else {
                                for cm in commits {
                                    div { class: "it",
                                        div {
                                            b { "{cm.message}" }
                                            div { class: "mute", style: "font-size:var(--site-font-tiny)", "{cm.author} · {cm.date}" }
                                        }
                                        code { "{cm.short_sha}" }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Issues => rsx! {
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
                    if let LoadState::Ready(issues) = &current.issues {
                        div { class: "box",
                            div { class: "bh", b { "Issues ({issues.len()})" } }
                            if issues.is_empty() {
                                div { class: "empty", "No issues yet." }
                            } else {
                                for iss in issues {
                                    div { class: "it",
                                        div {
                                            b { "#{iss.number} {iss.title}" }
                                            div { class: "mute", style: "font-size:var(--site-font-tiny)", "{iss.state} by {iss.author}" }
                                        }
                                        Badge { label: iss.state.clone(), tone: if iss.state == "open" { StatusTone::Ok } else { StatusTone::None } }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Patches => rsx! {
                    if let LoadState::Ready(patches) = &current.patches {
                        div { class: "box",
                            div { class: "bh", b { "Patches ({patches.len()})" } }
                            if patches.is_empty() {
                                div { class: "empty", "No patches yet." }
                            } else {
                                for p in patches {
                                    div { class: "it",
                                        div {
                                            b { "!{p.number} {p.title}" }
                                            div { class: "mute", style: "font-size:var(--site-font-tiny)", "{p.head_branch} → {p.base_branch} · {p.author}" }
                                        }
                                        Badge { label: p.state.clone(), tone: if p.state == "open" { StatusTone::Ok } else { StatusTone::None } }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Releases => rsx! {
                    if let LoadState::Ready(rels) = &current.releases {
                        if rels.is_empty() {
                            div { class: "box", div { class: "empty", "No releases published yet." } }
                        } else {
                            for rel in rels {
                                div { class: "box", style: "margin-bottom:14px",
                                    div { class: "bh",
                                        b { "{rel.tag_name} — {rel.title}" }
                                        span { class: "mute", "{rel.published_at}" }
                                    }
                                    div { class: "bb",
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
                            div { class: "box", div { class: "empty", "No wiki pages yet." } }
                        } else {
                            for pg in pages {
                                div { class: "box", style: "margin-bottom:14px",
                                    div { class: "bh", b { "{pg.title}" } }
                                    if let Some(html) = &pg.html {
                                        div { class: "bb markdown-body", dangerous_inner_html: "{html}" }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Mirrors => rsx! {
                    if let LoadState::Ready(mirrors) = &current.mirrors {
                        div { class: "box",
                            div { class: "bh", b { "Mirrors ({mirrors.len()})" } }
                            if mirrors.is_empty() {
                                div { class: "empty", "No mirrors configured for this repository." }
                            } else {
                                for m in mirrors {
                                    div { class: "it",
                                        code { "{m.url}" }
                                        Badge { label: format!("{} ({})", m.mode, m.status), tone: if m.status == "ok" { StatusTone::Ok } else { StatusTone::Warn } }
                                    }
                                }
                            }
                        }
                    }
                },
                RepoTab::Radicle => rsx! {
                    if let LoadState::Ready(rad) = &current.radicle {
                        div { class: "box",
                            div { class: "bh", b { "Radicle P2P" } }
                            div { class: "bb",
                                p { b { "RID: " } code { "{rad.rid.as_deref().unwrap_or(\"unpublished\")}" } }
                                p { class: "mute", "Node online: {rad.node_online} · Seeds: {rad.seeds.join(\", \")}" }
                            }
                        }
                    }
                },
                RepoTab::Settings => rsx! {
                    if let LoadState::Ready(set) = &current.settings {
                        div { class: "box",
                            div { class: "bh", b { "Webhooks ({set.webhooks.len()})" } }
                            if set.webhooks.is_empty() {
                                div { class: "empty", "No webhooks configured." }
                            } else {
                                for hook in &set.webhooks {
                                    {
                                        let rfull = active_clone.full_name.clone();
                                        let hid = hook.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            div { class: "it",
                                                code { "{hook.url}" }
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
                },
            }
        };
    }

    // Default Explore / Repositories view
    let repos = current.filtered_repos();
    let total_repos = current.overview.data().map(|o| o.repos.len()).unwrap_or(0);

    rsx! {
        PageBand {
            title: "Repositories".to_owned(),
            icon: "repo".to_owned(),
            summary: rsx! { span { "{total_repos} repositories" } },
        }
        div { class: "toolbar",
            div { class: "joined",
                input {
                    placeholder: "Filter repositories…",
                    value: "{current.repo_filter}",
                    oninput: move |e| store.write().repo_filter = e.value(),
                }
                button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 15 } }
            }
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
        div { class: "box",
            div { class: "bh",
                b { "Repositories" }
                span { class: "mute", "{repos.len()} shown" }
            }
            if repos.is_empty() {
                div { class: "empty", "No repositories match this filter." }
            } else {
                for r in repos {
                    {
                        let full = r.full_name.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "it",
                                div {
                                    div { style: "display:flex;align-items:center;gap:8px;flex-wrap:wrap",
                                        a {
                                            href: "#",
                                            style: "font-weight:600;color:var(--accent-ink)",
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
                                            "{r.full_name}"
                                        }
                                        Badge { label: if r.private { "private" } else { "public" }, tone: if r.private { StatusTone::None } else { StatusTone::Ok } }
                                        if r.archived { Badge { label: "archived", tone: StatusTone::Warn } }
                                    }
                                    if !r.description.is_empty() {
                                        div { class: "mute", style: "margin-top:3px", "{r.description}" }
                                    }
                                    if !r.languages.is_empty() {
                                        div { style: "display:flex;gap:12px;margin-top:6px;font-size:var(--site-font-tiny);color:var(--mute)",
                                            for lang in r.languages.iter().take(3) {
                                                span {
                                                    span { class: "lang-dot", style: "background: {lang.color};" }
                                                    " {lang.name} {lang.percent:.0}%"
                                                }
                                            }
                                        }
                                    }
                                }
                                span { class: "mute nowrap", style: "font-size:var(--site-font-tiny)", "{r.default_branch}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

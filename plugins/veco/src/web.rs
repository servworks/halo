//! Dioxus web plugin for `veco` (Git, Radicle & Forge) with lazy per-tab repo hydration.

use crate::protocol::{CreateIssueReq, CreatePatReq, CreateRepoReq, RepoTab};
use crate::state::{LoadState, VecoStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel},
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

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "veco" }
                div { class: "summary", "Git, Radicle & Forge · lazy per-tab hydration · Markdown & syntax highlighting" }
            }
        }

        if active_tab == "tokens" {
            section { class: "set",
                h3 { "Create Personal Access Token (default: repo:read)" }
                div { class: "body",
                    div { class: "tb",
                        input { placeholder: "ci-read", value: "{pat_name}", oninput: move |e| pat_name.set(e.value()) }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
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
                    if let Some(pat) = &current.last_pat {
                        div { class: "flash ok", code { "{pat.token}" } }
                    }
                }
            }
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else if active_tab == "search" {
            section { class: "set",
                h3 { "Code Search" }
                div { class: "body",
                    div { class: "tb",
                        input { placeholder: "Search across repositories...", value: "{search_q}", oninput: move |e| search_q.set(e.value()) }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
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
                                    "Search"
                                }
                            }
                        }
                    }
                    if let LoadState::Ready(hits) = &current.search_hits {
                        for h in hits {
                            div { class: "card",
                                b { "{h.repo}:{h.path}:{h.line_no}" }
                                pre { "{h.snippet}" }
                            }
                        }
                    }
                }
            }
        } else if active_tab == "trash" {
            if let Some(ov) = current.overview.data() {
                section { class: "set",
                    h3 { "Repository Trash ({ov.trash.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Repository" } th { "Deleted" } th { "Actions" } } }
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
                                                td { class: "row",
                                                    button {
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
        } else if active_tab == "ops" {
            div { class: "tb",
                {
                    let c1 = transport.clone();
                    let c2 = transport.clone();
                    rsx! {
                        button {
                            class: "ghost small",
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
                            class: "ghost small",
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
            }
            if let LoadState::Ready(doc) = &current.doctor {
                pre { "{serde_json::to_string_pretty(doc).unwrap_or_default()}" }
            }
            if let LoadState::Ready(entries) = &current.acl_audit {
                section { class: "set",
                    h3 { "ACL Audit ({entries.len()})" }
                    div { class: "body scroll",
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
        } else {
            section { class: "set",
                h3 { "Repositories" }
                div { class: "body",
                    div { class: "tb",
                        input {
                            placeholder: "Filter repos...",
                            value: "{current.repo_filter}",
                            oninput: move |e| store.write().repo_filter = e.value(),
                        }
                        div { class: "spacer" }
                        input { placeholder: "owner", value: "{repo_owner}", oninput: move |e| repo_owner.set(e.value()) }
                        input { placeholder: "repo-name", value: "{repo_name}", oninput: move |e| repo_name.set(e.value()) }
                        input { placeholder: "description", value: "{repo_desc}", oninput: move |e| repo_desc.set(e.value()) }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = CreateRepoReq { owner: repo_owner(), name: repo_name(), description: repo_desc(), private: false };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_repo(&client, req).await {
                                                Ok(res) => {
                                                    repo_name.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "New Repo"
                                }
                            }
                        }
                    }
                    div { class: "grid",
                        for r in current.filtered_repos() {
                            {
                                let full = r.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    div { class: "tile",
                                        h3 {
                                            button {
                                                class: "ghost small",
                                                onclick: move |_| {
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
                                            Badge { label: if r.private { "private" } else { "public" }, tone: StatusTone::Ok }
                                        }
                                        p { class: "mute", "{r.description}" }
                                        if !r.languages.is_empty() {
                                            div { class: "langbar",
                                                for lang in &r.languages {
                                                    div { style: "width: {lang.percent}%; background: {lang.color};" }
                                                }
                                            }
                                            div { class: "row",
                                                for lang in &r.languages {
                                                    span { class: "mute", "{lang.name} {lang.percent}%" }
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

            if let Some(active) = &current.active_repo {
                section { class: "set",
                    h3 { "{active.full_name} ({active.default_branch})" }
                    div { class: "body",
                        div { class: "tabs",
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
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }

                        match current.active_tab {
                            RepoTab::Code => rsx! {
                                if let LoadState::Ready(tree) = &current.tree {
                                    table {
                                        thead { tr { th { "Name" } th { "Kind" } th { "Size" } } }
                                        tbody {
                                            for entry in &tree.entries {
                                                {
                                                    let epath = entry.path.clone();
                                                    let is_tree = entry.kind == "tree";
                                                    let rfull = active.full_name.clone();
                                                    let gref = current.active_ref.clone();
                                                    let c = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                button {
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let client = c.clone();
                                                                        let repo = rfull.clone();
                                                                        let rref = gref.clone();
                                                                        let p = epath.clone();
                                                                        spawn(async move {
                                                                            let st = store.read().clone();
                                                                            if is_tree {
                                                                                if let Ok(t) = st.fetch_tree(&client, &repo, rref.as_deref(), &p).await {
                                                                                    store.write().tree = LoadState::Ready(t);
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
                                                            td { class: "num", "{format_bytes(entry.size)}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(md) = &tree.readme_html {
                                        div { class: "card markdown-body", dangerous_inner_html: "{md}" }
                                    }
                                }
                                if let Some(blob) = &current.blob {
                                    h2 { "{blob.path}" }
                                    if let Some(md) = &blob.markdown_html {
                                        div { class: "card markdown-body", dangerous_inner_html: "{md}" }
                                    } else if let Some(hl) = &blob.highlighted_html {
                                        div { class: "card scroll", dangerous_inner_html: "{hl}" }
                                    } else if let Some(raw) = &blob.raw_text {
                                        pre { "{raw}" }
                                    }
                                }
                            },
                            RepoTab::Commits => rsx! {
                                if let LoadState::Ready(commits) = &current.commits {
                                    table {
                                        thead { tr { th { "SHA" } th { "Message" } th { "Author" } th { "Date" } } }
                                        tbody {
                                            for cm in commits {
                                                tr {
                                                    td { code { "{cm.short_sha}" } }
                                                    td { "{cm.message}" }
                                                    td { "{cm.author}" }
                                                    td { class: "mute", "{cm.date}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            },
                            RepoTab::Issues => rsx! {
                                div { class: "tb",
                                    input { placeholder: "New issue title", value: "{issue_title}", oninput: move |e| issue_title.set(e.value()) }
                                    input { placeholder: "Body", value: "{issue_body}", oninput: move |e| issue_body.set(e.value()) }
                                    {
                                        let rfull = active.full_name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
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
                                                "Open Issue"
                                            }
                                        }
                                    }
                                }
                                if let LoadState::Ready(issues) = &current.issues {
                                    for iss in issues {
                                        div { class: "card",
                                            b { "#{iss.number} {iss.title}" }
                                            span { class: "mute", "{iss.state} by {iss.author}" }
                                        }
                                    }
                                }
                            },
                            RepoTab::Patches => rsx! {
                                if let LoadState::Ready(patches) = &current.patches {
                                    for p in patches {
                                        div { class: "card",
                                            b { "!{p.number} {p.title}" }
                                            span { class: "mute", "{p.head_branch} -> {p.base_branch} ({p.state})" }
                                        }
                                    }
                                }
                            },
                            RepoTab::Releases => rsx! {
                                if let LoadState::Ready(rels) = &current.releases {
                                    for rel in rels {
                                        div { class: "card",
                                            b { "{rel.tag_name} — {rel.title}" }
                                            for asset in &rel.assets {
                                                a { href: "{asset.download_url}", "{asset.name} ({format_bytes(asset.size_bytes)})" }
                                            }
                                        }
                                    }
                                }
                            },
                            RepoTab::Wiki => rsx! {
                                if let LoadState::Ready(pages) = &current.wiki {
                                    for pg in pages {
                                        div { class: "card",
                                            b { "{pg.title}" }
                                            if let Some(html) = &pg.html {
                                                div { class: "markdown-body", dangerous_inner_html: "{html}" }
                                            }
                                        }
                                    }
                                }
                            },
                            RepoTab::Mirrors => rsx! {
                                if let LoadState::Ready(mirrors) = &current.mirrors {
                                    for m in mirrors {
                                        div { class: "card",
                                            code { "{m.url}" }
                                            Badge { label: format!("{} ({})", m.mode, m.status), tone: if m.status == "ok" { StatusTone::Ok } else { StatusTone::Warn } }
                                        }
                                    }
                                }
                            },
                            RepoTab::Radicle => rsx! {
                                if let LoadState::Ready(rad) = &current.radicle {
                                    div { class: "card",
                                        b { "RID: {rad.rid.as_deref().unwrap_or(\"unpublished\")}" }
                                        span { class: "mute", "Node online: {rad.node_online} · Seeds: {rad.seeds.join(\", \")}" }
                                    }
                                }
                            },
                            RepoTab::Settings => rsx! {
                                if let LoadState::Ready(set) = &current.settings {
                                    for hook in &set.webhooks {
                                        {
                                            let rfull = active.full_name.clone();
                                            let hid = hook.id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "card row",
                                                    code { "{hook.url}" }
                                                    button {
                                                        class: "ghost small",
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
                            },
                        }
                    }
                }
            }
        }
    }
}

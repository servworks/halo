//! Repository Settings, User Settings, and Site Administration views matching `settings.ts`.

use crate::protocol::{
    AddDeployKeyReq, AddWebhookReq, CreatePatReq, GitRepoSummary, ProbeMirrorReq, RepoTab,
    SaveMirrorReq, UpdateRepoReq,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{fmt_when, mirror_badge, rel_time, short_did, short_rid};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, SshKeysPanel},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

// ---------------------------------------------------------------------------
// Repository Settings (.settings-layout + 5 panels)
// ---------------------------------------------------------------------------

#[component]
pub fn RepoSettingsSection(
    repo: GitRepoSummary,
    mut active_sub: Signal<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut desc = use_signal(|| repo.description.clone());
    let mut def_branch = use_signal(|| repo.default_branch.clone());
    let mut topics_in = use_signal(|| repo.topics.join(", "));
    let mut private = use_signal(|| repo.private);
    let mut archived = use_signal(|| repo.archived);
    let mut move_dst = use_signal(|| repo.full_name.clone());

    let mut mir_name = use_signal(String::new);
    let mut mir_url = use_signal(String::new);
    let mut mir_dir = use_signal(|| "push".to_owned());

    let mut wh_url = use_signal(String::new);
    let mut wh_events = use_signal(|| "push, patch, issue".to_owned());

    let mut dk_title = use_signal(String::new);
    let mut dk_key = use_signal(String::new);
    let mut dk_writable = use_signal(|| false);

    let current = store.read().clone();
    let settings_view = current.settings.data().cloned();
    let mirrors = current
        .mirrors
        .data()
        .cloned()
        .unwrap_or_else(|| repo.mirrors.clone());
    let rad = current.radicle.data().cloned();
    let probe = current.last_probe.clone();

    let mirror_warn = mirrors.iter().any(|m| {
        matches!(
            m.status.as_str(),
            "diverged" | "unreachable" | "hostkey" | "error"
        )
    });

    let sub = active_sub();

    rsx! {
        div { class: "settings-layout",
            nav { class: "settings-menu", aria_label: "Repository settings",
                div { class: "sm-head", "Repository" }
                button {
                    r#type: "button",
                    class: if sub == "options" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("options".to_owned()),
                    span { "Options" }
                }
                button {
                    r#type: "button",
                    class: if sub == "mirrors" { "sm-item active" } else { "sm-item" },
                    onclick: {
                        let c = transport.clone();
                        move |_| {
                            active_sub.set("mirrors".to_owned());
                            let client = c.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Mirrors;
                                st.load_active_tab(&client).await;
                                store.set(st);
                            });
                        }
                    },
                    span { "Git mirrors" }
                    if !mirrors.is_empty() {
                        span { class: if mirror_warn { "sm-count warn" } else { "sm-count" }, "{mirrors.len()}" }
                    }
                }
                button {
                    r#type: "button",
                    class: if sub == "radicle" { "sm-item active" } else { "sm-item" },
                    onclick: {
                        let c = transport.clone();
                        move |_| {
                            active_sub.set("radicle".to_owned());
                            let client = c.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Radicle;
                                st.load_active_tab(&client).await;
                                store.set(st);
                            });
                        }
                    },
                    span { "Radicle" }
                    if repo.radicle_published {
                        span { class: "sm-count", "on" }
                    }
                }
                button {
                    r#type: "button",
                    class: if sub == "hooks" { "sm-item active" } else { "sm-item" },
                    onclick: {
                        let c = transport.clone();
                        move |_| {
                            active_sub.set("hooks".to_owned());
                            let client = c.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Settings;
                                st.load_active_tab(&client).await;
                                store.set(st);
                            });
                        }
                    },
                    span { "Webhooks & Keys" }
                }
            }

            div { class: "settings-content",
                if sub == "mirrors" {
                    h2 { class: "settings-title", "Git mirrors" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "mirror".to_owned(), size: 15 } span { "Configured mirrors ({mirrors.len()})" } }
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.sync_mirror(&client, &rname).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        Icon { name: "sync".to_owned(), size: 13 }
                                        span { "Sync now" }
                                    }
                                }
                            }
                        }
                        if mirrors.is_empty() {
                            div { class: "gbox-body empty", "No mirror remotes configured." }
                        } else {
                            for m in &mirrors {
                                {
                                    let mid = if m.id.is_empty() { m.name.clone() } else { m.id.clone() };
                                    let rn = repo.full_name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        div { class: "gbox-row",
                                            div { style: "display:grid;gap:4px",
                                                div { class: "inline-actions", style: "gap:8px",
                                                    b { "{m.name}" }
                                                    code { "{m.url}" }
                                                    {mirror_badge(m)}
                                                }
                                                if !m.message.is_empty() {
                                                    div { class: "mute", style: "font-size:var(--site-font-tiny)", "{m.message}" }
                                                }
                                            }
                                            ConfirmButton {
                                                label: "Remove".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let id = mid.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_mirror(&client, &rname, &id).await {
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

                    div { class: "gbox",
                        div { class: "gbox-head", span { "Add or probe mirror remote" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "name" }
                                    input { placeholder: "github", value: "{mir_name}", oninput: move |e| mir_name.set(e.value()) }
                                    label { "remote url" }
                                    input { placeholder: "git@github.com:user/repo.git", value: "{mir_url}", oninput: move |e| mir_url.set(e.value()) }
                                    label { "direction" }
                                    select {
                                        value: "{mir_dir}",
                                        onchange: move |e| mir_dir.set(e.value()),
                                        option { value: "push", "Push" }
                                        option { value: "pull", "Pull" }
                                        option { value: "two-way", "Two-way" }
                                    }
                                }
                                div { class: "actions",
                                    {
                                        let rn = repo.full_name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "ghost",
                                                onclick: move |_| {
                                                    let url = mir_url().trim().to_owned();
                                                    if url.is_empty() {
                                                        return;
                                                    }
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.probe_mirror(&client, &rname, ProbeMirrorReq { url }).await {
                                                            Ok(res) => on_flash.call(Flash::info(format!(
                                                                "Probe {}: {} refs ({} ms)",
                                                                if res.reachable { "reachable" } else { "unreachable" },
                                                                res.ref_count,
                                                                res.latency_ms
                                                            ))),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Probe remote"
                                            }
                                        }
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = SaveMirrorReq {
                                                        name: mir_name().trim().to_owned(),
                                                        url: mir_url().trim().to_owned(),
                                                        direction: mir_dir(),
                                                    };
                                                    if req.url.is_empty() {
                                                        return;
                                                    }
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.save_mirror(&client, &rname, req).await {
                                                            Ok(r) => {
                                                                mir_name.set(String::new());
                                                                mir_url.set(String::new());
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save mirror"
                                            }
                                        }
                                    }
                                }
                                if let Some(pr) = probe {
                                    div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                        "Last probe: {pr.remote_url} · reachable={pr.reachable} · refs={pr.ref_count} · {pr.latency_ms}ms"
                                    }
                                }
                            }
                        }
                    }
                } else if sub == "radicle" {
                    h2 { class: "settings-title", "Radicle" }
                    {
                        let published = rad.as_ref().map(|r| r.published).unwrap_or(repo.radicle_published);
                        let rid = rad.as_ref().and_then(|r| r.rid.clone()).or_else(|| repo.radicle_rid.clone());
                        let rn = repo.full_name.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "gbox",
                                div { class: "gbox-head",
                                    span { class: "inline-actions", Icon { name: "radicle".to_owned(), size: 15 } span { "Radicle Publishing" } }
                                    Badge {
                                        label: if published { "published".to_owned() } else { "unpublished".to_owned() },
                                        tone: if published { StatusTone::Ok } else { StatusTone::None },
                                    }
                                }
                                div { class: "gbox-body",
                                    dl { class: "kv",
                                        dt { "Status" } dd { if published { "Published to Radicle network" } else { "Local only" } }
                                        dt { "RID" } dd { code { "{rid.as_deref().map(short_rid).unwrap_or_else(|| \"—\".into())}" } }
                                        dt { "Visibility" } dd { if repo.private { "Private (cannot publish)" } else { "Public" } }
                                    }
                                    div { class: "actions", style: "margin-top:var(--s3)",
                                        button {
                                            r#type: "button",
                                            disabled: repo.private && !published,
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.set_radicle_publish(&client, &rname, !published).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            if published { "Unpublish from Radicle" } else { "Publish to Radicle" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub == "hooks" {
                    h2 { class: "settings-title", "Webhooks & Deploy Keys" }
                    {
                        let hooks = settings_view.as_ref().map(|s| s.webhooks.clone()).unwrap_or_default();
                        let dkeys = settings_view.as_ref().map(|s| s.deploy_keys.clone()).unwrap_or_default();
                        rsx! {
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Webhooks ({hooks.len()})" } }
                                if hooks.is_empty() {
                                    div { class: "gbox-body empty", "No webhooks configured." }
                                } else {
                                    for h in hooks {
                                        {
                                            let hid = h.id.clone();
                                            let hid2 = h.id.clone();
                                            let rn1 = repo.full_name.clone();
                                            let rn2 = repo.full_name.clone();
                                            let c1 = transport.clone();
                                            let c2 = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div {
                                                        code { "{h.url}" }
                                                        div { class: "mute", style: "font-size:var(--site-font-tiny)", "{h.events.join(\", \")}" }
                                                    }
                                                    div { class: "inline-actions", style: "gap:6px",
                                                        button {
                                                            r#type: "button",
                                                            class: "gbtn sm ghost",
                                                            onclick: move |_| {
                                                                let client = c1.clone();
                                                                let rname = rn1.clone();
                                                                let id = hid.clone();
                                                                spawn(async move {
                                                                    let st = store.read().clone();
                                                                    match st.replay_webhook(&client, &rname, &id).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            "Replay"
                                                        }
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c2.clone();
                                                                let rname = rn2.clone();
                                                                let id = hid2.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.delete_webhook(&client, &rname, &id).await {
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
                                div { class: "gbox-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "target url" }
                                            input { placeholder: "https://cast.bresilla.com/hooks/veco", value: "{wh_url}", oninput: move |e| wh_url.set(e.value()) }
                                            label { "events" }
                                            input { value: "{wh_events}", oninput: move |e| wh_events.set(e.value()) }
                                        }
                                        div { class: "actions",
                                            {
                                                let rn = repo.full_name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let events: Vec<String> = wh_events()
                                                                .split(',')
                                                                .map(|s| s.trim().to_owned())
                                                                .filter(|s| !s.is_empty())
                                                                .collect();
                                                            let req = AddWebhookReq {
                                                                url: wh_url().trim().to_owned(),
                                                                events,
                                                            };
                                                            if req.url.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_webhook(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        wh_url.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add webhook"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "gbox",
                                div { class: "gbox-head", span { "Deploy Keys ({dkeys.len()})" } }
                                if dkeys.is_empty() {
                                    div { class: "gbox-body empty", "No deploy keys configured." }
                                } else {
                                    for dk in dkeys {
                                        {
                                            let kid = dk.id.clone();
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div {
                                                        b { "{dk.title}" }
                                                        div { class: "mute", code { "{dk.fingerprint}" } }
                                                    }
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let id = kid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_deploy_key(&client, &rname, &id).await {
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
                                div { class: "gbox-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "title" }
                                            input { placeholder: "ci-deploy", value: "{dk_title}", oninput: move |e| dk_title.set(e.value()) }
                                            label { "public key" }
                                            input { placeholder: "ssh-ed25519 AAAA...", value: "{dk_key}", oninput: move |e| dk_key.set(e.value()) }
                                        }
                                        label { class: "choice",
                                            input { r#type: "checkbox", checked: dk_writable(), onchange: move |_| dk_writable.set(!dk_writable()) }
                                            b { "Allow write access" }
                                            span { "permit pushes using this deploy key" }
                                        }
                                        div { class: "actions",
                                            {
                                                let rn = repo.full_name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = AddDeployKeyReq {
                                                                title: dk_title().trim().to_owned(),
                                                                key: dk_key().trim().to_owned(),
                                                                writable: dk_writable(),
                                                            };
                                                            if req.title.is_empty() || req.key.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_deploy_key(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        dk_title.set(String::new());
                                                                        dk_key.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add deploy key"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    h2 { class: "settings-title", "Repository Options" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "General" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "description" }
                                    input { value: "{desc}", oninput: move |e| desc.set(e.value()) }
                                    label { "default branch" }
                                    input { value: "{def_branch}", oninput: move |e| def_branch.set(e.value()) }
                                    label { "topics" }
                                    input { placeholder: "rust, nix, forge", value: "{topics_in}", oninput: move |e| topics_in.set(e.value()) }
                                }
                                div { class: "options",
                                    label { class: "choice",
                                        input { r#type: "checkbox", checked: private(), onchange: move |_| private.set(!private()) }
                                        b { "Private repository" }
                                        span { "restrict access to signed-in collaborators" }
                                    }
                                    label { class: "choice",
                                        input { r#type: "checkbox", checked: archived(), onchange: move |_| archived.set(!archived()) }
                                        b { "Archived" }
                                        span { "mark this repository as read-only" }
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
                                                    let topics: Vec<String> = topics_in()
                                                        .split(',')
                                                        .map(|s| s.trim().to_owned())
                                                        .filter(|s| !s.is_empty())
                                                        .collect();
                                                    let req = UpdateRepoReq {
                                                        description: Some(desc()),
                                                        default_branch: Some(def_branch().trim().to_owned()),
                                                        private: Some(private()),
                                                        archived: Some(archived()),
                                                        topics: Some(topics),
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.update_repo_settings(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save settings"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "gbox danger",
                        div { class: "gbox-head", span { "Danger Zone" } }
                        div { class: "gbox-row",
                            div { style: "display:grid;gap:6px;flex:1",
                                b { "Move / Rename repository" }
                                div { class: "inline-actions", style: "gap:8px",
                                    input { value: "{move_dst}", oninput: move |e| move_dst.set(e.value()) }
                                    {
                                        let rn = repo.full_name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm",
                                                onclick: move |_| {
                                                    let dst = move_dst().trim().to_owned();
                                                    if dst.is_empty() {
                                                        return;
                                                    }
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.move_repo(&client, &rname, dst).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Move"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "gbox-row",
                            div {
                                b { "Move repository to Trash" }
                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "Can be restored or purged later from Settings → Trash." }
                            }
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    ConfirmButton {
                                        label: "Trash repository".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.trash_repo(&client, &rname).await {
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

// ---------------------------------------------------------------------------
// User Settings (.settings-layout: Profile | SSH Keys | Access Tokens | Trash)
// ---------------------------------------------------------------------------

#[component]
pub fn UserSettingsPage(
    initial_sub: String,
    current_user: Option<String>,
    is_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| initial_sub.clone());
    let mut pat_name = use_signal(String::new);
    let mut pat_scope = use_signal(|| "write".to_owned());

    let current = store.read().clone();
    let ov = current.overview.data().cloned();
    let trash_n = ov.as_ref().map(|o| o.trash.len()).unwrap_or(0);
    let tokens_n = ov.as_ref().map(|o| o.tokens.len()).unwrap_or(0);

    rsx! {
        div { class: "settings-layout",
            nav { class: "settings-menu", aria_label: "Account settings",
                div { class: "sm-head", "User Settings" }
                button {
                    r#type: "button",
                    class: if sub() == "profile" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| sub.set("profile".to_owned()),
                    span { "Profile" }
                }
                button {
                    r#type: "button",
                    class: if sub() == "keys" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| sub.set("keys".to_owned()),
                    span { "SSH / GPG Keys" }
                }
                button {
                    r#type: "button",
                    class: if sub() == "tokens" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| sub.set("tokens".to_owned()),
                    span { "Access Tokens" }
                    if tokens_n > 0 { span { class: "sm-count", "{tokens_n}" } }
                }
                button {
                    r#type: "button",
                    class: if sub() == "trash" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| sub.set("trash".to_owned()),
                    span { "Trash" }
                    if trash_n > 0 { span { class: "sm-count warn", "{trash_n}" } }
                }
            }

            div { class: "settings-content",
                if sub() == "keys" {
                    h2 { class: "settings-title", "SSH / GPG Keys" }
                    SshKeysPanel { transport: transport.clone(), on_flash }
                } else if sub() == "tokens" {
                    h2 { class: "settings-title", "Personal Access Tokens" }
                    if let Some(created) = &current.last_pat {
                        div { class: "token-banner",
                            div { b { "Created token \"{created.name}\" — copy now (shown once):" } }
                            div { class: "inline-actions", style: "gap:8px;margin-top:6px",
                                code { "{created.token}" }
                                CopyButton { text: created.token.clone(), title: "Copy token".to_owned() }
                            }
                        }
                    }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Generate New Token" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "token name" }
                                    input { placeholder: "laptop-git-https", value: "{pat_name}", oninput: move |e| pat_name.set(e.value()) }
                                    label { "scope" }
                                    select {
                                        value: "{pat_scope}",
                                        onchange: move |e| pat_scope.set(e.value()),
                                        option { value: "read", "read" }
                                        option { value: "write", "write" }
                                        option { value: "admin", "admin" }
                                    }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = CreatePatReq {
                                                        name: pat_name().trim().to_owned(),
                                                        scopes: vec![pat_scope()],
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_pat(&client, req).await {
                                                            Ok(_) => {
                                                                pat_name.set(String::new());
                                                                on_flash.call(Flash::success("Token generated"));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Generate token"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head", span { "Active Tokens ({tokens_n})" } }
                        if let Some(o) = &ov && !o.tokens.is_empty() {
                            for t in &o.tokens {
                                {
                                    let tid = t.id.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        div { class: "gbox-row",
                                            div {
                                                b { "{t.name}" }
                                                div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                    "scopes: {t.scopes.join(\", \")} · created {fmt_when(&t.created_at)}"
                                                }
                                            }
                                            ConfirmButton {
                                                label: "Revoke".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c.clone();
                                                    let id = tid.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.revoke_pat(&client, &id).await {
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
                        } else {
                            div { class: "gbox-body empty", "No personal access tokens." }
                        }
                    }
                } else if sub() == "trash" {
                    h2 { class: "settings-title", "Trash" }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Soft-deleted repositories ({trash_n})" } }
                        if let Some(o) = &ov && !o.trash.is_empty() {
                            for tr in &o.trash {
                                {
                                    let id1 = tr.id.clone();
                                    let id2 = tr.id.clone();
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    rsx! {
                                        div { class: "gbox-row",
                                            div {
                                                b { "{tr.full_name}" }
                                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "deleted {rel_time(&tr.deleted_at)}" }
                                            }
                                            div { class: "inline-actions", style: "gap:6px",
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        let client = c1.clone();
                                                        let id = id1.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.restore_trash(&client, &id).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Restore"
                                                }
                                                ConfirmButton {
                                                    label: "Purge".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c2.clone();
                                                        let id = id2.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.purge_trash(&client, &id).await {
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
                        } else {
                            div { class: "gbox-body empty", "Trash is empty." }
                        }
                    }
                } else {
                    h2 { class: "settings-title", "Account Profile" }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Identity" } }
                        div { class: "gbox-body",
                            dl { class: "kv",
                                dt { "Username" } dd { "{current_user.as_deref().unwrap_or(\"—\")}" }
                                dt { "Role" } dd { if is_admin { "Administrator" } else { "Member" } }
                                dt { "Authentication" } dd { "Gate OIDC / SSH / PAT" }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Site Administration (.settings-layout with grouped .sm-group menu)
// ---------------------------------------------------------------------------

#[component]
pub fn SiteAdminPage(
    is_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| "overview".to_owned());
    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading site status…" } } };
    };

    if !is_admin {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Administrator privileges required." } } };
    }

    rsx! {
        div { class: "settings-layout",
            nav { class: "settings-menu", aria_label: "Site Administration",
                div { class: "sm-head", "Site Administration" }
                details { class: "sm-group", open: true,
                    summary {
                        span { "System" }
                        Icon { name: "chevron-right".to_owned(), size: 13, class: "sm-chev".to_owned() }
                    }
                    div { class: "sm-group-items",
                        button { r#type: "button", class: if sub() == "overview" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("overview".to_owned()), span { "Overview" } }
                        button {
                            r#type: "button",
                            class: if sub() == "doctor" { "sm-item active" } else { "sm-item" },
                            onclick: {
                                let c = transport.clone();
                                move |_| {
                                    sub.set("doctor".to_owned());
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        let _ = st.load_doctor(&client).await;
                                        let _ = st.load_acl_audit(&client).await;
                                        store.set(st);
                                    });
                                }
                            },
                            span { "Doctor & Audit" }
                        }
                    }
                }
                details { class: "sm-group", open: true,
                    summary {
                        span { "Management" }
                        Icon { name: "chevron-right".to_owned(), size: 13, class: "sm-chev".to_owned() }
                    }
                    div { class: "sm-group-items",
                        button { r#type: "button", class: if sub() == "users" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("users".to_owned()),
                            span { "Users" }
                            span { class: "sm-count", "{ov.users.len()}" }
                        }
                        button { r#type: "button", class: if sub() == "orgs" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("orgs".to_owned()),
                            span { "Organizations" }
                            span { class: "sm-count", "{ov.orgs.len()}" }
                        }
                        button { r#type: "button", class: if sub() == "repos" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("repos".to_owned()),
                            span { "Repositories" }
                            span { class: "sm-count", "{ov.repos.len()}" }
                        }
                    }
                }
            }

            div { class: "settings-content",
                if sub() == "doctor" {
                    h2 { class: "settings-title", "Doctor & ACL Audit" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head",
                            span { "Health Diagnostics" }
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
                                                match st.load_doctor(&client).await {
                                                    Ok(_) => on_flash.call(Flash::success("Doctor refreshed")),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Re-run"
                                    }
                                }
                            }
                        }
                        match &current.doctor {
                            LoadState::Ready(doc) => rsx! {
                                div { class: "gbox-body",
                                    Badge {
                                        label: if doc.ok { "healthy".to_owned() } else { "issues detected".to_owned() },
                                        tone: if doc.ok { StatusTone::Ok } else { StatusTone::Warn },
                                    }
                                    pre { style: "margin-top:10px;overflow:auto", "{serde_json::to_string_pretty(doc).unwrap_or_default()}" }
                                }
                            },
                            _ => rsx! { div { class: "gbox-body empty", "Loading doctor report…" } },
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head", span { "ACL Audit Log" } }
                        match &current.acl_audit {
                            LoadState::Ready(entries) if !entries.is_empty() => rsx! {
                                table {
                                    thead { tr { th { "Time" } th { "Actor" } th { "Action" } th { "Resource" } th { "Result" } } }
                                    tbody {
                                        for e in entries.iter().take(40) {
                                            tr {
                                                td { class: "mute", "{rel_time(&e.at)}" }
                                                td { "{e.actor}" }
                                                td { code { "{e.action}" } }
                                                td { code { "{e.resource}" } }
                                                td {
                                                    Badge {
                                                        label: if e.allowed { "allow".to_owned() } else { "deny".to_owned() },
                                                        tone: if e.allowed { StatusTone::Ok } else { StatusTone::Fail },
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            },
                            _ => rsx! { div { class: "gbox-body empty", "No ACL audit entries." } },
                        }
                    }
                } else if sub() == "users" {
                    h2 { class: "settings-title", "Users ({ov.users.len()})" }
                    div { class: "gbox",
                        table {
                            thead { tr { th { "Username" } th { "Name" } th { "Radicle DID" } th { "Role" } } }
                            tbody {
                                for u in &ov.users {
                                    tr {
                                        td { b { "{u.username}" } }
                                        td { "{u.full_name}" }
                                        td { code { "{u.radicle_did.as_deref().map(short_did).unwrap_or_else(|| \"—\".into())}" } }
                                        td { Badge { label: if u.is_admin { "admin".to_owned() } else { "user".to_owned() }, tone: if u.is_admin { StatusTone::Ok } else { StatusTone::None } } }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "orgs" {
                    h2 { class: "settings-title", "Organizations ({ov.orgs.len()})" }
                    div { class: "gbox",
                        table {
                            thead { tr { th { "Name" } th { "Description" } th { "Members" } th { "Teams" } } }
                            tbody {
                                for o in &ov.orgs {
                                    tr {
                                        td { b { "{o.name}" } }
                                        td { "{o.description}" }
                                        td { "{o.members.len()}" }
                                        td { "{o.teams.len()}" }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "repos" {
                    h2 { class: "settings-title", "Repositories ({ov.repos.len()})" }
                    div { class: "gbox",
                        table {
                            thead { tr { th { "Repository" } th { "Visibility" } th { "Radicle" } th { "Mirrors" } } }
                            tbody {
                                for r in &ov.repos {
                                    tr {
                                        td { b { "{r.full_name}" } }
                                        td { Badge { label: if r.private { "private".to_owned() } else { "public".to_owned() }, tone: if r.private { StatusTone::Warn } else { StatusTone::None } } }
                                        td { if r.radicle_published { "yes" } else { "—" } }
                                        td { "{r.mirrors.len()}" }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    h2 { class: "settings-title", "System Overview" }
                    div { class: "kpis",
                        div { class: "kpi", span { class: "k", "Repositories" } b { "{ov.repos.len()}" } }
                        div { class: "kpi", span { class: "k", "Organizations" } b { "{ov.orgs.len()}" } }
                        div { class: "kpi", span { class: "k", "Users" } b { "{ov.users.len()}" } }
                        div { class: "kpi", span { class: "k", "Radicle" } b { if ov.radicle_online { "Online" } else { "Offline" } } }
                    }
                }
            }
        }
    }
}

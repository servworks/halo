//! Repository Settings, User Settings, and Site Administration views matching `settings.ts`.

use crate::protocol::{
    AddDeployKeyReq, AddGpgKeyReq, AddWebhookReq, BranchProtectionReq, CollaboratorReq,
    CreateLabelReq, CreateMilestoneReq, CreatePatReq, GitRepoSummary, MirrorNamespaceReq,
    OrgMemberReq, ProbeMirrorReq, RepoTab, SaveMirrorReq, TrustHostkeyReq, UpdateOrgReq,
    UpdateRepoReq, UpdateUserProfileReq,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{VecoPage, fmt_when, mirror_badge, rel_time, root_owner_of, short_did, short_rid};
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
    let mut website_in = use_signal(|| repo.website.clone());
    let mut def_branch = use_signal(|| repo.default_branch.clone());
    let mut topics_in = use_signal(|| repo.topics.join(", "));
    let mut private = use_signal(|| repo.private);
    let mut archived = use_signal(|| repo.archived);
    let mut move_dst = use_signal(|| repo.full_name.clone());

    let mut collab_user = use_signal(String::new);
    let mut collab_perm = use_signal(|| "write".to_owned());

    let mut bp_pattern = use_signal(|| repo.default_branch.clone());
    let mut bp_force = use_signal(|| true);
    let mut bp_approvals = use_signal(|| "1".to_owned());
    let mut bp_ci = use_signal(|| false);

    let mut lbl_name = use_signal(String::new);
    let mut lbl_color = use_signal(|| "#3b82f6".to_owned());
    let mut lbl_desc = use_signal(String::new);

    let mut ms_title = use_signal(String::new);
    let mut ms_due = use_signal(String::new);

    let mut rad_scope = use_signal(|| "all".to_owned());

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
                    class: if sub == "collaborators" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("collaborators".to_owned()),
                    span { "Collaborators" }
                }
                button {
                    r#type: "button",
                    class: if sub == "branches" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("branches".to_owned()),
                    span { "Branches" }
                }
                button {
                    r#type: "button",
                    class: if sub == "labels" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("labels".to_owned()),
                    span { "Labels & Milestones" }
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
                                        Icon { name: "refresh".to_owned(), size: 13 }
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
                } else if sub == "collaborators" {
                    h2 { class: "settings-title", "Collaborators" }
                    {
                        let collabs = settings_view
                            .as_ref()
                            .map(|s| s.collaborators.clone())
                            .unwrap_or_else(|| repo.collaborators.clone());
                        rsx! {
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Repository Access ({collabs.len()})" } }
                                if collabs.is_empty() {
                                    div { class: "gbox-body empty", "No individual collaborators configured." }
                                } else {
                                    for col in collabs {
                                        {
                                            let uname = col.username.clone();
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div { class: "inline-actions", style: "gap:8px",
                                                        b { "{col.username}" }
                                                        Badge { label: col.permission.clone(), tone: StatusTone::None }
                                                    }
                                                    ConfirmButton {
                                                        label: "Remove".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let u = uname.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.remove_collaborator(&client, &rname, &u).await {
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
                                div { class: "gbox-head", span { "Add Collaborator" } }
                                div { class: "gbox-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "username" }
                                            input { placeholder: "alice", value: "{collab_user}", oninput: move |e| collab_user.set(e.value()) }
                                            label { "permission" }
                                            select {
                                                value: "{collab_perm}",
                                                onchange: move |e| collab_perm.set(e.value()),
                                                option { value: "read", "Read" }
                                                option { value: "write", "Write" }
                                                option { value: "admin", "Admin" }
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
                                                            let req = CollaboratorReq {
                                                                username: collab_user().trim().to_owned(),
                                                                permission: collab_perm(),
                                                            };
                                                            if req.username.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_collaborator(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        collab_user.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add collaborator"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub == "branches" {
                    h2 { class: "settings-title", "Branch Settings & Protection" }
                    {
                        let rules = settings_view
                            .as_ref()
                            .map(|s| s.branch_protections.clone())
                            .unwrap_or_else(|| repo.branch_protections.clone());
                        rsx! {
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Default Branch" } }
                                div { class: "gbox-body",
                                    div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                        select {
                                            value: "{def_branch}",
                                            onchange: move |e| def_branch.set(e.value()),
                                            for b in &repo.branches {
                                                option { value: "{b}", "{b}" }
                                            }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let req = UpdateRepoReq {
                                                            description: None,
                                                            website: None,
                                                            default_branch: Some(def_branch()),
                                                            private: None,
                                                            archived: None,
                                                            topics: None,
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
                                                    "Update default branch"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Branch Protection Rules ({rules.len()})" } }
                                if rules.is_empty() {
                                    div { class: "gbox-body empty", "No branch protection rules configured." }
                                } else {
                                    for rule in rules {
                                        {
                                            let rid = rule.id.clone();
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div { style: "display:grid;gap:4px",
                                                        code { "{rule.branch_pattern}" }
                                                        div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                            "force-push: "
                                                            if rule.block_force_push { "blocked" } else { "allowed" }
                                                            " · approvals: {rule.require_approvals} · CI required: "
                                                            if rule.require_ci { "yes" } else { "no" }
                                                        }
                                                    }
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let id = rid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_branch_protection(&client, &rname, &id).await {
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
                                div { class: "gbox-head", span { "Add Branch Protection Rule" } }
                                div { class: "gbox-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "branch pattern" }
                                            input { placeholder: "main or release/*", value: "{bp_pattern}", oninput: move |e| bp_pattern.set(e.value()) }
                                            label { "required approvals" }
                                            input { r#type: "number", value: "{bp_approvals}", oninput: move |e| bp_approvals.set(e.value()) }
                                        }
                                        div { class: "options",
                                            label { class: "choice",
                                                input { r#type: "checkbox", checked: bp_force(), onchange: move |_| bp_force.set(!bp_force()) }
                                                b { "Block force push" }
                                                span { "reject non-fast-forward pushes to matching branches" }
                                            }
                                            label { class: "choice",
                                                input { r#type: "checkbox", checked: bp_ci(), onchange: move |_| bp_ci.set(!bp_ci()) }
                                                b { "Require passing CI" }
                                                span { "require status checks to pass before merging" }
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
                                                            let req = BranchProtectionReq {
                                                                branch_pattern: bp_pattern().trim().to_owned(),
                                                                block_force_push: bp_force(),
                                                                require_approvals: bp_approvals().trim().parse::<u32>().unwrap_or(0),
                                                                require_ci: bp_ci(),
                                                            };
                                                            if req.branch_pattern.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_branch_protection(&client, &rname, req).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add protection rule"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub == "labels" {
                    h2 { class: "settings-title", "Labels & Milestones" }
                    {
                        let labels = settings_view
                            .as_ref()
                            .map(|s| s.labels.clone())
                            .unwrap_or_else(|| repo.labels.clone());
                        let milestones = settings_view
                            .as_ref()
                            .map(|s| s.milestones.clone())
                            .unwrap_or_else(|| repo.milestones.clone());
                        rsx! {
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Labels ({labels.len()})" } }
                                if labels.is_empty() {
                                    div { class: "gbox-body empty", "No labels configured yet." }
                                } else {
                                    for l in labels {
                                        {
                                            let lname = l.name.clone();
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div { class: "inline-actions", style: "gap:8px",
                                                        span { class: "lang-dot", style: "background:{l.color}" }
                                                        b { "{l.name}" }
                                                        if !l.description.is_empty() {
                                                            span { class: "mute", "{l.description}" }
                                                        }
                                                    }
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let n = lname.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_label(&client, &rname, &n).await {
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
                                            label { "name" }
                                            input { placeholder: "bug", value: "{lbl_name}", oninput: move |e| lbl_name.set(e.value()) }
                                            label { "color" }
                                            input { placeholder: "#ef4444", value: "{lbl_color}", oninput: move |e| lbl_color.set(e.value()) }
                                            label { "description" }
                                            input { placeholder: "Something isn't working", value: "{lbl_desc}", oninput: move |e| lbl_desc.set(e.value()) }
                                        }
                                        div { class: "actions",
                                            {
                                                let rn = repo.full_name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = CreateLabelReq {
                                                                name: lbl_name().trim().to_owned(),
                                                                color: lbl_color().trim().to_owned(),
                                                                description: lbl_desc().trim().to_owned(),
                                                            };
                                                            if req.name.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_label(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        lbl_name.set(String::new());
                                                                        lbl_desc.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Create label"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "gbox",
                                div { class: "gbox-head", span { "Milestones ({milestones.len()})" } }
                                if milestones.is_empty() {
                                    div { class: "gbox-body empty", "No milestones configured yet." }
                                } else {
                                    for ms in milestones {
                                        {
                                            let mtitle = ms.title.clone();
                                            let rn = repo.full_name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div { class: "inline-actions", style: "gap:8px",
                                                        b { "{ms.title}" }
                                                        Badge { label: ms.state.clone(), tone: StatusTone::Ok }
                                                        if let Some(due) = &ms.due_on {
                                                            span { class: "mute", "due {due}" }
                                                        }
                                                    }
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let t = mtitle.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_milestone(&client, &rname, &t).await {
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
                                            input { placeholder: "v1.0", value: "{ms_title}", oninput: move |e| ms_title.set(e.value()) }
                                            label { "due date (optional)" }
                                            input { placeholder: "2026-12-31", value: "{ms_due}", oninput: move |e| ms_due.set(e.value()) }
                                        }
                                        div { class: "actions",
                                            {
                                                let rn = repo.full_name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let due = ms_due().trim().to_owned();
                                                            let req = CreateMilestoneReq {
                                                                title: ms_title().trim().to_owned(),
                                                                due_on: (!due.is_empty()).then_some(due),
                                                            };
                                                            if req.title.is_empty() {
                                                                return;
                                                            }
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_milestone(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        ms_title.set(String::new());
                                                                        ms_due.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Create milestone"
                                                    }
                                                }
                                            }
                                        }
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
                        let seeds = rad.as_ref().map(|r| r.seeds.clone()).unwrap_or_default();
                        let delegates = rad
                            .as_ref()
                            .map(|r| r.delegates.clone())
                            .filter(|d| !d.is_empty())
                            .unwrap_or_else(|| repo.radicle_delegates.clone());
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
                                        dt { "Seeds" } dd { "{seeds.len()}" }
                                        if !delegates.is_empty() {
                                            dt { "Delegates" }
                                            dd { "{delegates.iter().map(|d| short_did(d)).collect::<Vec<_>>().join(\", \")}" }
                                        }
                                    }
                                    div { class: "fields", style: "margin-top:var(--s3)",
                                        label { "seeding scope" }
                                        select {
                                            value: "{rad_scope}",
                                            onchange: move |e| rad_scope.set(e.value()),
                                            option { value: "all", "All peers" }
                                            option { value: "followed", "Followed peers only" }
                                        }
                                    }
                                    div { class: "actions", style: "margin-top:var(--s3)",
                                        button {
                                            r#type: "button",
                                            disabled: repo.private && !published,
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let sc = rad_scope();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.set_radicle_config(&client, &rname, !published, Some(sc)).await {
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
                                    label { "website" }
                                    input { placeholder: "https://example.com", value: "{website_in}", oninput: move |e| website_in.set(e.value()) }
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
                                                        website: Some(website_in()),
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
// Organization Settings (.settings-layout: Options | Git mirrors | Members & Teams)
// ---------------------------------------------------------------------------

#[component]
pub fn OrgSettingsPage(
    org_name: String,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| "options".to_owned());
    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading organization settings…" } } };
    };
    let Some(org) = ov
        .orgs
        .iter()
        .find(|o| o.name.eq_ignore_ascii_case(&org_name))
        .cloned()
    else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Organization not found." } } };
    };

    let mut full_name = use_signal(|| org.full_name.clone());
    let mut description = use_signal(|| org.description.clone());
    let mut website = use_signal(|| org.website.clone());
    let mut visibility = use_signal(|| {
        if org.visibility.is_empty() {
            "public".to_owned()
        } else {
            org.visibility.clone()
        }
    });
    let mut mirror_ns = use_signal(|| org.mirror_namespace.clone().unwrap_or_default());
    let mut new_member = use_signal(String::new);
    let mut new_role = use_signal(|| "member".to_owned());

    let org_repos: Vec<&GitRepoSummary> = ov
        .repos
        .iter()
        .filter(|r| root_owner_of(&r.owner).eq_ignore_ascii_case(&org.name))
        .collect();
    let mirrored_repos: Vec<&GitRepoSummary> = org_repos
        .iter()
        .copied()
        .filter(|r| !r.mirrors.is_empty())
        .collect();
    let oname_back = org.name.clone();

    rsx! {
        div { class: "toolbar",
            h2 { style: "margin:0;font-size:18px", "{org.name} — Organization Settings" }
            button {
                r#type: "button",
                class: "gbtn sm ghost",
                onclick: move |_| page.set(VecoPage::Org(oname_back.clone())),
                "← Back to {org.name}"
            }
        }
        div { class: "settings-layout",
            nav { class: "settings-menu", aria_label: "Organization settings",
                div { class: "sm-head", "{org.name}" }
                button { r#type: "button", class: if sub() == "options" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("options".to_owned()), span { "Options" } }
                button { r#type: "button", class: if sub() == "mirrors" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("mirrors".to_owned()),
                    span { "Git mirrors" }
                    if !mirrored_repos.is_empty() { span { class: "sm-count", "{mirrored_repos.len()}" } }
                }
                button { r#type: "button", class: if sub() == "members" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("members".to_owned()),
                    span { "Members & Teams" }
                    span { class: "sm-count", "{org.members.len()}" }
                }
            }
            div { class: "settings-content",
                if sub() == "mirrors" {
                    h2 { class: "settings-title", "Organization Git Mirrors" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Mirror Namespace" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "upstream namespace" }
                                    input { placeholder: "github.com/my-org", value: "{mirror_ns}", oninput: move |e| mirror_ns.set(e.value()) }
                                }
                                if signed_in {
                                    div { class: "actions",
                                        {
                                            let o = org.name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let req = MirrorNamespaceReq {
                                                            owner: o.clone(),
                                                            namespace: mirror_ns().trim().to_owned(),
                                                        };
                                                        let client = c.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.set_mirror_namespace(&client, req).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Save mirror namespace"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Mirrored Repositories ({mirrored_repos.len()})" } }
                        if mirrored_repos.is_empty() {
                            div { class: "gbox-body empty", "No mirrored repositories in {org.name}." }
                        } else {
                            for r in mirrored_repos {
                                div { class: "gbox-row",
                                    b { "{r.full_name}" }
                                    div { class: "inline-actions", style: "gap:6px",
                                        for m in &r.mirrors {
                                            {mirror_badge(m)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "members" {
                    h2 { class: "settings-title", "Members & Teams" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Members ({org.members.len()})" } }
                        if signed_in {
                            div { class: "gbox-row",
                                div { class: "inline-actions", style: "gap:8px;flex:1",
                                    input { placeholder: "Username to add…", value: "{new_member}", oninput: move |e| new_member.set(e.value()) }
                                    select {
                                        value: "{new_role}",
                                        onchange: move |e| new_role.set(e.value()),
                                        option { value: "member", "member" }
                                        option { value: "owner", "owner" }
                                    }
                                    {
                                        let o = org.name.clone();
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
                                                    let oname = o.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.add_org_member(&client, &oname, req).await {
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
                            div { class: "gbox-body empty", "No members listed." }
                        } else {
                            for m in &org.members {
                                {
                                    let uname = m.clone();
                                    let o = org.name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        div { class: "gbox-row",
                                            b { "@{m}" }
                                            if signed_in {
                                                ConfirmButton {
                                                    label: "Remove".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c.clone();
                                                        let oname = o.clone();
                                                        let u = uname.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.remove_org_member(&client, &oname, &u).await {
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
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Teams ({org.teams.len()})" } }
                        if org.teams.is_empty() {
                            div { class: "gbox-body empty", "No teams configured." }
                        } else {
                            for t in &org.teams {
                                div { class: "gbox-row",
                                    div {
                                        b { "{t.name}" }
                                        div { class: "mute", style: "font-size:var(--site-font-tiny)", "{t.members.join(\", \")}" }
                                    }
                                    Badge { label: t.permission.clone(), tone: if t.permission == "admin" { StatusTone::Ok } else { StatusTone::None } }
                                }
                            }
                        }
                    }
                } else {
                    h2 { class: "settings-title", "Organization Options" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Profile" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "display name" }
                                    input { value: "{full_name}", oninput: move |e| full_name.set(e.value()) }
                                    label { "description" }
                                    input { value: "{description}", oninput: move |e| description.set(e.value()) }
                                    label { "website" }
                                    input { placeholder: "https://example.com", value: "{website}", oninput: move |e| website.set(e.value()) }
                                    label { "visibility" }
                                    select {
                                        value: "{visibility}",
                                        onchange: move |e| visibility.set(e.value()),
                                        option { value: "public", "Public" }
                                        option { value: "limited", "Limited (signed-in users)" }
                                        option { value: "private", "Private (members only)" }
                                    }
                                }
                                if signed_in {
                                    div { class: "actions",
                                        {
                                            let o = org.name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let req = UpdateOrgReq {
                                                            display_name: Some(full_name()),
                                                            description: Some(description()),
                                                            website: Some(website()),
                                                            visibility: Some(visibility()),
                                                        };
                                                        let client = c.clone();
                                                        let oname = o.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.update_org(&client, &oname, req).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Save organization"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if signed_in {
                        div { class: "gbox danger",
                            div { class: "gbox-head", span { "Danger Zone" } }
                            div { class: "gbox-row",
                                div {
                                    b { "Delete organization" }
                                    div { class: "mute", style: "font-size:var(--site-font-tiny)", "Requires organization to contain no remaining repositories." }
                                }
                                {
                                    let o = org.name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        ConfirmButton {
                                            label: "Delete organization".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c.clone();
                                                let oname = o.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_org(&client, &oname).await {
                                                        Ok(r) => {
                                                            page.set(VecoPage::Root);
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
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// User Settings (.settings-layout: Profile | Mirrors | SSH/GPG Keys | Tokens | Trash)
// ---------------------------------------------------------------------------

#[component]
pub fn UserSettingsPage(
    initial_sub: ReadSignal<String>,
    current_user: Option<String>,
    is_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| initial_sub.peek().clone());
    let mut pat_name = use_signal(String::new);
    let mut pat_scope = use_signal(|| "write".to_owned());

    let mut gpg_id = use_signal(String::new);
    let mut gpg_email = use_signal(String::new);
    let mut gpg_pub = use_signal(String::new);

    let current = store.read().clone();
    let ov = current.overview.data().cloned();
    let me = ov.as_ref().and_then(|o| {
        current_user.as_deref().and_then(|cu| {
            o.users
                .iter()
                .find(|u| u.username.eq_ignore_ascii_case(cu))
                .cloned()
        })
    });

    let mut prof_name = use_signal(|| me.as_ref().map(|u| u.full_name.clone()).unwrap_or_default());
    let mut prof_bio = use_signal(|| me.as_ref().map(|u| u.bio.clone()).unwrap_or_default());
    let mut prof_loc = use_signal(|| me.as_ref().map(|u| u.location.clone()).unwrap_or_default());
    let mut prof_web = use_signal(|| me.as_ref().map(|u| u.website.clone()).unwrap_or_default());
    let mut prof_did = use_signal(|| {
        me.as_ref()
            .and_then(|u| u.radicle_did.clone())
            .unwrap_or_default()
    });
    let mut user_mirror_ns = use_signal(|| {
        me.as_ref()
            .and_then(|u| u.mirror_namespace.clone())
            .unwrap_or_default()
    });

    use_effect(move || {
        let next = initial_sub();
        if sub.peek().as_str() != next.as_str() {
            sub.set(next);
        }
    });

    let trash_n = ov.as_ref().map(|o| o.trash.len()).unwrap_or(0);
    let tokens_n = ov.as_ref().map(|o| o.tokens.len()).unwrap_or(0);
    let user_mirrored_repos: Vec<GitRepoSummary> = ov
        .as_ref()
        .map(|o| {
            o.repos
                .iter()
                .filter(|r| {
                    !r.mirrors.is_empty()
                        && current_user
                            .as_deref()
                            .is_some_and(|cu| root_owner_of(&r.owner).eq_ignore_ascii_case(cu))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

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
                    class: if sub() == "mirrors" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| sub.set("mirrors".to_owned()),
                    span { "Git mirrors" }
                    if !user_mirrored_repos.is_empty() { span { class: "sm-count", "{user_mirrored_repos.len()}" } }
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
                if sub() == "mirrors" {
                    h2 { class: "settings-title", "Personal Git Mirrors" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Mirror Namespace" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "upstream namespace" }
                                    input { placeholder: "github.com/username", value: "{user_mirror_ns}", oninput: move |e| user_mirror_ns.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let owner = current_user.clone().unwrap_or_default();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = MirrorNamespaceReq {
                                                        owner: owner.clone(),
                                                        namespace: user_mirror_ns().trim().to_owned(),
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.set_mirror_namespace(&client, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save mirror namespace"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Your Mirrored Repositories ({user_mirrored_repos.len()})" } }
                        if user_mirrored_repos.is_empty() {
                            div { class: "gbox-body empty", "No personal repositories have mirrors configured." }
                        } else {
                            for r in &user_mirrored_repos {
                                div { class: "gbox-row",
                                    b { "{r.full_name}" }
                                    div { class: "inline-actions", style: "gap:6px",
                                        for m in &r.mirrors {
                                            {mirror_badge(m)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "keys" {
                    h2 { class: "settings-title", "SSH / GPG Keys" }
                    SshKeysPanel { transport: transport.clone(), on_flash }
                    {
                        let gpg_keys = me.as_ref().map(|u| u.gpg_keys.clone()).unwrap_or_default();
                        rsx! {
                            div { class: "gbox", style: "margin-top:var(--s4)",
                                div { class: "gbox-head", span { "GPG Keys ({gpg_keys.len()})" } }
                                if gpg_keys.is_empty() {
                                    div { class: "gbox-body empty", "No GPG keys registered." }
                                } else {
                                    for g in gpg_keys {
                                        {
                                            let gid = if g.id.is_empty() { g.key_id.clone() } else { g.id.clone() };
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "gbox-row",
                                                    div {
                                                        code { "{g.key_id}" }
                                                        if !g.created_at.is_empty() {
                                                            div { class: "mute", style: "font-size:var(--site-font-tiny)", "added {fmt_when(&g.created_at)}" }
                                                        }
                                                    }
                                                    ConfirmButton {
                                                        label: "Remove".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = gid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_gpg_key(&client, &id).await {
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
                                            label { "key id" }
                                            input { placeholder: "0xDEADBEEF...", value: "{gpg_id}", oninput: move |e| gpg_id.set(e.value()) }
                                            label { "email" }
                                            input { placeholder: "you@example.com", value: "{gpg_email}", oninput: move |e| gpg_email.set(e.value()) }
                                        }
                                        textarea { rows: 4, placeholder: "-----BEGIN PGP PUBLIC KEY BLOCK-----", value: "{gpg_pub}", oninput: move |e| gpg_pub.set(e.value()) }
                                        div { class: "actions",
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = AddGpgKeyReq {
                                                                key_id: gpg_id().trim().to_owned(),
                                                                public_key: gpg_pub().trim().to_owned(),
                                                                email: gpg_email().trim().to_owned(),
                                                            };
                                                            let client = c.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_gpg_key(&client, req).await {
                                                                    Ok(r) => {
                                                                        gpg_id.set(String::new());
                                                                        gpg_pub.set(String::new());
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add GPG key"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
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
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Identity" } }
                        div { class: "gbox-body",
                            dl { class: "kv",
                                dt { "Username" } dd { "{current_user.as_deref().unwrap_or(\"—\")}" }
                                dt { "Role" } dd { if is_admin { "Administrator" } else { "Member" } }
                                dt { "Authentication" } dd { "Gate OIDC / SSH / PAT" }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Edit Profile" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "full name" }
                                    input { value: "{prof_name}", oninput: move |e| prof_name.set(e.value()) }
                                    label { "bio" }
                                    input { placeholder: "Short bio", value: "{prof_bio}", oninput: move |e| prof_bio.set(e.value()) }
                                    label { "location" }
                                    input { placeholder: "City, Country", value: "{prof_loc}", oninput: move |e| prof_loc.set(e.value()) }
                                    label { "website" }
                                    input { placeholder: "https://example.com", value: "{prof_web}", oninput: move |e| prof_web.set(e.value()) }
                                    label { "radicle DID" }
                                    input { placeholder: "did:key:...", value: "{prof_did}", oninput: move |e| prof_did.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = UpdateUserProfileReq {
                                                        full_name: Some(prof_name()),
                                                        bio: Some(prof_bio()),
                                                        location: Some(prof_loc()),
                                                        website: Some(prof_web()),
                                                        radicle_did: Some(prof_did()),
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.update_user_profile(&client, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save profile"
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
    let mut kh_host = use_signal(String::new);
    let mut kh_type = use_signal(|| "ssh-ed25519".to_owned());
    let mut kh_fp = use_signal(String::new);

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading site status…" } } };
    };

    if !is_admin {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Administrator privileges required." } } };
    }

    let total_mirrors: usize = ov.repos.iter().map(|r| r.mirrors.len()).sum();
    let published_rad: Vec<&GitRepoSummary> =
        ov.repos.iter().filter(|r| r.radicle_published).collect();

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
                details { class: "sm-group", open: true,
                    summary {
                        span { "Replication" }
                        Icon { name: "chevron-right".to_owned(), size: 13, class: "sm-chev".to_owned() }
                    }
                    div { class: "sm-group-items",
                        button { r#type: "button", class: if sub() == "mirrors" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("mirrors".to_owned()),
                            span { "Mirrors & Host Keys" }
                            span { class: "sm-count", "{total_mirrors}" }
                        }
                        button { r#type: "button", class: if sub() == "radicle" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("radicle".to_owned()),
                            span { "Radicle & Backups" }
                            span { class: "sm-count", "{published_rad.len()}" }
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
                } else if sub() == "mirrors" {
                    h2 { class: "settings-title", "Mirrors & SSH Host Keys" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Pinned SSH Host Keys ({ov.known_hosts.len()})" } }
                        if ov.known_hosts.is_empty() {
                            div { class: "gbox-body empty", "No SSH host keys pinned." }
                        } else {
                            table {
                                thead { tr { th { "Host" } th { "Type" } th { "Key / Fingerprint" } } }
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
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "host" }
                                    input { placeholder: "github.com", value: "{kh_host}", oninput: move |e| kh_host.set(e.value()) }
                                    label { "key type" }
                                    input { placeholder: "ssh-ed25519", value: "{kh_type}", oninput: move |e| kh_type.set(e.value()) }
                                    label { "public key / fingerprint" }
                                    input { placeholder: "AAAAC3NzaC1lZDI1NTE5AAAA...", value: "{kh_fp}", oninput: move |e| kh_fp.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let req = TrustHostkeyReq {
                                                        host: kh_host().trim().to_owned(),
                                                        key_type: kh_type().trim().to_owned(),
                                                        fingerprint: kh_fp().trim().to_owned(),
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.trust_mirror_hostkey(&client, req).await {
                                                            Ok(r) => {
                                                                kh_host.set(String::new());
                                                                kh_fp.set(String::new());
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Trust host key"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "All Configured Mirrors ({total_mirrors})" } }
                        if total_mirrors == 0 {
                            div { class: "gbox-body empty", "No repository mirrors configured." }
                        } else {
                            table {
                                thead { tr { th { "Repository" } th { "Remote" } th { "Status" } } }
                                tbody {
                                    for r in &ov.repos {
                                        for m in &r.mirrors {
                                            tr {
                                                td { b { "{r.full_name}" } }
                                                td { code { "{m.url}" } }
                                                td { {mirror_badge(m)} }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if sub() == "radicle" {
                    h2 { class: "settings-title", "Radicle Node & Federation" }
                    div { class: "kpis",
                        div { class: "kpi", span { class: "label", "Node Status" } span { class: "val", if ov.radicle_status.node_online || ov.radicle_online { "Online" } else { "Offline" } } }
                        div { class: "kpi", span { class: "label", "Published Repos" } span { class: "val", "{published_rad.len()}" } }
                        div { class: "kpi", span { class: "label", "Seed Nodes" } span { class: "val", "{ov.radicle_status.seeds.len()}" } }
                        div { class: "kpi", span { class: "label", "Node ID" } span { class: "val", "{ov.radicle_status.nid.as_deref().map(short_did).unwrap_or_else(|| \"—\".into())}" } }
                    }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Configured Seed Nodes ({ov.radicle_status.seeds.len()})" } }
                        if ov.radicle_status.seeds.is_empty() {
                            div { class: "gbox-body empty", "No Radicle seeds configured." }
                        } else {
                            for seed in &ov.radicle_status.seeds {
                                div { class: "gbox-row",
                                    code { "{seed}" }
                                    Badge { label: "seed".to_owned(), tone: StatusTone::Ok }
                                }
                            }
                        }
                    }
                    div { class: "gbox",
                        div { class: "gbox-head", span { "Published Repositories ({published_rad.len()})" } }
                        if published_rad.is_empty() {
                            div { class: "gbox-body empty", "No repositories published to Radicle." }
                        } else {
                            table {
                                thead { tr { th { "Repository" } th { "RID" } th { "Delegates" } } }
                                tbody {
                                    for r in published_rad {
                                        tr {
                                            td { b { "{r.full_name}" } }
                                            td { code { "{r.radicle_rid.as_deref().map(short_rid).unwrap_or_else(|| \"—\".into())}" } }
                                            td { "{r.radicle_delegates.len()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    h2 { class: "settings-title", "System Overview" }
                    div { class: "kpis",
                        div { class: "kpi", span { class: "label", "Repositories" } span { class: "val", "{ov.repos.len()}" } }
                        div { class: "kpi", span { class: "label", "Organizations" } span { class: "val", "{ov.orgs.len()}" } }
                        div { class: "kpi", span { class: "label", "Users" } span { class: "val", "{ov.users.len()}" } }
                        div { class: "kpi", span { class: "label", "Radicle" } span { class: "val", if ov.radicle_online { "Online" } else { "Offline" } } }
                    }
                }
            }
        }
    }
}

//! Repository Settings, User Settings, and Site Administration views matching `settings.ts`.

use crate::protocol::{
    AccessTokenSummary, AclAuditFilter, AclCheckReq, AddDeployKeyReq, AddGpgKeyReq, AddWebhookReq,
    BranchProtectionReq, CollaboratorReq, CreateLabelReq, CreateMilestoneReq, CreatePatReq,
    CreateTeamReq, CreateUserReq, GitRepoSummary, MirrorNamespaceReq, OrgMemberReq, ProbeMirrorReq,
    RadicleConnectPeerReq, RadicleDelegateReq, RadicleFetchExternalReq, RadicleFollowPeerReq,
    RadicleSeedExternalReq, RepoTab, RepoTokenGrant, SaveMirrorReq, TeamMemberReq, TrustHostkeyReq,
    UpdateOrgReq, UpdateRepoReq, UpdateUserProfileReq,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{VecoPage, fmt_when, mirror_badge, rel_time, root_owner_of, short_did, short_rid};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, SshKeysPanel},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone, routes::encode_segment};
use std::collections::{BTreeMap, BTreeSet};

const VECO_PAT_SCOPES: &[&str] = &[
    "repo:read",
    "repo:write",
    "desk:write",
    "issue:write",
    "patch:write",
    "org:admin",
    "mirror:admin",
    "radicle:admin",
    "webhook:admin",
    "read",
    "write",
    "admin",
];

const VECO_SCOPED_PAT_SCOPES: &[&str] = &[
    "repo:read",
    "repo:write",
    "desk:write",
    "issue:write",
    "patch:write",
    "mirror:admin",
    "radicle:admin",
    "webhook:admin",
];

fn grant_for_role(role: &str) -> RepoTokenGrant {
    match role {
        "admin" => RepoTokenGrant {
            read: true,
            write: true,
            admin: true,
        },
        "rw" | "desk" => RepoTokenGrant {
            read: true,
            write: true,
            admin: false,
        },
        _ => RepoTokenGrant {
            read: true,
            write: false,
            admin: false,
        },
    }
}

fn default_scopes_for_role(role: &str) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    match role {
        "r" => {
            s.insert("repo:read".to_owned());
        }
        "desk" => {
            s.insert("desk:write".to_owned());
        }
        "admin" => {
            for sc in [
                "repo:read",
                "repo:write",
                "mirror:admin",
                "radicle:admin",
                "webhook:admin",
            ] {
                s.insert(sc.to_owned());
            }
        }
        _ => {
            s.insert("repo:read".to_owned());
            s.insert("repo:write".to_owned());
        }
    }
    s
}

fn scope_needs_repo_write(scope: &str) -> bool {
    matches!(
        scope,
        "repo:write" | "desk:write" | "issue:write" | "patch:write" | "write"
    )
}

fn scope_needs_repo_admin(scope: &str) -> bool {
    matches!(
        scope,
        "mirror:admin" | "radicle:admin" | "webhook:admin" | "admin"
    )
}

pub(crate) fn pattern_matches_target(pattern: &str, target: &str) -> bool {
    let p = pattern.trim().trim_matches('/');
    let t = target.trim().trim_matches('/');
    if p.is_empty() || t.is_empty() {
        return false;
    }
    if p == t || p == "*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix("/**").or_else(|| p.strip_suffix("/*")) {
        let target_base = t
            .strip_suffix("/**")
            .or_else(|| t.strip_suffix("/*"))
            .unwrap_or(t);
        return target_base == prefix || target_base.starts_with(&format!("{prefix}/"));
    }
    if let Some(target_prefix) = t.strip_suffix("/**").or_else(|| t.strip_suffix("/*")) {
        let p_base = p
            .strip_suffix("/**")
            .or_else(|| p.strip_suffix("/*"))
            .unwrap_or(p);
        return p_base == target_prefix || p_base.starts_with(&format!("{target_prefix}/"));
    }
    false
}

pub(crate) fn token_applies_to_scope(tok: &AccessTokenSummary, target: &str) -> bool {
    if tok.repos.is_empty() {
        return false;
    }
    tok.repos
        .keys()
        .any(|pat| pattern_matches_target(pat, target))
}

#[component]
pub fn ScopedTokensPanel(
    scope_kind: String,
    target_pattern: String,
    #[props(default = false)] editable_pattern: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut name = use_signal(String::new);
    let mut pattern_in = use_signal(|| target_pattern.clone());
    let mut include_container = use_signal(|| true);
    let mut role = use_signal(|| "rw".to_owned());
    let mut expiry = use_signal(|| "90".to_owned());
    let mut scopes = use_signal(|| {
        let mut s = BTreeSet::new();
        s.insert("repo:read".to_owned());
        s.insert("repo:write".to_owned());
        s
    });

    use_effect(use_reactive((&target_pattern,), move |(next_pat,)| {
        if *pattern_in.peek() != next_pat {
            pattern_in.set(next_pat);
        }
    }));

    let current = store.read().clone();
    let ov = current.overview.data().cloned();
    let matching_tokens: Vec<AccessTokenSummary> = ov
        .as_ref()
        .map(|o| {
            o.tokens
                .iter()
                .filter(|t| token_applies_to_scope(t, &target_pattern))
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let default_name_hint = format!(
        "{}-token",
        target_pattern
            .trim_end_matches("/*")
            .rsplit('/')
            .next()
            .unwrap_or("repo")
    );

    rsx! {
        if let Some(created) = &current.last_pat {
            div { class: "token-banner", style: "margin-bottom:var(--s3)",
                div {
                    b { "Created token \"{created.name}\" — copy now (shown once):" }
                    if !created.repos.is_empty() {
                        span { class: "mute", style: "margin-left:8px;font-size:var(--site-font-tiny)",
                            for (pat, g) in &created.repos {
                                code { style: "margin-right:6px", "{pat} ({g.short_label()})" }
                            }
                        }
                    }
                }
                div { class: "inline-actions", style: "gap:8px;margin-top:6px",
                    code { "{created.token}" }
                    CopyButton { text: created.token.clone(), title: "Copy token".to_owned() }
                }
            }
        }

        div { class: "gbox", style: "margin-bottom:var(--s4)",
            div { class: "gbox-head",
                span { class: "inline-actions",
                    Icon { name: "key".to_owned(), size: 14 }
                    span { "Generate {scope_kind} Access Token" }
                }
                code { "{pattern_in}" }
            }
            div { class: "gbox-body",
                div { class: "stack",
                    div { class: "fields",
                        label { "token name" }
                        input {
                            placeholder: "{default_name_hint}",
                            value: "{name}",
                            oninput: move |e| name.set(e.value()),
                        }
                        label { "access level" }
                        select {
                            value: "{role}",
                            onchange: move |e| {
                                let v = e.value();
                                scopes.set(default_scopes_for_role(&v));
                                role.set(v);
                            },
                            option { value: "r", "Read only (r)" }
                            option { value: "desk", "Desk sync only (refs/desk/* + issues)" }
                            option { value: "rw", "Read & Write (rw)" }
                            option { value: "admin", "Admin (rwa)" }
                        }
                        label { "expires" }
                        select {
                            value: "{expiry}",
                            onchange: move |e| expiry.set(e.value()),
                            option { value: "7", "7 days" }
                            option { value: "30", "30 days" }
                            option { value: "90", "90 days" }
                            option { value: "365", "365 days" }
                            option { value: "never", "Never" }
                        }
                    }
                    if editable_pattern {
                        div { class: "fields",
                            label { "scope path" }
                            input {
                                placeholder: "org/*, org/folder/*, org, or org/folder",
                                value: "{pattern_in}",
                                oninput: move |e| pattern_in.set(e.value()),
                            }
                        }
                        {
                            let pat_owned = pattern_in();
                            let container_base = pat_owned
                                .trim()
                                .trim_matches('/')
                                .strip_suffix("/**")
                                .or_else(|| pat_owned.trim().trim_matches('/').strip_suffix("/*"))
                                .filter(|b| !b.is_empty())
                                .map(str::to_owned);
                            rsx! {
                                if let Some(base) = container_base {
                                    label { class: "inline-actions", style: "gap:6px;font-size:var(--site-font-tiny);cursor:pointer",
                                        input {
                                            r#type: "checkbox",
                                            checked: include_container(),
                                            onchange: move |e| include_container.set(e.checked()),
                                        }
                                        span {
                                            "Also include container repository "
                                            code { "{base}.git" }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "mute", style: "font-size:var(--site-font-tiny)",
                            "Use " code { "{target_pattern}" } " for everything here (including nested subfolders), or enter " code { "{target_pattern.trim_end_matches(\"/*\")}" } " alone for only the container repo."
                        }
                    } else {
                        div { class: "mute", style: "font-size:var(--site-font-tiny)",
                            "Strictly scoped to " code { "{target_pattern}" } " only. Cannot access other repositories or global admin settings."
                        }
                    }
                    div {
                        div { class: "mute", style: "font-size:var(--site-font-tiny);margin-bottom:6px", "Capabilities ({scopes.read().len()} selected)" }
                        div { class: "scope-grid",
                            for sc in VECO_SCOPED_PAT_SCOPES {
                                {
                                    let sc_name = (*sc).to_owned();
                                    let checked = scopes.read().contains(&sc_name);
                                    rsx! {
                                        label { class: if checked { "scope-chip on" } else { "scope-chip" },
                                            input {
                                                r#type: "checkbox",
                                                checked,
                                                onchange: move |_| {
                                                    let mut s = scopes.read().clone();
                                                    let added = if s.remove(&sc_name) {
                                                        false
                                                    } else {
                                                        s.insert(sc_name.clone());
                                                        true
                                                    };
                                                    if added {
                                                        if scope_needs_repo_admin(&sc_name) && role() != "admin" {
                                                            role.set("admin".to_owned());
                                                        } else if scope_needs_repo_write(&sc_name) && role() == "r" {
                                                            role.set(if sc_name == "desk:write" {
                                                                "desk".to_owned()
                                                            } else {
                                                                "rw".to_owned()
                                                            });
                                                        }
                                                    }
                                                    scopes.set(s);
                                                },
                                            }
                                            code { "{sc}" }
                                        }
                                    }
                                }
                            }
                        }
                        if scopes.read().contains("desk:write") && !scopes.read().contains("repo:write") {
                            div { class: "mute", style: "font-size:var(--site-font-tiny);margin-top:6px",
                                "Desk-only scope: allows syncing " code { "refs/desk/*" } " and managing Radicle issues, while blocking code branch/tag pushes."
                            }
                        }
                    }
                    div { class: "actions",
                        {
                            let c = transport.clone();
                            let fallback_name = default_name_hint.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm primary",
                                    onclick: move |_| {
                                        let pat = pattern_in().trim().trim_matches('/').to_owned();
                                        if pat.is_empty() {
                                            on_flash.call(Flash::error("Scope path is required"));
                                            return;
                                        }
                                        let tok_name = {
                                            let t = name().trim().to_owned();
                                            if t.is_empty() { fallback_name.clone() } else { t }
                                        };
                                        let mut repos = BTreeMap::new();
                                        let grant = grant_for_role(&role());
                                        if editable_pattern
                                            && include_container()
                                            && let Some(base) = pat
                                                .strip_suffix("/**")
                                                .or_else(|| pat.strip_suffix("/*"))
                                                .filter(|b| !b.is_empty())
                                        {
                                            repos.insert(base.to_owned(), grant.clone());
                                        }
                                        repos.insert(pat, grant);
                                        let scope_list: Vec<String> = scopes.read().iter().cloned().collect();
                                        let expires_in_days = expiry().parse::<u32>().ok();
                                        let req = CreatePatReq {
                                            name: tok_name,
                                            scopes: scope_list,
                                            repos,
                                            expires_in_days,
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_pat(&client, req).await {
                                                Ok(_) => {
                                                    name.set(String::new());
                                                    on_flash.call(Flash::success("Scoped access token generated"));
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
            div { class: "gbox-head", span { "Active Tokens for {target_pattern} ({matching_tokens.len()})" } }
            if matching_tokens.is_empty() {
                div { class: "gbox-body empty", "No scoped tokens match {target_pattern} yet." }
            } else {
                for t in matching_tokens {
                    {
                        let tid = t.id.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "gbox-row",
                                div {
                                    div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                        b { "{t.name}" }
                                        for (pat, g) in &t.repos {
                                            span { class: "chip", "{pat} ({g.short_label()})" }
                                        }
                                    }
                                    div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                        "prefix: {t.prefix}… · scopes: {t.scopes.join(\", \")} · created {fmt_when(&t.created_at)}"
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
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Repository Settings (.settings-layout + 5 panels)
// ---------------------------------------------------------------------------

#[component]
pub fn RepoSettingsSection(
    repo: GitRepoSummary,
    can_admin: bool,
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
    let mut bp_signed = use_signal(|| false);
    let mut bp_codeowners = use_signal(|| false);

    let mut lbl_name = use_signal(String::new);
    let mut lbl_color = use_signal(|| "#3b82f6".to_owned());
    let mut lbl_desc = use_signal(String::new);

    let mut ms_title = use_signal(String::new);
    let mut ms_due = use_signal(String::new);

    let mut rad_delegate_in = use_signal(String::new);
    let mut rad_scope_in = use_signal(|| "all".to_owned());
    let mut rad_threshold_in = use_signal(|| "1".to_owned());
    let mut rad_synced_key = use_signal(String::new);
    use_effect(move || {
        if let Some(r) = store.read().radicle.data() {
            let key = format!(
                "{}:{}:{}",
                r.rid.as_deref().unwrap_or(""),
                r.threshold,
                r.scope
            );
            if rad_synced_key() != key {
                rad_synced_key.set(key);
                rad_threshold_in.set(r.threshold.max(1).to_string());
                if !r.scope.is_empty() {
                    rad_scope_in.set(r.scope.clone());
                }
            }
        }
    });

    let mut mir_name = use_signal(String::new);
    let mut mir_url = use_signal(String::new);
    let mut mir_dir = use_signal(|| "push".to_owned());

    let mut wh_url = use_signal(String::new);
    let mut wh_events = use_signal(|| "push, patch, issue".to_owned());
    let mut wh_secret = use_signal(String::new);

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

    let repo_tokens_n = current
        .overview
        .data()
        .map(|o| {
            o.tokens
                .iter()
                .filter(|t| token_applies_to_scope(t, &repo.full_name))
                .count()
        })
        .unwrap_or(0);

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
                    if !repo.private && repo.radicle_published {
                        span { class: "sm-count", "on" }
                    }
                }
                button {
                    r#type: "button",
                    class: if sub == "hooks" { "sm-item active" } else { "sm-item" },
                    onclick: {
                        let c = transport.clone();
                        let rn_hk = repo.full_name.clone();
                        move |_| {
                            active_sub.set("hooks".to_owned());
                            let client = c.clone();
                            let rname = rn_hk.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.active_tab = RepoTab::Settings;
                                st.load_active_tab(&client).await;
                                let _ = st.load_webhook_deliveries(&client, &rname).await;
                                store.set(st);
                            });
                        }
                    },
                    span { "Webhooks & Keys" }
                }
                button {
                    r#type: "button",
                    class: if sub == "tokens" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("tokens".to_owned()),
                    span { "Access Tokens" }
                    if repo_tokens_n > 0 {
                        span { class: "sm-count", "{repo_tokens_n}" }
                    }
                }
                button {
                    r#type: "button",
                    class: if sub == "jj_ops" { "sm-item active" } else { "sm-item" },
                    onclick: move |_| active_sub.set("jj_ops".to_owned()),
                    span { "JJ Op Log" }
                }
            }

            div { class: "settings-content",
                if sub == "jj_ops" {
                    h2 { class: "settings-title", "Jujutsu Operation Log & Undo" }
                    crate::web::visuals::JjOpLogPanel {
                        repo: repo.full_name.clone(),
                        can_undo: can_admin,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                } else if sub == "tokens" {
                    h2 { class: "settings-title", "Repository Access Tokens" }
                    ScopedTokensPanel {
                        scope_kind: "Repository".to_owned(),
                        target_pattern: repo.full_name.clone(),
                        editable_pattern: false,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                } else if sub == "mirrors" {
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
                                                        div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                            code { "{rule.branch_pattern}" }
                                                            if rule.require_signed_commits {
                                                                Badge { label: "signed commits".to_owned(), tone: StatusTone::Ok }
                                                            }
                                                            if rule.require_codeowners {
                                                                Badge { label: "CODEOWNERS".to_owned(), tone: StatusTone::Ok }
                                                            }
                                                        }
                                                        div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                            "force-push: "
                                                            if rule.block_force_push { "blocked" } else { "allowed" }
                                                            " · approvals: {rule.require_approvals} · CI required: "
                                                            if rule.require_ci { "yes" } else { "no" }
                                                            " · signed commits: "
                                                            if rule.require_signed_commits { "yes" } else { "no" }
                                                            " · CODEOWNERS: "
                                                            if rule.require_codeowners { "yes" } else { "no" }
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
                                            label { class: "choice",
                                                input { r#type: "checkbox", checked: bp_signed(), onchange: move |_| bp_signed.set(!bp_signed()) }
                                                b { "Require signed commits" }
                                                span { "require verified commit signatures on matching branches" }
                                            }
                                            label { class: "choice",
                                                input { r#type: "checkbox", checked: bp_codeowners(), onchange: move |_| bp_codeowners.set(!bp_codeowners()) }
                                                b { "Require CODEOWNERS approval" }
                                                span { "require approval from matched CODEOWNERS before merging" }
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
                                                                require_signed_commits: bp_signed(),
                                                                require_codeowners: bp_codeowners(),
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
                        let published = !repo.private
                            && rad.as_ref().map(|r| r.published).unwrap_or(repo.radicle_published);
                        let rid = rad.as_ref().and_then(|r| r.rid.clone()).or_else(|| repo.radicle_rid.clone());
                        let node_online = rad.as_ref().map(|r| r.node_online).unwrap_or(false);
                        let delegates = rad
                            .as_ref()
                            .map(|r| r.delegates.clone())
                            .filter(|d| !d.is_empty())
                            .unwrap_or_else(|| repo.radicle_delegates.clone());
                        let repo_seeds = rad.as_ref().map(|r| r.repo_seeds.clone()).unwrap_or_default();
                        let proposals = rad.as_ref().map(|r| r.proposals.clone()).unwrap_or_default();
                        let threshold = rad.as_ref().map(|r| r.threshold).unwrap_or(1);
                        let issues_cobs = rad.as_ref().map(|r| r.issues_cob_count).unwrap_or(0);
                        let patches_cobs = rad.as_ref().map(|r| r.patches_cob_count).unwrap_or(0);
                        let in_storage = rad.as_ref().map(|r| r.in_storage).unwrap_or(published);
                        let last_sync = rad.as_ref().and_then(|r| r.last_sync_at.clone());
                        let all_users = current
                            .overview
                            .data()
                            .map(|o| o.users.clone())
                            .unwrap_or_default();
                        let did_users: Vec<_> = all_users
                            .iter()
                            .filter(|u| u.radicle_did.is_some())
                            .cloned()
                            .collect();
                        let rn_pub = repo.full_name.clone();
                        let rn_unpub = repo.full_name.clone();
                        let rn_sync = repo.full_name.clone();
                        let rn_dadd = repo.full_name.clone();
                        let rn_thresh = repo.full_name.clone();
                        let c_pub = transport.clone();
                        let c_unpub = transport.clone();
                        let c_sync = transport.clone();
                        let c_dadd = transport.clone();
                        let c_thresh = transport.clone();
                        rsx! {
                            if let LoadState::Error(ref err) = current.radicle {
                                div { class: "alert-banner", style: "margin-bottom:var(--s4);justify-content:space-between",
                                    div { class: "inline-actions", style: "gap:8px",
                                        Icon { name: "warning".to_owned(), size: 15 }
                                        span { "Failed to load Radicle status: {err.message}" }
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
                                                        st.active_tab = RepoTab::Radicle;
                                                        st.load_active_tab(&client).await;
                                                        store.write().radicle = st.radicle;
                                                    });
                                                },
                                                "Retry"
                                            }
                                        }
                                    }
                                }
                            }
                            if repo.private {
                                div { class: "alert-banner", style: "margin-bottom:var(--s4)",
                                    Icon { name: "lock".to_owned(), size: 15 }
                                    span { "Private repositories cannot be published to Radicle — switching to private automatically unpublishes." }
                                }
                            }
                            if !node_online && !repo.private {
                                div { class: "alert-banner", style: "margin-bottom:var(--s4)",
                                    Icon { name: "warning".to_owned(), size: 15 }
                                    span { "Embedded radicle-node is currently offline; P2P announce and sync are paused until the node starts." }
                                }
                            }
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head",
                                    span { class: "inline-actions", Icon { name: "radicle".to_owned(), size: 15 } span { "Radicle Publishing" } }
                                    div { class: "inline-actions", style: "gap:6px",
                                        Badge {
                                            label: if node_online { "node online".to_owned() } else { "node offline".to_owned() },
                                            tone: if node_online { StatusTone::Ok } else { StatusTone::Warn },
                                        }
                                        Badge {
                                            label: if repo.private {
                                                "disabled (private)".to_owned()
                                            } else if published && !in_storage {
                                                "needs sync".to_owned()
                                            } else if published {
                                                "published".to_owned()
                                            } else {
                                                "unpublished".to_owned()
                                            },
                                            tone: if repo.private || (published && !in_storage) {
                                                StatusTone::Warn
                                            } else if published {
                                                StatusTone::Ok
                                            } else {
                                                StatusTone::None
                                            },
                                        }
                                    }
                                }
                                div { class: "gbox-body",
                                    dl { class: "kv",
                                        dt { "Status" } dd {
                                            if repo.private {
                                                "Unavailable for private repositories"
                                            } else if published && !in_storage {
                                                "Published (missing from local Radicle storage — click Sync now to recover)"
                                            } else if published {
                                                "Published to Radicle network"
                                            } else {
                                                "Local only"
                                            }
                                        }
                                        dt { "RID" } dd {
                                            if let Some(ref r) = rid {
                                                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                    code { "{r}" }
                                                    CopyButton { text: r.clone(), title: "Copy RID".to_owned() }
                                                    CopyButton { text: format!("rad clone {r}"), title: "Copy rad clone".to_owned() }
                                                    CopyButton { text: format!("rad seed {r}"), title: "Copy rad seed".to_owned() }
                                                    {
                                                        let rid_nav = r.clone();
                                                        let nav_page = try_use_context::<Signal<VecoPage>>();
                                                        let prefs = try_use_context::<Signal<super::radicle_explorer::RadicleViewerPrefs>>()
                                                            .map(|s| s())
                                                            .unwrap_or_default();
                                                        let ext_url = super::radicle_explorer::external_radicle_repo_url(&prefs.seed_host, r);
                                                        rsx! {
                                                            a {
                                                                class: if prefs.mode == super::radicle_explorer::RadicleViewerMode::External { "gbtn sm primary" } else { "gbtn sm ghost" },
                                                                href: "{ext_url}",
                                                                target: "_blank",
                                                                rel: "noopener",
                                                                "app.radicle.xyz ↗"
                                                            }
                                                            if prefs.mode == super::radicle_explorer::RadicleViewerMode::Builtin {
                                                                a {
                                                                    class: "gbtn sm ghost",
                                                                    href: "/radicle/{r}",
                                                                    onclick: move |e| {
                                                                        if let Some(mut pg) = nav_page {
                                                                            e.prevent_default();
                                                                            store.write().active_repo = None;
                                                                            pg.set(VecoPage::RadicleRepo(rid_nav.clone()));
                                                                        }
                                                                    },
                                                                    "Veco Explorer →"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            } else {
                                                span { class: "mute", "—" }
                                            }
                                        }
                                        dt { "Quorum" } dd { "{threshold} of {delegates.len().max(1)} delegate(s)" }
                                        dt { "COBs" } dd { "{issues_cobs} issue(s) · {patches_cobs} patch(es)" }
                                        if let Some(ls) = &last_sync {
                                            dt { "Last sync" } dd { "{rel_time(ls)}" }
                                        }
                                    }
                                    if !repo.private {
                                        div { class: "inline-actions", style: "margin-top:var(--s3);gap:8px;flex-wrap:wrap",
                                            if !published {
                                                select {
                                                    value: "{rad_scope_in}",
                                                    onchange: move |e| rad_scope_in.set(e.value()),
                                                    option { value: "all", "Scope: all peers" }
                                                    option { value: "followed", "Scope: followed peers" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm primary",
                                                    disabled: !node_online,
                                                    onclick: move |_| {
                                                        let client = c_pub.clone();
                                                        let rname = rn_pub.clone();
                                                        let sc = Some(rad_scope_in());
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.set_radicle_config(&client, &rname, true, sc).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Publish to Radicle"
                                                }
                                            } else {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    disabled: !node_online,
                                                    onclick: move |_| {
                                                        let client = c_sync.clone();
                                                        let rname = rn_sync.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.radicle_sync(&client, &rname).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    Icon { name: "refresh".to_owned(), size: 13 }
                                                    span { "Sync Now" }
                                                }
                                                ConfirmButton {
                                                    label: "Unpublish from Radicle".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c_unpub.clone();
                                                        let rname = rn_unpub.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.set_radicle_publish(&client, &rname, false).await {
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
                            if !repo.private && published {
                                div { class: "gbox", style: "margin-bottom:var(--s4)",
                                    div { class: "gbox-head", span { "Per-Repo Seed Sync ({repo_seeds.len()})" } }
                                    if repo_seeds.is_empty() {
                                        div { class: "gbox-body empty", "No known seeds advertising this repository yet." }
                                    } else {
                                        table {
                                            thead { tr { th { "Seed" } th { "Connection" } th { "Sync" } th { "Addresses" } } }
                                            tbody {
                                                for s in &repo_seeds {
                                                    tr {
                                                        td {
                                                            crate::web::radicle_explorer::RadicleDidBadge {
                                                                did_or_nid: s.nid.clone(),
                                                                alias: s.alias.clone(),
                                                                users: all_users.clone(),
                                                                on_flash: Some(on_flash),
                                                            }
                                                        }
                                                        td {
                                                            Badge {
                                                                label: if s.connected { "connected".to_owned() } else { "offline".to_owned() },
                                                                tone: if s.connected { StatusTone::Ok } else { StatusTone::None },
                                                            }
                                                        }
                                                        td {
                                                            Badge {
                                                                label: s.sync_status.clone(),
                                                                tone: if s.sync_status == "synced" { StatusTone::Ok } else if s.sync_status == "out_of_sync" { StatusTone::Warn } else { StatusTone::None },
                                                            }
                                                        }
                                                        td { code { "{s.addrs.join(\", \")}" } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "gbox", style: "margin-bottom:var(--s4)",
                                    div { class: "gbox-head",
                                        span { "Radicle Delegates ({delegates.len()}) · Threshold {threshold}" }
                                    }
                                    if delegates.is_empty() {
                                        div { class: "gbox-body empty", "No delegates listed." }
                                    } else {
                                        for did in &delegates {
                                            {
                                                let did_rm = did.clone();
                                                let rn_rm = repo.full_name.clone();
                                                let c_rm = transport.clone();
                                                rsx! {
                                                    div { class: "gbox-row",
                                                        crate::web::radicle_explorer::RadicleDidBadge {
                                                            did_or_nid: did.clone(),
                                                            is_delegate: true,
                                                            users: all_users.clone(),
                                                            on_flash: Some(on_flash),
                                                        }
                                                        ConfirmButton {
                                                            label: "Remove".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_rm.clone();
                                                                let rname = rn_rm.clone();
                                                                let req = RadicleDelegateReq {
                                                                    did: did_rm.clone(),
                                                                    action: "remove".to_owned(),
                                                                };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.radicle_delegate(&client, &rname, req).await {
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
                                    div { class: "gbox-body stack",
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            input {
                                                placeholder: "did:key:z6Mk...",
                                                value: "{rad_delegate_in}",
                                                oninput: move |e| rad_delegate_in.set(e.value()),
                                            }
                                            if !did_users.is_empty() {
                                                select {
                                                    onchange: move |e| {
                                                        let v = e.value();
                                                        if !v.is_empty() {
                                                            rad_delegate_in.set(v);
                                                        }
                                                    },
                                                    option { value: "", "Pick Veco user DID…" }
                                                    for u in &did_users {
                                                        if let Some(ref udid) = u.radicle_did {
                                                            option { value: "{udid}", "@{u.username} ({short_did(udid)})" }
                                                        }
                                                    }
                                                }
                                            }
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm primary",
                                                onclick: move |_| {
                                                    let did = rad_delegate_in().trim().to_owned();
                                                    if did.is_empty() {
                                                        return;
                                                    }
                                                    let client = c_dadd.clone();
                                                    let rname = rn_dadd.clone();
                                                    let req = RadicleDelegateReq {
                                                        did,
                                                        action: "add".to_owned(),
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.radicle_delegate(&client, &rname, req).await {
                                                            Ok(r) => {
                                                                rad_delegate_in.set(String::new());
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Add delegate"
                                            }
                                        }
                                        div { class: "inline-actions", style: "gap:8px",
                                            span { class: "mute", "Quorum threshold:" }
                                            input {
                                                r#type: "number",
                                                min: "1",
                                                style: "width:72px",
                                                value: "{rad_threshold_in}",
                                                oninput: move |e| rad_threshold_in.set(e.value()),
                                            }
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                onclick: move |_| {
                                                    let Ok(t) = rad_threshold_in().trim().parse::<usize>() else {
                                                        on_flash.call(Flash::error("Threshold must be a positive integer"));
                                                        return;
                                                    };
                                                    let client = c_thresh.clone();
                                                    let rname = rn_thresh.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.radicle_set_threshold(&client, &rname, t).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Update threshold"
                                            }
                                        }
                                    }
                                }
                                if !proposals.is_empty() {
                                    div { class: "gbox",
                                        div { class: "gbox-head", span { "Identity Proposals ({proposals.len()})" } }
                                        for p in proposals {
                                            {
                                                let pid_a = p.id.clone();
                                                let pid_r = p.id.clone();
                                                let rn_a = repo.full_name.clone();
                                                let rn_r = repo.full_name.clone();
                                                let ca = transport.clone();
                                                let cr = transport.clone();
                                                rsx! {
                                                    div { class: "gbox-row",
                                                        div {
                                                            div { class: "inline-actions", style: "gap:6px",
                                                                Badge {
                                                                    label: p.state.clone(),
                                                                    tone: if p.state == "accepted" { StatusTone::Ok } else if p.state == "active" { StatusTone::Warn } else { StatusTone::None },
                                                                }
                                                                strong { "{p.title}" }
                                                                code { class: "mute", "{p.id.chars().take(7).collect::<String>()}" }
                                                            }
                                                            div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                                "threshold {p.threshold} · {p.delegates.len()} delegate(s) · {p.accept_count} signature(s)"
                                                            }
                                                        }
                                                        if p.state == "active" {
                                                            div { class: "inline-actions", style: "gap:6px",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "gbtn sm primary",
                                                                    onclick: move |_| {
                                                                        let client = ca.clone();
                                                                        let rname = rn_a.clone();
                                                                        let rev = pid_a.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.radicle_act_proposal(&client, &rname, rev, "accept".to_owned()).await {
                                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Accept"
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "gbtn sm danger",
                                                                    onclick: move |_| {
                                                                        let client = cr.clone();
                                                                        let rname = rn_r.clone();
                                                                        let rev = pid_r.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.radicle_act_proposal(&client, &rname, rev, "reject".to_owned()).await {
                                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Reject"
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
                } else if sub == "hooks" {
                    h2 { class: "settings-title", "Webhooks & Deploy Keys" }
                    {
                        let hooks = settings_view.as_ref().map(|s| s.webhooks.clone()).unwrap_or_default();
                        let dkeys = settings_view.as_ref().map(|s| s.deploy_keys.clone()).unwrap_or_default();
                        let deliveries = current.webhook_deliveries.data().cloned().unwrap_or_default();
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
                                                                    let mut st = store.read().clone();
                                                                    match st.test_webhook(&client, &rname, &id).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "Test Ping"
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
                                            label { "secret (optional)" }
                                            input { r#type: "password", placeholder: "HMAC signing secret", value: "{wh_secret}", oninput: move |e| wh_secret.set(e.value()) }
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
                                                            let sec = wh_secret().trim().to_owned();
                                                            let req = AddWebhookReq {
                                                                url: wh_url().trim().to_owned(),
                                                                events,
                                                                secret: (!sec.is_empty()).then_some(sec),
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
                                                                        wh_secret.set(String::new());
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

                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head",
                                    span { "Recent Deliveries ({deliveries.len()})" }
                                    {
                                        let rn_ref = repo.full_name.clone();
                                        let c_ref = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                onclick: move |_| {
                                                    let client = c_ref.clone();
                                                    let rname = rn_ref.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        let _ = st.load_webhook_deliveries(&client, &rname).await;
                                                        store.set(st);
                                                    });
                                                },
                                                "Refresh"
                                            }
                                        }
                                    }
                                }
                                if deliveries.is_empty() {
                                    div { class: "gbox-body empty", "No webhook deliveries recorded yet." }
                                } else {
                                    table {
                                        thead { tr { th { "Event" } th { "Status" } th { "Time" } th { "Error" } th { "" } } }
                                        tbody {
                                            for del in deliveries {
                                                {
                                                    let did = del.id.clone();
                                                    let rn_rp = repo.full_name.clone();
                                                    let c_rp = transport.clone();
                                                    let code = del.status_code.unwrap_or(0);
                                                    let tone = if (200..300).contains(&code) {
                                                        StatusTone::Ok
                                                    } else if code == 0 {
                                                        StatusTone::Warn
                                                    } else {
                                                        StatusTone::Fail
                                                    };
                                                    rsx! {
                                                        tr {
                                                            td { code { "{del.event}" } }
                                                            td { Badge { label: if code > 0 { code.to_string() } else { "pending".to_owned() }, tone } }
                                                            td { class: "mute", "{rel_time(&del.timestamp)}" }
                                                            td { class: "mute", if del.error.is_empty() { "—" } else { "{del.error}" } }
                                                            td {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "gbtn sm ghost",
                                                                    onclick: move |_| {
                                                                        let client = c_rp.clone();
                                                                        let rname = rn_rp.clone();
                                                                        let id = did.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.replay_webhook(&client, &rname, &id).await {
                                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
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
                                super::workspace::projects::TemplateToggle{repo:repo.full_name.clone(),enabled:repo.is_template}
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
pub fn OrgSettingsContent(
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
    let mut team_name_in = use_signal(String::new);
    let mut team_perm_in = use_signal(|| "write".to_owned());
    let mut team_member_inputs = use_signal(BTreeMap::<String, String>::new);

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
    let org_pattern = format!("{}/*", org.name);
    let org_tokens_n = ov
        .tokens
        .iter()
        .filter(|t| token_applies_to_scope(t, &org_pattern))
        .count();
    let nav = try_use_context::<crate::web::NavSection>();

    rsx! {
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
                button { r#type: "button", class: if sub() == "tokens" { "sm-item active" } else { "sm-item" }, onclick: move |_| sub.set("tokens".to_owned()),
                    span { "Access Tokens" }
                    if org_tokens_n > 0 { span { class: "sm-count", "{org_tokens_n}" } }
                }
            }
            div { class: "settings-content",
                if sub() == "tokens" {
                    h2 { class: "settings-title", "Organization & Folder Access Tokens" }
                    ScopedTokensPanel {
                        scope_kind: "Organization".to_owned(),
                        target_pattern: org_pattern.clone(),
                        editable_pattern: true,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                } else if sub() == "mirrors" {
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
                        if signed_in {
                            div { class: "gbox-row",
                                div { class: "inline-actions", style: "gap:8px;flex:1;flex-wrap:wrap",
                                    input { placeholder: "New team name…", value: "{team_name_in}", oninput: move |e| team_name_in.set(e.value()) }
                                    select {
                                        value: "{team_perm_in}",
                                        onchange: move |e| team_perm_in.set(e.value()),
                                        option { value: "read", "read" }
                                        option { value: "write", "write" }
                                        option { value: "admin", "admin" }
                                    }
                                    {
                                        let o = org.name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm primary",
                                                onclick: move |_| {
                                                    let req = CreateTeamReq {
                                                        name: team_name_in().trim().to_owned(),
                                                        permission: team_perm_in(),
                                                    };
                                                    if req.name.is_empty() {
                                                        return;
                                                    }
                                                    let client = c.clone();
                                                    let oname = o.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_team(&client, &oname, req).await {
                                                            Ok(r) => {
                                                                team_name_in.set(String::new());
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Create team"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if org.teams.is_empty() {
                            div { class: "gbox-body empty", "No teams configured." }
                        } else {
                            for t in &org.teams {
                                {
                                    let tname = t.name.clone();
                                    let tname_in = t.name.clone();
                                    let tname_add = t.name.clone();
                                    let tname_del = t.name.clone();
                                    let oname_add = org.name.clone();
                                    let oname_del = org.name.clone();
                                    let c_add = transport.clone();
                                    let c_del = transport.clone();
                                    let cur_m_in = team_member_inputs.read().get(&t.name).cloned().unwrap_or_default();
                                    rsx! {
                                        div { class: "gbox-row", style: "flex-direction:column;align-items:stretch;gap:8px",
                                            div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap",
                                                div { class: "inline-actions", style: "gap:8px",
                                                    b { "{t.name}" }
                                                    Badge { label: t.permission.clone(), tone: if t.permission == "admin" { StatusTone::Ok } else { StatusTone::None } }
                                                }
                                                if signed_in {
                                                    ConfirmButton {
                                                        label: "Delete team".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c_del.clone();
                                                            let oname = oname_del.clone();
                                                            let tn = tname_del.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_team(&client, &oname, &tn).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                    }
                                                }
                                            }
                                            div { class: "tag-list",
                                                if t.members.is_empty() {
                                                    span { class: "mute", style: "font-size:var(--site-font-tiny)", "No members" }
                                                } else {
                                                    for tm in &t.members {
                                                        {
                                                            let tm_u = tm.clone();
                                                            let oname_rm = org.name.clone();
                                                            let tname_rm = tname.clone();
                                                            let c_rm = transport.clone();
                                                            rsx! {
                                                                span { class: "pill",
                                                                    span { "@{tm}" }
                                                                    if signed_in {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "blob-icon-btn",
                                                                            title: "Remove from team",
                                                                            onclick: move |_| {
                                                                                let client = c_rm.clone();
                                                                                let oname = oname_rm.clone();
                                                                                let tn = tname_rm.clone();
                                                                                let u = tm_u.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.remove_team_member(&client, &oname, &tn, &u).await {
                                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                    store.set(st);
                                                                                });
                                                                            },
                                                                            "×"
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if signed_in {
                                                div { class: "inline-actions", style: "gap:6px",
                                                    input {
                                                        placeholder: "Add member to {t.name}…",
                                                        value: "{cur_m_in}",
                                                        oninput: move |e| {
                                                            let mut m = team_member_inputs.read().clone();
                                                            m.insert(tname_in.clone(), e.value());
                                                            team_member_inputs.set(m);
                                                        },
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "gbtn sm",
                                                        onclick: move |_| {
                                                            let uname = team_member_inputs
                                                                .read()
                                                                .get(&tname_add)
                                                                .cloned()
                                                                .unwrap_or_default()
                                                                .trim()
                                                                .to_owned();
                                                            if uname.is_empty() {
                                                                return;
                                                            }
                                                            let client = c_add.clone();
                                                            let oname = oname_add.clone();
                                                            let tn = tname_add.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_team_member(&client, &oname, &tn, TeamMemberReq { username: uname }).await {
                                                                    Ok(r) => {
                                                                        let mut m = team_member_inputs.read().clone();
                                                                        m.remove(&tn);
                                                                        team_member_inputs.set(m);
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Add"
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
                                                            if let Some(n) = nav {
                                                                n.select(if signed_in { "orgs" } else { "explore" });
                                                            }
                                                            page.set(if signed_in {
                                                                VecoPage::Orgs
                                                            } else {
                                                                VecoPage::Root
                                                            });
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
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| initial_sub.peek().clone());
    let mut pat_name = use_signal(String::new);
    let mut pat_repo_pattern = use_signal(String::new);
    let mut pat_repo_role = use_signal(|| "rw".to_owned());
    let mut pat_scopes = use_signal(|| {
        let mut s = BTreeSet::new();
        s.insert("repo:read".to_owned());
        s.insert("repo:write".to_owned());
        s
    });
    let mut pat_expiry = use_signal(|| "30".to_owned());
    let mut trash_restore_paths = use_signal(BTreeMap::<String, String>::new);

    let mut gpg_id = use_signal(String::new);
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
    let radicle_did = me
        .as_ref()
        .and_then(|u| u.radicle_did.clone())
        .unwrap_or_default();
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

    let nav = try_use_context::<crate::web::NavSection>();
    let uname_hdr = current_user.clone().unwrap_or_else(|| "Account".to_owned());
    let uname_click = current_user.clone();

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "settings".to_owned(), size: 18 }
                        if let Some(u) = uname_click {
                            {
                                let u_href = format!("/u/{}", encode_segment(&u));
                                rsx! {
                                    a {
                                        class: "repo-owner",
                                        href: "{u_href}",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            if let Some(n) = nav {
                                                n.select("profile");
                                            }
                                            page.set(VecoPage::User {
                                                username: u.clone(),
                                                folder: None,
                                            });
                                        },
                                        "{uname_hdr}"
                                    }
                                    span { class: "repo-sep", aria_hidden: "true", "/" }
                                }
                            }
                        }
                        span { class: "repo-name", "Settings" }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "User settings navigation",
                    button {
                        r#type: "button",
                        class: if sub() == "profile" { "on" } else { "" },
                        onclick: move |_| sub.set("profile".to_owned()),
                        Icon { name: "user".to_owned(), size: 15 }
                        span { class: "label", "Profile" }
                    }
                    button {
                        r#type: "button",
                        class: if sub() == "mirrors" { "on" } else { "" },
                        onclick: move |_| sub.set("mirrors".to_owned()),
                        Icon { name: "mirror".to_owned(), size: 15 }
                        span { class: "label", "Git mirrors" }
                        if !user_mirrored_repos.is_empty() {
                            span { class: "count", "{user_mirrored_repos.len()}" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: if sub() == "keys" { "on" } else { "" },
                        onclick: move |_| sub.set("keys".to_owned()),
                        Icon { name: "key".to_owned(), size: 15 }
                        span { class: "label", "SSH / GPG Keys" }
                    }
                    button {
                        r#type: "button",
                        class: if sub() == "tokens" { "on" } else { "" },
                        onclick: move |_| sub.set("tokens".to_owned()),
                        Icon { name: "key".to_owned(), size: 15 }
                        span { class: "label", "Access Tokens" }
                        if tokens_n > 0 {
                            span { class: "count", "{tokens_n}" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: if sub() == "trash" { "on" } else { "" },
                        onclick: move |_| sub.set("trash".to_owned()),
                        Icon { name: "trash".to_owned(), size: 15 }
                        span { class: "label", "Trash" }
                        if trash_n > 0 {
                            span { class: "count warn", "{trash_n}" }
                        }
                    }
                }
            }
        }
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
                                                                email: String::new(),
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
                                    label { "expires" }
                                    select {
                                        value: "{pat_expiry}",
                                        onchange: move |e| pat_expiry.set(e.value()),
                                        option { value: "7", "7 days" }
                                        option { value: "30", "30 days" }
                                        option { value: "90", "90 days" }
                                        option { value: "365", "365 days" }
                                        option { value: "never", "Never" }
                                    }
                                }
                                div { class: "fields",
                                    label { "scope path (optional)" }
                                    input {
                                        placeholder: "Leave blank for all repos, or e.g. servworks/*, servworks/folder/*, servworks/desk",
                                        value: "{pat_repo_pattern}",
                                        oninput: move |e| pat_repo_pattern.set(e.value()),
                                    }
                                    if !pat_repo_pattern().trim().is_empty() {
                                        label { "access" }
                                        select {
                                            value: "{pat_repo_role}",
                                            onchange: move |e| {
                                                let v = e.value();
                                                if v == "desk" {
                                                    pat_scopes.set(default_scopes_for_role("desk"));
                                                }
                                                pat_repo_role.set(v);
                                            },
                                            option { value: "r", "Read (r)" }
                                            option { value: "desk", "Desk sync only (refs/desk/* + issues)" }
                                            option { value: "rw", "Read & Write (rw)" }
                                            option { value: "admin", "Admin (rwa)" }
                                        }
                                    }
                                }
                                div {
                                    div { class: "mute", style: "font-size:var(--site-font-tiny);margin-bottom:6px", "Scopes ({pat_scopes.read().len()} selected)" }
                                    div { class: "scope-grid",
                                        for sc in VECO_PAT_SCOPES {
                                            {
                                                let sc_name = (*sc).to_owned();
                                                let checked = pat_scopes.read().contains(&sc_name);
                                                rsx! {
                                                    label { class: if checked { "scope-chip on" } else { "scope-chip" },
                                                        input {
                                                            r#type: "checkbox",
                                                            checked,
                                                            onchange: move |_| {
                                                                let mut s = pat_scopes.read().clone();
                                                                if !s.remove(&sc_name) {
                                                                    s.insert(sc_name.clone());
                                                                }
                                                                pat_scopes.set(s);
                                                            },
                                                        }
                                                        code { "{sc}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let scopes: Vec<String> = pat_scopes.read().iter().cloned().collect();
                                                    let expires_in_days = pat_expiry().parse::<u32>().ok();
                                                    let mut repos = BTreeMap::new();
                                                    let pat_clean = pat_repo_pattern().trim().trim_matches('/').to_owned();
                                                    if !pat_clean.is_empty() {
                                                        repos.insert(pat_clean, grant_for_role(&pat_repo_role()));
                                                    }
                                                    let req = CreatePatReq {
                                                        name: pat_name().trim().to_owned(),
                                                        scopes,
                                                        repos,
                                                        expires_in_days,
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_pat(&client, req).await {
                                                            Ok(_) => {
                                                                pat_name.set(String::new());
                                                                pat_repo_pattern.set(String::new());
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
                                                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                    b { "{t.name}" }
                                                    if t.repos.is_empty() {
                                                        span { class: "chip", "all repos" }
                                                    } else {
                                                        for (pat, g) in &t.repos {
                                                            span { class: "chip", "{pat} ({g.short_label()})" }
                                                        }
                                                    }
                                                }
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
                                    let id_in = tr.id.clone();
                                    let id1 = tr.id.clone();
                                    let id2 = tr.id.clone();
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    let custom_to = trash_restore_paths.read().get(&tr.id).cloned().unwrap_or_default();
                                    rsx! {
                                        div { class: "gbox-row", style: "flex-wrap:wrap;gap:8px",
                                            div {
                                                b { "{tr.full_name}" }
                                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "deleted {rel_time(&tr.deleted_at)}" }
                                            }
                                            div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                input {
                                                    placeholder: "Restore to path (optional)",
                                                    value: "{custom_to}",
                                                    oninput: move |e| {
                                                        let mut m = trash_restore_paths.read().clone();
                                                        m.insert(id_in.clone(), e.value());
                                                        trash_restore_paths.set(m);
                                                    },
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        let client = c1.clone();
                                                        let id = id1.clone();
                                                        let dst = trash_restore_paths
                                                            .read()
                                                            .get(&id)
                                                            .map(|s| s.trim().to_owned())
                                                            .filter(|s| !s.is_empty());
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.restore_trash_to(&client, &id, dst).await {
                                                                Ok(r) => {
                                                                    let mut m = trash_restore_paths.read().clone();
                                                                    m.remove(&id);
                                                                    trash_restore_paths.set(m);
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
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
                                dt { "Radicle DID" } dd {
                                    if radicle_did.trim().is_empty() {
                                        span { class: "mute", "Not linked (managed via Radicle identity)" }
                                    } else {
                                        div { class: "inline-actions", style: "gap:6px",
                                            code { "{radicle_did}" }
                                            CopyButton { text: radicle_did.clone(), title: "Copy Radicle DID".to_owned() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    super::radicle_explorer::RadicleViewerSettingsCard {}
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
                                                        radicle_did: None,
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

    let mut acl_toml = use_signal(String::new);
    let mut chk_principal = use_signal(String::new);
    let mut chk_action = use_signal(|| "repo:read".to_owned());
    let mut chk_path = use_signal(String::new);
    let mut chk_ref = use_signal(String::new);

    let mut audit_principal = use_signal(String::new);
    let mut audit_path = use_signal(String::new);
    let mut audit_action = use_signal(String::new);
    let mut audit_denied_only = use_signal(|| false);

    let mut new_user_name = use_signal(String::new);
    let mut new_user_display = use_signal(String::new);
    let mut new_user_email = use_signal(String::new);
    let mut new_user_admin = use_signal(|| false);

    let mut rad_seed_rid = use_signal(String::new);
    let mut rad_seed_scope = use_signal(|| "followed".to_owned());
    let mut rad_seed_fetch = use_signal(|| true);
    let mut rad_follow_nid = use_signal(String::new);
    let mut rad_follow_alias = use_signal(String::new);
    let mut rad_connect_addr = use_signal(String::new);
    let mut rad_connect_persistent = use_signal(|| false);
    let mut rad_fetch_peer = use_signal(String::new);
    let mut rad_routing_filter = use_signal(String::new);

    let current = store.read().clone();
    let Some(ov) = current.overview.data().cloned() else {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Loading site status…" } } };
    };

    if !is_admin {
        return rsx! { div { class: "gbox", div { class: "gbox-body empty", "Administrator privileges required." } } };
    }

    let total_mirrors: usize = ov.repos.iter().map(|r| r.mirrors.len()).sum();
    let published_rad: Vec<&GitRepoSummary> = ov
        .repos
        .iter()
        .filter(|r| !r.private && r.radicle_published)
        .collect();

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: "shield".to_owned(), size: 18 }
                        span { class: "repo-name", "Site Administration" }
                    }
                }
            }
            div { class: "band-tabs-row",
                nav { class: "tabs", aria_label: "Site administration sections",
                    button {
                        r#type: "button",
                        class: if matches!(sub().as_str(), "overview" | "doctor" | "acl") { "on" } else { "" },
                        onclick: move |_| sub.set("overview".to_owned()),
                        Icon { name: "activity".to_owned(), size: 15 }
                        span { class: "label", "System" }
                    }
                    button {
                        r#type: "button",
                        class: if matches!(sub().as_str(), "users" | "orgs" | "repos") { "on" } else { "" },
                        onclick: move |_| sub.set("users".to_owned()),
                        Icon { name: "user".to_owned(), size: 15 }
                        span { class: "label", "Management" }
                        span { class: "count", "{ov.users.len()}" }
                    }
                    button {
                        r#type: "button",
                        class: if matches!(sub().as_str(), "radicle" | "mirrors" | "known-hosts") { "on" } else { "" },
                        onclick: {
                            let c = transport.clone();
                            move |_| {
                                sub.set("radicle".to_owned());
                                let client = c.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    let _ = st.load_radicle_node(&client).await;
                                    store.write().radicle_node = st.radicle_node;
                                });
                            }
                        },
                        Icon { name: "radicle".to_owned(), size: 15 }
                        span { class: "label", "Federation" }
                    }
                    button {
                        r#type: "button",
                        class: if matches!(sub().as_str(), "lfs" | "webhooks" | "trash") { "on" } else { "" },
                        onclick: move |_| sub.set("lfs".to_owned()),
                        Icon { name: "server".to_owned(), size: 15 }
                        span { class: "label", "Storage & Hooks" }
                    }
                }
            }
        }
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
                        button {
                            r#type: "button",
                            class: if sub() == "acl" { "sm-item active" } else { "sm-item" },
                            onclick: {
                                let c = transport.clone();
                                move |_| {
                                    sub.set("acl".to_owned());
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        if let Ok(pol) = st.load_acl_policy(&client).await {
                                            acl_toml.set(pol.toml);
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            span { "ACL Policy" }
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
                        button {
                            r#type: "button",
                            class: if sub() == "radicle" { "sm-item active" } else { "sm-item" },
                            onclick: {
                                let c = transport.clone();
                                move |_| {
                                    sub.set("radicle".to_owned());
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        let _ = st.load_radicle_node(&client).await;
                                        store.write().radicle_node = st.radicle_node;
                                    });
                                }
                            },
                            span { "Radicle Node" }
                            span { class: "sm-count", "{ov.radicle_status.seeded_repos.max(published_rad.len())}" }
                        }
                    }
                }
            }

            div { class: "settings-content",
                if sub() == "acl" {
                    h2 { class: "settings-title", "ACL Policy & Access Tester" }
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head",
                            span { "Policy TOML" }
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
                                                match st.load_acl_policy(&client).await {
                                                    Ok(pol) => {
                                                        acl_toml.set(pol.toml);
                                                        on_flash.call(Flash::success("ACL policy reloaded"));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Reload"
                                    }
                                }
                            }
                        }
                        div { class: "gbox-body",
                            div { class: "stack",
                                textarea {
                                    class: "mono acl-editor",
                                    rows: 16,
                                    placeholder: "# veco ACL policy TOML…",
                                    value: "{acl_toml}",
                                    oninput: move |e| acl_toml.set(e.value()),
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let body = acl_toml();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.save_acl_policy(&client, body).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save Policy"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head", span { "Test Access (acl:check / acl:explain)" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "principal" }
                                    input { placeholder: "user:alice or anonymous", value: "{chk_principal}", oninput: move |e| chk_principal.set(e.value()) }
                                    label { "action" }
                                    input { placeholder: "repo:read, repo:write, repo:admin", value: "{chk_action}", oninput: move |e| chk_action.set(e.value()) }
                                    label { "path" }
                                    input { placeholder: "owner/repo", value: "{chk_path}", oninput: move |e| chk_path.set(e.value()) }
                                    label { "ref (optional)" }
                                    input { placeholder: "refs/heads/main", value: "{chk_ref}", oninput: move |e| chk_ref.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let rf = chk_ref().trim().to_owned();
                                                    let req = AclCheckReq {
                                                        principal: chk_principal().trim().to_owned(),
                                                        action: chk_action().trim().to_owned(),
                                                        path: chk_path().trim().to_owned(),
                                                        ref_name: (!rf.is_empty()).then_some(rf),
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        if let Err(e) = st.check_acl(&client, req).await {
                                                            on_flash.call(Flash::error(e.message));
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Evaluate Access"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(dec) = &current.acl_decision {
                            div { class: "gbox-body acl-decision", style: "border-top:1px solid var(--line)",
                                div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap;margin-bottom:8px",
                                    Badge {
                                        label: if dec.allowed { "ALLOW".to_owned() } else { "DENY".to_owned() },
                                        tone: if dec.allowed { StatusTone::Ok } else { StatusTone::Fail },
                                    }
                                    if !dec.effective_path.is_empty() {
                                        code { "{dec.effective_path}" }
                                    }
                                    if !dec.reason.is_empty() {
                                        span { class: "mute", "{dec.reason}" }
                                    }
                                }
                                if !dec.requirements.is_empty() {
                                    div { class: "tag-list", style: "margin-bottom:8px",
                                        span { class: "mute", style: "font-size:var(--site-font-tiny)", "Requirements:" }
                                        for req_item in &dec.requirements {
                                            Badge { label: req_item.clone(), tone: StatusTone::Warn }
                                        }
                                    }
                                }
                                if !dec.trace.is_empty() {
                                    table {
                                        thead { tr { th { "Step" } th { "Source" } th { "Outcome" } th { "Detail" } } }
                                        tbody {
                                            for (idx, step) in dec.trace.iter().enumerate() {
                                                {
                                                    let st_tone = match step.outcome.to_ascii_lowercase().as_str() {
                                                        "allow" | "allowed" | "match" => StatusTone::Ok,
                                                        "deny" | "denied" => StatusTone::Fail,
                                                        _ => StatusTone::None,
                                                    };
                                                    rsx! {
                                                        tr { class: "acl-trace-row",
                                                            td { class: "mute", "{idx + 1}" }
                                                            td { code { "{step.source}" } }
                                                            td { Badge { label: step.outcome.clone(), tone: st_tone } }
                                                            td { "{step.detail}" }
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
                } else if sub() == "doctor" {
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
                                    div { class: "inline-actions", style: "margin-bottom:10px",
                                        Badge {
                                            label: if doc.ok { "healthy".to_owned() } else { "issues detected".to_owned() },
                                            tone: if doc.ok { StatusTone::Ok } else { StatusTone::Warn },
                                        }
                                        span { class: "mute", "{doc.checks.len()} check(s)" }
                                    }
                                    if !doc.stats.is_empty() {
                                        div { class: "kpis", style: "margin-bottom:12px",
                                            for (k, v) in &doc.stats {
                                                {
                                                    let disp = if let Some(n) = v.as_u64() {
                                                        if k.contains("bytes") || k.contains("size") {
                                                            format_bytes(n)
                                                        } else {
                                                            n.to_string()
                                                        }
                                                    } else if let Some(s) = v.as_str() {
                                                        s.to_owned()
                                                    } else {
                                                        v.to_string()
                                                    };
                                                    rsx! {
                                                        div { class: "kpi",
                                                            span { class: "label", "{k.replace('_', \" \")}" }
                                                            span { class: "val", "{disp}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if !doc.checks.is_empty() {
                                    table {
                                        thead { tr { th { "Check" } th { "Status" } th { "Detail" } } }
                                        tbody {
                                            for (idx, chk) in doc.checks.iter().enumerate() {
                                                {
                                                    let name = chk
                                                        .get("name")
                                                        .or_else(|| chk.get("check"))
                                                        .or_else(|| chk.get("id"))
                                                        .and_then(|v| v.as_str())
                                                        .map(ToOwned::to_owned)
                                                        .unwrap_or_else(|| format!("check-{}", idx + 1));
                                                    let ok_flag = chk
                                                        .get("ok")
                                                        .and_then(|v| v.as_bool())
                                                        .or_else(|| {
                                                            chk.get("status").and_then(|v| v.as_str()).map(|s| {
                                                                matches!(s.to_ascii_lowercase().as_str(), "ok" | "pass" | "passed" | "healthy")
                                                            })
                                                        })
                                                        .unwrap_or(true);
                                                    let status_lbl = chk
                                                        .get("status")
                                                        .and_then(|v| v.as_str())
                                                        .map(ToOwned::to_owned)
                                                        .unwrap_or_else(|| if ok_flag { "ok".to_owned() } else { "fail".to_owned() });
                                                    let detail = chk
                                                        .get("detail")
                                                        .or_else(|| chk.get("message"))
                                                        .or_else(|| chk.get("error"))
                                                        .and_then(|v| v.as_str())
                                                        .map(ToOwned::to_owned)
                                                        .unwrap_or_else(|| {
                                                            if chk.is_string() {
                                                                chk.as_str().unwrap_or_default().to_owned()
                                                            } else {
                                                                String::new()
                                                            }
                                                        });
                                                    rsx! {
                                                        tr {
                                                            td { b { "{name}" } }
                                                            td {
                                                                Badge {
                                                                    label: status_lbl,
                                                                    tone: if ok_flag { StatusTone::Ok } else { StatusTone::Fail },
                                                                }
                                                            }
                                                            td { class: "mute", "{detail}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            },
                            _ => rsx! { div { class: "gbox-body empty", "Loading doctor report…" } },
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head", span { "ACL Audit Log" } }
                        div { class: "gbox-body", style: "border-bottom:1px solid var(--line)",
                            div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                input { placeholder: "Principal…", value: "{audit_principal}", oninput: move |e| audit_principal.set(e.value()) }
                                input { placeholder: "Path…", value: "{audit_path}", oninput: move |e| audit_path.set(e.value()) }
                                input { placeholder: "Action…", value: "{audit_action}", oninput: move |e| audit_action.set(e.value()) }
                                label { class: "inline-actions", style: "gap:5px;font-size:var(--site-font-tiny)",
                                    input {
                                        r#type: "checkbox",
                                        checked: audit_denied_only(),
                                        onchange: move |_| audit_denied_only.set(!audit_denied_only()),
                                    }
                                    span { "Denied only" }
                                }
                                {
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm primary",
                                            onclick: move |_| {
                                                let p = audit_principal().trim().to_owned();
                                                let pa = audit_path().trim().to_owned();
                                                let ac = audit_action().trim().to_owned();
                                                let filter = AclAuditFilter {
                                                    principal: (!p.is_empty()).then_some(p),
                                                    path: (!pa.is_empty()).then_some(pa),
                                                    action: (!ac.is_empty()).then_some(ac),
                                                    denied_only: audit_denied_only(),
                                                    limit: Some(50),
                                                };
                                                let client = c.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    if let Err(e) = st.load_acl_audit_filtered(&client, filter).await {
                                                        on_flash.call(Flash::error(e.message));
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Filter"
                                        }
                                    }
                                }
                            }
                        }
                        match &current.acl_audit {
                            LoadState::Ready(entries) if !entries.is_empty() => rsx! {
                                table {
                                    thead { tr { th { "Time" } th { "Principal" } th { "Action" } th { "Path" } th { "Result" } } }
                                    tbody {
                                        for e in entries.iter().take(50) {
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
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head", span { "Create User" } }
                        div { class: "gbox-body",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "username" }
                                    input { placeholder: "alice", value: "{new_user_name}", oninput: move |e| new_user_name.set(e.value()) }
                                    label { "display name" }
                                    input { placeholder: "Alice Smith", value: "{new_user_display}", oninput: move |e| new_user_display.set(e.value()) }
                                    label { "email" }
                                    input { placeholder: "alice@example.com", value: "{new_user_email}", oninput: move |e| new_user_email.set(e.value()) }
                                }
                                label { class: "choice",
                                    input { r#type: "checkbox", checked: new_user_admin(), onchange: move |_| new_user_admin.set(!new_user_admin()) }
                                    b { "Site administrator" }
                                    span { "grant full site administration privileges" }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let uname = new_user_name().trim().to_owned();
                                                    if uname.is_empty() {
                                                        return;
                                                    }
                                                    let dn = new_user_display().trim().to_owned();
                                                    let em = new_user_email().trim().to_owned();
                                                    let req = CreateUserReq {
                                                        username: uname,
                                                        display_name: dn,
                                                        email: em,
                                                        is_admin: new_user_admin(),
                                                    };
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_user(&client, req).await {
                                                            Ok(r) => {
                                                                new_user_name.set(String::new());
                                                                new_user_display.set(String::new());
                                                                new_user_email.set(String::new());
                                                                new_user_admin.set(false);
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Create user"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "gbox",
                        table {
                            thead { tr { th { "Username" } th { "Name" } th { "Radicle DID" } th { "Role" } th { "" } } }
                            tbody {
                                for u in &ov.users {
                                    {
                                        let uname_del = u.username.clone();
                                        let c_del = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{u.username}" } }
                                                td { "{u.full_name}" }
                                                td { code { "{u.radicle_did.as_deref().map(short_did).unwrap_or_else(|| \"—\".into())}" } }
                                                td { Badge { label: if u.is_admin { "admin".to_owned() } else { "user".to_owned() }, tone: if u.is_admin { StatusTone::Ok } else { StatusTone::None } } }
                                                td {
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c_del.clone();
                                                            let un = uname_del.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_user(&client, &un).await {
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
                                        td { if !r.private && r.radicle_published { "yes" } else { "—" } }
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
                    {
                        let nav_page = try_use_context::<Signal<VecoPage>>();
                        let rad_err_msg = match &current.radicle_node {
                            LoadState::Error(err) => Some(err.message.clone()),
                            _ => None,
                        };
                        let is_loading_rad = matches!(current.radicle_node, LoadState::Loading);
                        let details = current.radicle_node.data().cloned();
                        let rs = details
                            .as_ref()
                            .map(|d| d.status.clone())
                            .unwrap_or_else(|| ov.radicle_status.clone());
                        let sessions = details.as_ref().map(|d| d.sessions.clone()).unwrap_or_default();
                        let seeded_repos = details.as_ref().map(|d| d.repos.clone()).unwrap_or_default();
                        let following = details.as_ref().map(|d| d.following.clone()).unwrap_or_default();
                        let routing = details.as_ref().map(|d| d.routing.clone()).unwrap_or_default();
                        let external_repos: Vec<_> = seeded_repos
                            .iter()
                            .filter(|r| r.kind == "external_seeded")
                            .cloned()
                            .collect();
                        let policy_label = if rs.seeding_policy.is_empty() {
                            "block".to_owned()
                        } else {
                            format!("{} ({})", rs.seeding_policy, if rs.seeding_scope.is_empty() { "followed" } else { &rs.seeding_scope })
                        };
                        let storage_label = match rs.max_storage_bytes {
                            Some(cap) => format!("{} / {}", format_bytes(rs.storage_bytes), format_bytes(cap)),
                            None => format_bytes(rs.storage_bytes),
                        };
                        let rf_low = rad_routing_filter().trim().to_ascii_lowercase();
                        let filtered_routing: Vec<_> = routing
                            .iter()
                            .filter(|e| {
                                rf_low.is_empty()
                                    || e.rid.to_ascii_lowercase().contains(&rf_low)
                                    || e.seeds.iter().any(|s| s.to_ascii_lowercase().contains(&rf_low))
                            })
                            .take(50)
                            .cloned()
                            .collect();
                        let connect_hint = rs
                            .nid
                            .as_deref()
                            .and_then(|nid| rs.external_addresses.first().map(|a| format!("{nid}@{a}")));
                        rsx! {
                            div { class: "inline-actions", style: "justify-content:space-between;margin-bottom:var(--s3)",
                                h2 { class: "settings-title", style: "margin:0", "Radicle Node & Federation" }
                                div { class: "inline-actions", style: "gap:8px",
                                    if is_loading_rad {
                                        Badge { label: "loading…".to_owned(), tone: StatusTone::Warn }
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
                                                        match st.load_radicle_node(&client).await {
                                                            Ok(_) => on_flash.call(Flash::success("Refreshed Radicle node status")),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.write().radicle_node = st.radicle_node;
                                                    });
                                                },
                                                "Refresh"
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
                                                        match st.radicle_announce_inventory(&client).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.write().radicle_node = st.radicle_node;
                                                    });
                                                },
                                                "Announce Inventory"
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(ref emsg) = rad_err_msg {
                                div { class: "alert-banner", style: "margin-bottom:var(--s4);justify-content:space-between",
                                    div { class: "inline-actions", style: "gap:8px",
                                        Icon { name: "warning".to_owned(), size: 15 }
                                        span { "Radicle node error: {emsg}" }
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
                                div { class: "kpi", span { class: "label", "Node Status" } span { class: "val", if rs.node_online || ov.radicle_online { "Online" } else { "Offline" } } }
                                div { class: "kpi", span { class: "label", "Connected Peers" } span { class: "val", "{rs.connected_peers} ({rs.inbound_peers} in / {rs.outbound_peers} out)" } }
                                div { class: "kpi", span { class: "label", "Followed Peers" } span { class: "val", "{rs.followed_peers}" } }
                                div { class: "kpi", span { class: "label", "Seeding Policy" } span { class: "val", "{policy_label}" } }
                                div { class: "kpi", span { class: "label", "Seeded Repos" } span { class: "val", "{rs.seeded_repos} ({rs.external_seeded_repos} ext)" } }
                                div { class: "kpi", span { class: "label", "Routing Table" } span { class: "val", "{rs.routing_entries}" } }
                                div { class: "kpi", span { class: "label", "Storage" } span { class: "val", "{storage_label}" } }
                            }
                            super::radicle_explorer::RadicleViewerSettingsCard {}
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head",
                                    span { "Identity, Transport & External Addresses" }
                                    div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                        Badge { label: format!("relay: {}", if rs.relay.is_empty() { "auto" } else { &rs.relay }), tone: StatusTone::None }
                                        Badge { label: format!("tor: {}", if rs.onion_mode.is_empty() { "drop" } else { &rs.onion_mode }), tone: if rs.onion_mode == "proxy" { StatusTone::Ok } else { StatusTone::None } }
                                        Badge { label: format!("i2p: {}", if rs.i2p_mode.is_empty() { "drop" } else { &rs.i2p_mode }), tone: if rs.i2p_mode == "proxy" { StatusTone::Ok } else { StatusTone::None } }
                                        if let Some(ref p) = rs.proxy {
                                            Badge { label: format!("proxy: {p}"), tone: StatusTone::Ok }
                                        }
                                    }
                                }
                                div { class: "gbox-body stack",
                                    if let Some(ref nid) = rs.nid {
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            span { class: "mute", "Node ID:" }
                                            code { "{nid}" }
                                            CopyButton { text: nid.clone(), title: "Copy NID".to_owned() }
                                            if let Some(ref cs) = connect_hint {
                                                CopyButton { text: cs.clone(), title: format!("Copy {cs}") }
                                            }
                                        }
                                    }
                                    if rs.external_addresses.is_empty() {
                                        div { class: "mute", "No external P2P addresses advertised (outbound-only mode; configure radicle.external_addresses or Tor onion proxy when ready for inbound peering)." }
                                    } else {
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            span { class: "mute", "External:" }
                                            for addr in &rs.external_addresses {
                                                code { "{addr}" }
                                                CopyButton { text: addr.clone(), title: format!("Copy {addr}") }
                                            }
                                        }
                                    }
                                    if !rs.listen_addrs.is_empty() {
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            span { class: "mute", "Bound listen:" }
                                            for la in &rs.listen_addrs {
                                                code { "{la}" }
                                            }
                                        }
                                    }
                                }
                            }
                            crate::web::visuals::RadicleTopologySvg {
                                status: rs.clone(),
                                published_repos: published_rad.iter().map(|r| (*r).clone()).collect(),
                                sessions: sessions.clone(),
                                seeded_repos: seeded_repos.clone(),
                                on_select_rid: nav_page.map(|mut pg| EventHandler::new(move |rid| {
                                    store.write().active_repo = None;
                                    pg.set(VecoPage::RadicleRepo(rid));
                                })),
                            }
                            div { class: "gbox", style: "margin-top:var(--s4);margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Seed External Repository ({external_repos.len()} community repos seeded)" } }
                                div { class: "gbox-body",
                                    div { class: "fields",
                                        label { "Radicle RID" }
                                        input {
                                            placeholder: "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                                            value: "{rad_seed_rid}",
                                            oninput: move |e| rad_seed_rid.set(e.value()),
                                        }
                                        label { "scope" }
                                        select {
                                            value: "{rad_seed_scope}",
                                            onchange: move |e| rad_seed_scope.set(e.value()),
                                            option { value: "followed", "followed" }
                                            option { value: "all", "all" }
                                        }
                                        label { "fetch now" }
                                        input {
                                            r#type: "checkbox",
                                            checked: rad_seed_fetch(),
                                            onchange: move |_| rad_seed_fetch.set(!rad_seed_fetch()),
                                        }
                                    }
                                    div { class: "actions", style: "margin-top:8px",
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm primary",
                                                    onclick: move |_| {
                                                        let rid = rad_seed_rid().trim().to_owned();
                                                        if rid.is_empty() {
                                                            on_flash.call(Flash::error("Radicle RID is required"));
                                                            return;
                                                        }
                                                        let req = RadicleSeedExternalReq {
                                                            rid,
                                                            scope: Some(rad_seed_scope()),
                                                            fetch: rad_seed_fetch(),
                                                        };
                                                        let client = c.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.radicle_seed_external(&client, req).await {
                                                                Ok(r) => {
                                                                    rad_seed_rid.set(String::new());
                                                                    on_flash.call(if r.ok { Flash::success(r.message) } else { Flash::error(r.message) });
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.write().radicle_node = st.radicle_node;
                                                        });
                                                    },
                                                    "Seed Repository"
                                                }
                                            }
                                        }
                                    }
                                }
                                if !external_repos.is_empty() {
                                    if !sessions.is_empty() {
                                        div { class: "gbox-row", style: "justify-content:flex-end;gap:8px",
                                            span { class: "mute", "Fetch peer for row actions:" }
                                            select {
                                                value: "{rad_fetch_peer}",
                                                onchange: move |e| rad_fetch_peer.set(e.value()),
                                                option { value: "", "Any connected peer" }
                                                for s in sessions.iter().filter(|s| s.connected) {
                                                    option { value: "{s.nid}", "{short_did(&s.nid)} ({s.addr})" }
                                                }
                                            }
                                        }
                                    }
                                    table {
                                        thead { tr { th { "RID" } th { "Project & Branch" } th { "Policy / Scope" } th { "Delegates" } th { "Storage" } th { "Actions" } } }
                                        tbody {
                                            for r in external_repos {
                                                {
                                                    let rid_fetch = r.rid.clone();
                                                    let rid_unseed = r.rid.clone();
                                                    let rid_copy = r.rid.clone();
                                                    let c1 = transport.clone();
                                                    let c2 = transport.clone();
                                                    let head_short = r.head.as_deref().map(|h| h.chars().take(7).collect::<String>());
                                                    let rid_nav_a = r.rid.clone();
                                                    let rid_nav_b = r.rid.clone();
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                div { class: "inline-actions", style: "gap:4px",
                                                                    a {
                                                                        class: "row-link",
                                                                        href: "/radicle/{r.rid}",
                                                                        title: "{r.rid}",
                                                                        onclick: move |e| {
                                                                            if let Some(mut pg) = nav_page {
                                                                                e.prevent_default();
                                                                                store.write().active_repo = None;
                                                                                pg.set(VecoPage::RadicleRepo(rid_nav_a.clone()));
                                                                            }
                                                                        },
                                                                        code { "{short_rid(&r.rid)}" }
                                                                    }
                                                                    CopyButton { text: rid_copy, title: format!("Copy {}", r.rid) }
                                                                }
                                                            }
                                                            td {
                                                                div { b { "{r.name.as_deref().unwrap_or(\"—\")}" } }
                                                                if let Some(ref desc) = r.description && !desc.is_empty() {
                                                                    div { class: "mute", style: "font-size:var(--site-font-tiny)", "{desc}" }
                                                                }
                                                                div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                                    "{r.default_branch.as_deref().unwrap_or(\"main\")}"
                                                                    if let Some(ref hs) = head_short { " · {hs}" }
                                                                }
                                                            }
                                                            td { code { "{r.policy}/{r.scope}" } }
                                                            td { "{r.delegates.len()} (q={r.threshold})" }
                                                            td {
                                                                span { "{r.remotes_count} rem · {format_bytes(r.disk_bytes)}" }
                                                                if !r.in_storage {
                                                                    span { style: "margin-left:6px", Badge { label: "not fetched".to_owned(), tone: StatusTone::Warn } }
                                                                }
                                                            }
                                                            td {
                                                                div { class: "inline-actions", style: "gap:6px",
                                                                    a {
                                                                        class: "gbtn sm ghost",
                                                                        href: "/radicle/{r.rid}",
                                                                        onclick: move |e| {
                                                                            if let Some(mut pg) = nav_page {
                                                                                e.prevent_default();
                                                                                store.write().active_repo = None;
                                                                                pg.set(VecoPage::RadicleRepo(rid_nav_b.clone()));
                                                                            }
                                                                        },
                                                                        "Browse"
                                                                    }
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "gbtn sm ghost",
                                                                        onclick: move |_| {
                                                                            let client = c1.clone();
                                                                            let rid = rid_fetch.clone();
                                                                            let from = {
                                                                                let p = rad_fetch_peer().trim().to_owned();
                                                                                (!p.is_empty()).then_some(p)
                                                                            };
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.radicle_fetch_rid(&client, RadicleFetchExternalReq { rid, from }).await {
                                                                                    Ok(res) => on_flash.call(if res.ok { Flash::success(res.message) } else { Flash::error(res.message) }),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.write().radicle_node = st.radicle_node;
                                                                            });
                                                                        },
                                                                        "Fetch"
                                                                    }
                                                                    ConfirmButton {
                                                                        label: "Unseed".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c2.clone();
                                                                            let rid = rid_unseed.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.radicle_unseed_external(&client, &rid).await {
                                                                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.write().radicle_node = st.radicle_node;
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
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Live Peer Sessions ({sessions.len()})" } }
                                div { class: "gbox-body",
                                    div { class: "fields",
                                        label { "Connect Peer" }
                                        input {
                                            placeholder: "<nid>@<host>:8776",
                                            value: "{rad_connect_addr}",
                                            oninput: move |e| rad_connect_addr.set(e.value()),
                                        }
                                        label { "persistent" }
                                        input {
                                            r#type: "checkbox",
                                            checked: rad_connect_persistent(),
                                            onchange: move |_| rad_connect_persistent.set(!rad_connect_persistent()),
                                        }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        let addr = rad_connect_addr().trim().to_owned();
                                                        if addr.is_empty() {
                                                            on_flash.call(Flash::error("Peer address is required"));
                                                            return;
                                                        }
                                                        let persistent = rad_connect_persistent();
                                                        let client = c.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.radicle_connect_peer(&client, RadicleConnectPeerReq { addr, persistent }).await {
                                                                Ok(res) => {
                                                                    rad_connect_addr.set(String::new());
                                                                    on_flash.call(Flash::success(res.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.write().radicle_node = st.radicle_node;
                                                        });
                                                    },
                                                    "Connect"
                                                }
                                            }
                                        }
                                    }
                                }
                                if sessions.is_empty() {
                                    div { class: "gbox-body empty", "No active Radicle peer sessions." }
                                } else {
                                    table {
                                        thead { tr { th { "Node ID" } th { "Address" } th { "Direction" } th { "State" } th { "Since" } th { "" } } }
                                        tbody {
                                            for s in sessions {
                                                {
                                                    let nid_disc = s.nid.clone();
                                                    let nid_copy = s.nid.clone();
                                                    let c = transport.clone();
                                                    let since_lbl = s
                                                        .since_secs
                                                        .map(|ts| {
                                                            rel_time(&halo_core::format::epoch_to_iso(
                                                                ts as i64,
                                                            ))
                                                        })
                                                        .unwrap_or_else(|| "—".to_owned());
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                div { class: "inline-actions", style: "gap:4px",
                                                                    code { title: "{s.nid}", "{short_did(&s.nid)}" }
                                                                    CopyButton { text: nid_copy, title: format!("Copy {}", s.nid) }
                                                                }
                                                            }
                                                            td { code { "{s.addr}" } }
                                                            td { "{s.link}" }
                                                            td { Badge { label: s.state.clone(), tone: if s.connected { StatusTone::Ok } else { StatusTone::None } } }
                                                            td { class: "mute", "{since_lbl}" }
                                                            td {
                                                                if s.connected {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "gbtn sm ghost",
                                                                        onclick: move |_| {
                                                                            let client = c.clone();
                                                                            let nid = nid_disc.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.radicle_disconnect_peer(&client, &nid).await {
                                                                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.write().radicle_node = st.radicle_node;
                                                                            });
                                                                        },
                                                                        "Disconnect"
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
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Followed & Blocked Peers ({following.len()})" } }
                                div { class: "gbox-body",
                                    div { class: "fields",
                                        label { "Peer NID" }
                                        input {
                                            placeholder: "z6Mk...",
                                            value: "{rad_follow_nid}",
                                            oninput: move |e| rad_follow_nid.set(e.value()),
                                        }
                                        label { "alias" }
                                        input {
                                            placeholder: "optional",
                                            value: "{rad_follow_alias}",
                                            oninput: move |e| rad_follow_alias.set(e.value()),
                                        }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        let nid = rad_follow_nid().trim().to_owned();
                                                        if nid.is_empty() {
                                                            on_flash.call(Flash::error("Peer Node ID is required"));
                                                            return;
                                                        }
                                                        let alias = {
                                                            let a = rad_follow_alias().trim().to_owned();
                                                            (!a.is_empty()).then_some(a)
                                                        };
                                                        let client = c.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.radicle_follow_peer(&client, RadicleFollowPeerReq { nid, alias }).await {
                                                                Ok(res) => {
                                                                    rad_follow_nid.set(String::new());
                                                                    rad_follow_alias.set(String::new());
                                                                    on_flash.call(Flash::success(res.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.write().radicle_node = st.radicle_node;
                                                        });
                                                    },
                                                    "Follow"
                                                }
                                            }
                                        }
                                    }
                                }
                                if !following.is_empty() {
                                    table {
                                        thead { tr { th { "Node ID" } th { "Alias" } th { "Policy" } th { "Actions" } } }
                                        tbody {
                                            for f in following {
                                                {
                                                    let nid_unfollow = f.nid.clone();
                                                    let nid_block = f.nid.clone();
                                                    let nid_copy = f.nid.clone();
                                                    let c1 = transport.clone();
                                                    let c2 = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                div { class: "inline-actions", style: "gap:4px",
                                                                    code { title: "{f.nid}", "{short_did(&f.nid)}" }
                                                                    CopyButton { text: nid_copy, title: format!("Copy {}", f.nid) }
                                                                }
                                                            }
                                                            td { "{f.alias.as_deref().unwrap_or(\"—\")}" }
                                                            td { Badge { label: f.policy.clone(), tone: if f.policy == "allow" { StatusTone::Ok } else { StatusTone::Fail } } }
                                                            td {
                                                                div { class: "inline-actions", style: "gap:6px",
                                                                    if f.policy == "allow" {
                                                                        ConfirmButton {
                                                                            label: "Block".to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c2.clone();
                                                                                let nid = nid_block.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.radicle_block_peer(&client, &nid).await {
                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                    store.write().radicle_node = st.radicle_node;
                                                                                });
                                                                            },
                                                                        }
                                                                    }
                                                                    ConfirmButton {
                                                                        label: "Remove".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c1.clone();
                                                                            let nid = nid_unfollow.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.radicle_unfollow_peer(&client, &nid).await {
                                                                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.write().radicle_node = st.radicle_node;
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
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head",
                                    span { "Network Routing Table ({filtered_routing.len()} shown / {rs.routing_entries} total)" }
                                    input {
                                        placeholder: "Filter by RID or NID…",
                                        style: "max-width:240px",
                                        value: "{rad_routing_filter}",
                                        oninput: move |e| rad_routing_filter.set(e.value()),
                                    }
                                }
                                if filtered_routing.is_empty() {
                                    div { class: "gbox-body empty", "No routing entries discovered yet." }
                                } else {
                                    table {
                                        thead { tr { th { "RID" } th { "Seeds" } th { "Local" } th { "" } } }
                                        tbody {
                                            for e in filtered_routing {
                                                {
                                                    let rid_seed = e.rid.clone();
                                                    let c_seed = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { code { title: "{e.rid}", "{short_rid(&e.rid)}" } }
                                                            td { "{e.seed_count}" }
                                                            td { Badge { label: if e.local { "local".to_owned() } else { "remote".to_owned() }, tone: if e.local { StatusTone::Ok } else { StatusTone::None } } }
                                                            td {
                                                                if !e.local {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "gbtn sm ghost",
                                                                        onclick: move |_| {
                                                                            let client = c_seed.clone();
                                                                            let rid = rid_seed.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.radicle_seed_external(&client, RadicleSeedExternalReq { rid, scope: Some("followed".to_owned()), fetch: true }).await {
                                                                                    Ok(res) => on_flash.call(if res.ok { Flash::success(res.message) } else { Flash::error(res.message) }),
                                                                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                                                                }
                                                                                store.write().radicle_node = st.radicle_node;
                                                                            });
                                                                        },
                                                                        "Seed"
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
                            div { class: "gbox", style: "margin-bottom:var(--s4)",
                                div { class: "gbox-head", span { "Configured Seed Nodes ({rs.seeds.len()})" } }
                                if rs.seeds.is_empty() {
                                    div { class: "gbox-body empty", "No Radicle seeds configured." }
                                } else {
                                    for seed in &rs.seeds {
                                        div { class: "gbox-row",
                                            code { "{seed}" }
                                            div { class: "inline-actions", style: "gap:6px",
                                                CopyButton { text: seed.clone(), title: format!("Copy {seed}") }
                                                Badge { label: "seed".to_owned(), tone: StatusTone::Ok }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "gbox",
                                div { class: "gbox-head", span { "Published Local Repositories ({published_rad.len()})" } }
                                if published_rad.is_empty() {
                                    div { class: "gbox-body empty", "No repositories published to Radicle." }
                                } else {
                                    table {
                                        thead { tr { th { "Repository" } th { "RID" } th { "Delegates" } th { "Last Sync" } } }
                                        tbody {
                                            for r in published_rad {
                                                tr {
                                                    td { b { "{r.full_name}" } }
                                                    td {
                                                        if let Some(ref rid) = r.radicle_rid {
                                                            {
                                                                let rid_nav = rid.clone();
                                                                rsx! {
                                                                    div { class: "inline-actions", style: "gap:4px",
                                                                        a {
                                                                            class: "row-link",
                                                                            href: "/radicle/{rid}",
                                                                            title: "{rid}",
                                                                            onclick: move |e| {
                                                                                if let Some(mut pg) = nav_page {
                                                                                    e.prevent_default();
                                                                                    store.write().active_repo = None;
                                                                                    pg.set(VecoPage::RadicleRepo(rid_nav.clone()));
                                                                                }
                                                                            },
                                                                            code { "{short_rid(rid)}" }
                                                                        }
                                                                        CopyButton { text: rid.clone(), title: format!("Copy {rid}") }
                                                                    }
                                                                }
                                                            }
                                                        } else {
                                                            span { "—" }
                                                        }
                                                    }
                                                    td { "{r.radicle_delegates.len()}" }
                                                    td { class: "mute", "{r.radicle_last_sync.as_deref().map(rel_time).unwrap_or_else(|| \"—\".into())}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            crate::web::radicle_explorer::RadicleLiveEventLog {}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_token_pattern_matches_org_folder_subfolder_and_repo() {
        assert!(pattern_matches_target("servworks/*", "servworks/*"));
        assert!(pattern_matches_target("servworks/*", "servworks/desk"));
        assert!(pattern_matches_target(
            "servworks/*",
            "servworks/infra/sub/*"
        ));
        assert!(pattern_matches_target(
            "servworks/infra/*",
            "servworks/infra/sub/repo"
        ));
        assert!(!pattern_matches_target(
            "servworks/infra/*",
            "servworks/desk"
        ));
        assert!(pattern_matches_target("servworks/desk", "servworks/desk"));
        assert!(pattern_matches_target("servworks/desk", "servworks/*"));
        assert!(!pattern_matches_target("servworks/desk", "servworks/halo"));
    }

    #[test]
    fn desk_write_preset_and_scope_catalog() {
        let desk_scopes = default_scopes_for_role("desk");
        assert!(desk_scopes.contains("desk:write"));
        assert!(!desk_scopes.contains("repo:write"));

        let desk_grant = grant_for_role("desk");
        assert!(desk_grant.read && desk_grant.write && !desk_grant.admin);
        assert!(scope_needs_repo_write("desk:write"));
        assert!(!scope_needs_repo_admin("desk:write"));

        assert!(VECO_SCOPED_PAT_SCOPES.contains(&"desk:write"));
        assert!(VECO_PAT_SCOPES.contains(&"desk:write"));
        for invalid in ["release:write", "wiki:write", "repo:admin", "user:read"] {
            assert!(!VECO_SCOPED_PAT_SCOPES.contains(&invalid));
            assert!(!VECO_PAT_SCOPES.contains(&invalid));
        }
    }
}

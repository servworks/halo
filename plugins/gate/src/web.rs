//! Dioxus web plugin for `gate` (Kanidm directory, PQ JWS tokens, revocations, policies & JWKS).

use crate::protocol::{
    AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreateOAuth2Req, CreatePersonReq,
    CreateSaReq, CreateSaTokenReq, IdPerson, OAuth2Client, UpdateGroupReq, UpdatePersonReq,
    UpsertPolicyReq,
};
use crate::state::{GateStore, LoadState};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, SshKeysPanel, StatusDot},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone};

#[derive(Debug, Clone, Copy, Default)]
pub struct GateWebPlugin;

impl HaloWebPlugin for GateWebPlugin {
    fn id(&self) -> &'static str {
        "gate"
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

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        let is_admin = session.is_some_and(|s| s.is_admin);
        if is_admin {
            self.nav_tabs()
        } else {
            vec![("overview".to_owned(), "Apps".to_owned())]
        }
    }

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![("ssh".to_owned(), "SSH Keys".to_owned())]
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let current_user = host
            .session
            .as_ref()
            .and_then(|s| s.identity.user.clone())
            .filter(|u| !u.is_empty());
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            GateView {
                transport: host.transport,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                current_user,
                is_admin,
                on_flash,
            }
        }
    }
}

fn cred_badge(cred: &str) -> (&'static str, StatusTone) {
    match cred {
        "attested_passkey" => ("Attested Passkey", StatusTone::Ok),
        "passkey" => ("Passkey", StatusTone::Ok),
        "mfa" => ("MFA", StatusTone::Warn),
        "password" => ("Password", StatusTone::Warn),
        _ => ("Unenrolled", StatusTone::Fail),
    }
}

fn host_of(url: &str) -> &str {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or(url)
}

fn user_role_for_app(
    me: Option<&IdPerson>,
    cl: &OAuth2Client,
) -> Option<(&'static str, StatusTone)> {
    let p = me?;
    let cname = cl.name.to_ascii_lowercase();
    if p.groups.iter().any(|g| {
        let l = g.to_ascii_lowercase();
        l == format!("{cname}_admin") || l == format!("{cname}_admins") || l == "admin"
    }) {
        return Some(("admin", StatusTone::Ok));
    }
    if p.groups.iter().any(|g| {
        let l = g.to_ascii_lowercase();
        l == format!("{cname}_users") || cl.scope_maps.keys().any(|sg| sg.eq_ignore_ascii_case(g))
    }) {
        return Some(("member", StatusTone::None));
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum GateDetail {
    #[default]
    None,
    Person(String),
    Group(String),
    OAuth2(String),
}

#[component]
pub fn GateView(
    transport: BrowserTransport,
    active_tab: String,
    nav_seq: u64,
    current_user: Option<String>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(GateStore::default);
    let mut loaded = use_signal(|| false);
    let mut last_nav = use_signal(|| nav_seq);
    let mut detail = use_signal(GateDetail::default);
    let mut sys_subtab = use_signal(|| "domain".to_owned());

    // List filters & drawers
    let mut person_q = use_signal(String::new);
    let mut group_cat = use_signal(|| "all".to_owned());
    let mut group_q = use_signal(String::new);
    let mut show_person_drawer = use_signal(|| false);
    let mut show_group_drawer = use_signal(|| false);
    let mut show_oauth_drawer = use_signal(|| false);
    let mut show_sa_drawer = use_signal(|| false);
    let mut show_token_drawer = use_signal(|| false);
    let mut show_policy_drawer = use_signal(|| false);

    // Creation form fields
    let mut p_name = use_signal(String::new);
    let mut p_display = use_signal(String::new);
    let mut p_mail = use_signal(String::new);
    let mut g_name = use_signal(String::new);
    let mut g_desc = use_signal(String::new);
    let mut oa_name = use_signal(String::new);
    let mut oa_disp = use_signal(String::new);
    let mut oa_landing = use_signal(String::new);
    let mut oa_public = use_signal(|| false);
    let mut sa_name = use_signal(String::new);
    let mut sa_disp = use_signal(String::new);
    let mut sa_tok_label = use_signal(String::new);
    let mut sa_tok_rw = use_signal(|| false);
    let mut tok_sub = use_signal(String::new);
    let mut tok_name = use_signal(String::new);
    let mut pol_group = use_signal(String::new);
    let mut pol_desc = use_signal(String::new);
    let mut pol_admin = use_signal(|| false);

    // Detail edit form fields
    let mut edit_disp = use_signal(String::new);
    let mut edit_legal = use_signal(String::new);
    let mut edit_mail = use_signal(String::new);
    let mut add_grp_name = use_signal(String::new);
    let mut add_member_name = use_signal(String::new);
    let mut edit_g_desc = use_signal(String::new);
    let mut edit_g_cred = use_signal(String::new);
    let mut redir_url = use_signal(String::new);
    let mut domain_disp_in = use_signal(String::new);

    if last_nav() != nav_seq {
        last_nav.set(nav_seq);
        detail.set(GateDetail::None);
    }

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();

    if active_tab == "ssh" {
        return rsx! {
            div { class: "id-head",
                div { class: "id-title",
                    Icon { name: "key".to_owned(), size: 20 }
                    span { "SSH Keys" }
                }
            }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    rsx! {
        if let Some(sec) = &current.last_secret {
            div { class: "id-secret-banner",
                div {
                    b { "{sec.label}" }
                    div { class: "inline-actions", style: "gap:8px;margin-top:6px",
                        code { "{sec.secret}" }
                        CopyButton { text: sec.secret.clone(), title: "Copy secret".to_owned() }
                        button {
                            r#type: "button",
                            class: "id-btn",
                            onclick: move |_| store.write().last_secret = None,
                            "Dismiss"
                        }
                    }
                }
            }
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! {
                div { class: "id-box", div { class: "id-empty", "Loading gate directory & PQ authority…" } }
            },
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Ready(snap) => {
                // Detail Workspaces
                if let GateDetail::Person(pname) = detail()
                    && let Some(person) = snap.persons.iter().find(|p| p.name == pname).cloned()
                {
                        let (clabel, ctone) = cred_badge(&person.credential_type);
                        let p_save = person.name.clone();
                        let p_reset = person.name.clone();
                        let p_lock = person.name.clone();
                        let p_del = person.name.clone();
                        let p_addg = person.name.clone();
                        let is_locked = person.locked;
                        return rsx! {
                            div { class: "id-head",
                                div { class: "id-title",
                                    Icon { name: "user".to_owned(), size: 20 }
                                    span { "{person.display_name}" }
                                    Badge { label: clabel, tone: ctone }
                                    if is_locked { Badge { label: "locked", tone: StatusTone::Fail } }
                                }
                                div { class: "id-actions",
                                    button { r#type: "button", class: "id-btn", onclick: move |_| detail.set(GateDetail::None), "← Back" }
                                    if is_admin {
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let nm = p_reset.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.create_reset_token(&client, &nm).await {
                                                                Ok(_) => on_flash.call(Flash::success("24h enrollment link generated")),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    Icon { name: "key".to_owned(), size: 14 }
                                                    span { "Create 24h enroll link" }
                                                }
                                            }
                                        }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let nm = p_lock.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.set_person_lock(&client, &nm, !is_locked).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    if is_locked { "Unlock" } else { "Lock" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head",
                                    span { "Profile" }
                                    span { class: "id-mono mute", "{person.spn} · {person.uuid}" }
                                }
                                div { class: "id-box-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "display name" }
                                            input { value: "{edit_disp}", oninput: move |e| edit_disp.set(e.value()) }
                                            label { "legal name" }
                                            input { value: "{edit_legal}", oninput: move |e| edit_legal.set(e.value()) }
                                            label { "email(s)" }
                                            input { placeholder: "a@b.com, c@d.com", value: "{edit_mail}", oninput: move |e| edit_mail.set(e.value()) }
                                        }
                                        if is_admin {
                                            div { class: "actions",
                                                {
                                                    let c = transport.clone();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            onclick: move |_| {
                                                                let mails: Vec<String> = edit_mail()
                                                                    .split(',')
                                                                    .map(|s| s.trim().to_owned())
                                                                    .filter(|s| !s.is_empty())
                                                                    .collect();
                                                                let req = UpdatePersonReq {
                                                                    display_name: Some(edit_disp().trim().to_owned()).filter(|s| !s.is_empty()),
                                                                    legal_name: Some(edit_legal().trim().to_owned()),
                                                                    mail: mails,
                                                                };
                                                                let client = c.clone();
                                                                let nm = p_save.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.update_person(&client, nm, req).await {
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

                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Groups ({person.groups.len()})" } }
                                div { class: "id-box-body",
                                    div { class: "chips",
                                        for g in &person.groups {
                                            {
                                                let g_rm = g.clone();
                                                let p_rm = person.name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    span { class: "chip",
                                                        "{g}"
                                                        if is_admin {
                                                            button {
                                                                r#type: "button",
                                                                class: "iconbtn",
                                                                title: "Remove from {g}",
                                                                onclick: move |_| {
                                                                    let client = c.clone();
                                                                    let grp = g_rm.clone();
                                                                    let mem = p_rm.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.remove_group_member(&client, &grp, &mem).await {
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
                                    if is_admin {
                                        div { class: "row", style: "margin-top:var(--s3)",
                                            select {
                                                value: "{add_grp_name}",
                                                onchange: move |e| add_grp_name.set(e.value()),
                                                option { value: "", "Add to group…" }
                                                for g in &snap.groups {
                                                    option { value: "{g.name}", "{g.name}" }
                                                }
                                            }
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            let grp = add_grp_name();
                                                            if grp.is_empty() { return; }
                                                            let client = c.clone();
                                                            let mem = p_addg.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.add_group_member(&client, &grp, mem).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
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

                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "SSH Keys ({person.ssh_keys.len()}) · Sessions ({person.sessions.len()})" } }
                                if person.ssh_keys.is_empty() {
                                    div { class: "id-empty", "No SSH keys on this Kanidm person." }
                                } else {
                                    for k in &person.ssh_keys {
                                        div { class: "id-row",
                                            b { "{k.title}" }
                                            code { "{k.fingerprint}" }
                                        }
                                    }
                                }
                            }

                            if is_admin {
                                div { class: "id-box danger",
                                    div { class: "id-box-head", span { "Danger Zone" } }
                                    div { class: "id-row",
                                        span { "Move {person.name} to recycle bin" }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                ConfirmButton {
                                                    label: "Delete person".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c.clone();
                                                        let nm = p_del.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.delete_person(&client, &nm).await {
                                                                Ok(r) => {
                                                                    detail.set(GateDetail::None);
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
                        };
                }

                if let GateDetail::Group(gname) = detail()
                    && let Some(grp) = snap.groups.iter().find(|g| g.name == gname).cloned()
                {
                        let g_add = grp.name.clone();
                        let g_upd = grp.name.clone();
                        let g_del = grp.name.clone();
                        return rsx! {
                            div { class: "id-head",
                                div { class: "id-title",
                                    Icon { name: "users".to_owned(), size: 20 }
                                    span { "{grp.name}" }
                                    if grp.account_policy_enabled {
                                        Badge { label: "account policy", tone: StatusTone::Ok }
                                    }
                                }
                                button { r#type: "button", class: "id-btn", onclick: move |_| detail.set(GateDetail::None), "← Back" }
                            }
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Members ({grp.members.len()})" } }
                                div { class: "id-box-body",
                                    div { class: "chips",
                                        for m in &grp.members {
                                            {
                                                let m_rm = m.clone();
                                                let grp_rm = grp.name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    span { class: "chip",
                                                        "{m}"
                                                        button {
                                                            r#type: "button",
                                                            class: "iconbtn",
                                                            onclick: move |_| {
                                                                let client = c.clone();
                                                                let g = grp_rm.clone();
                                                                let mem = m_rm.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.remove_group_member(&client, &g, &mem).await {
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
                                    div { class: "row", style: "margin-top:var(--s3)",
                                        input { placeholder: "Username or group to add…", value: "{add_member_name}", oninput: move |e| add_member_name.set(e.value()) }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let mem = add_member_name().trim().to_owned();
                                                        if mem.is_empty() { return; }
                                                        let client = c.clone();
                                                        let g = g_add.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.add_group_member(&client, &g, mem).await {
                                                                Ok(r) => {
                                                                    add_member_name.set(String::new());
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
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Settings & Account Policy" } }
                                div { class: "id-box-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "description" }
                                            input { value: "{edit_g_desc}", oninput: move |e| edit_g_desc.set(e.value()) }
                                            label { "minimum credential" }
                                            select { value: "{edit_g_cred}", onchange: move |e| edit_g_cred.set(e.value()),
                                                option { value: "", "Unchanged" }
                                                option { value: "any", "any" }
                                                option { value: "mfa", "mfa" }
                                                option { value: "passkey", "passkey" }
                                                option { value: "attested_passkey", "attested_passkey" }
                                            }
                                        }
                                        div { class: "actions",
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = UpdateGroupReq {
                                                                description: Some(edit_g_desc()),
                                                                credential_type_minimum: Some(edit_g_cred()).filter(|s| !s.is_empty()),
                                                            };
                                                            let client = c.clone();
                                                            let g = g_upd.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.update_group(&client, &g, req).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Save group"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box danger",
                                div { class: "id-box-head", span { "Danger Zone" } }
                                div { class: "id-row",
                                    span { "Delete group {grp.name}" }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            ConfirmButton {
                                                label: "Delete group".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c.clone();
                                                    let g = g_del.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_group(&client, &g).await {
                                                            Ok(r) => {
                                                                detail.set(GateDetail::None);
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
                        };
                }

                if let GateDetail::OAuth2(cname) = detail()
                    && let Some(cl) = snap.oauth2_clients.iter().find(|c| c.name == cname).cloned()
                {
                        let cl_sec = cl.name.clone();
                        let cl_pkce = cl.name.clone();
                        let cl_short = cl.name.clone();
                        let cl_redir = cl.name.clone();
                        let cl_del = cl.name.clone();
                        let cur_pkce = cl.pkce_enabled;
                        let cur_short = cl.prefer_short_username;
                        let disc = format!("{}/oauth2/openid/{}/.well-known/openid-configuration", snap.domain.public_origin.trim_end_matches('/'), cl.name);
                        return rsx! {
                            div { class: "id-head",
                                div { class: "id-title",
                                    Icon { name: "shield".to_owned(), size: 20 }
                                    span { "{cl.display_name}" }
                                    code { "{cl.name}" }
                                }
                                div { class: "id-actions",
                                    button { r#type: "button", class: "id-btn", onclick: move |_| detail.set(GateDetail::None), "← Back" }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "id-btn primary",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let nm = cl_sec.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.reset_oauth2_secret(&client, &nm).await {
                                                            Ok(_) => on_flash.call(Flash::success("Fetched client secret")),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Show / Reset secret"
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Endpoints & Security" } }
                                div { class: "id-box-body",
                                    dl { class: "kv",
                                        dt { "Client ID" } dd { code { "{cl.name}" } }
                                        dt { "Landing URL" } dd { code { "{cl.origin_landing}" } }
                                        dt { "Discovery URL" } dd { code { "{disc}" } }
                                        dt { "PKCE" }
                                        dd {
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let nm = cl_pkce.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.toggle_oauth2_flag(&client, &nm, "pkce", !cur_pkce).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        if cur_pkce { "Enabled (disable)" } else { "Disabled (enable)" }
                                                    }
                                                }
                                            }
                                        }
                                        dt { "Short username" }
                                        dd {
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let nm = cl_short.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.toggle_oauth2_flag(&client, &nm, "short-username", !cur_short).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        if cur_short { "Enabled (disable)" } else { "Disabled (enable)" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Redirect URLs ({cl.redirect_urls.len()})" } }
                                for u in &cl.redirect_urls {
                                    div { class: "id-row", code { "{u}" } }
                                }
                                div { class: "id-box-body",
                                    div { class: "row",
                                        input { placeholder: "https://app.bresilla.com/oauth2/callback", value: "{redir_url}", oninput: move |e| redir_url.set(e.value()) }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let nm = cl_redir.clone();
                                                        let req = AddRedirectUrlReq { url: redir_url().trim().to_owned() };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.add_redirect_url(&client, nm, req).await {
                                                                Ok(r) => {
                                                                    redir_url.set(String::new());
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Add redirect URL"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !cl.scope_maps.is_empty() {
                                div { class: "id-box", style: "margin-bottom:var(--s4)",
                                    div { class: "id-box-head", span { "Scope Maps ({cl.scope_maps.len()})" } }
                                    for (g, sc) in &cl.scope_maps {
                                        div { class: "id-row", b { "{g}" } code { "{sc.join(\", \")}" } }
                                    }
                                }
                            }
                            div { class: "id-box danger",
                                div { class: "id-box-head", span { "Danger Zone" } }
                                div { class: "id-row",
                                    span { "Delete OAuth2 client {cl.name}" }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            ConfirmButton {
                                                label: "Delete client".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c.clone();
                                                    let nm = cl_del.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_oauth2(&client, &nm).await {
                                                            Ok(r) => {
                                                                detail.set(GateDetail::None);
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
                        };
                }

                // Match signed-in user for self card
                let me = current_user.as_deref().and_then(|u| {
                    snap.persons.iter().find(|p| p.name.eq_ignore_ascii_case(u))
                }).or_else(|| snap.persons.first());

                let passkey_people = snap.persons.iter().filter(|p| p.credential_type == "passkey" || p.credential_type == "attested_passkey").count();
                let policy_groups = snap.groups.iter().filter(|g| g.account_policy_enabled).count();

                rsx! {
                    if active_tab == "overview" {
                        if let Some(me_person) = me {
                            {
                                let initial = me_person.display_name.chars().next().or_else(|| me_person.name.chars().next()).unwrap_or('U').to_uppercase().to_string();
                                let (clabel, ctone) = cred_badge(&me_person.credential_type);
                                let me_open = me_person.clone();
                                rsx! {
                                    div { class: "id-self-card",
                                        div { class: "id-self-main",
                                            span { class: "id-avatar", "{initial}" }
                                            div { class: "id-self-meta",
                                                div { class: "id-self-name",
                                                    span { "{me_person.display_name}" }
                                                    Badge { label: clabel, tone: ctone }
                                                    if is_admin {
                                                        Badge { label: "gate_admin", tone: StatusTone::None }
                                                    }
                                                }
                                                div { class: "id-self-sub",
                                                    span { class: "id-mono", "{me_person.spn}" }
                                                    if let Some(m) = me_person.mail.first() { span { "· {m}" } }
                                                    span { "· {me_person.passkey_count} passkeys" }
                                                    span { "· {me_person.sessions.len()} active sessions" }
                                                }
                                            }
                                        }
                                        div { class: "id-actions",
                                            if !snap.domain.public_origin.is_empty() {
                                                a {
                                                    class: "id-btn",
                                                    href: "{snap.domain.public_origin.trim_end_matches('/')}/ui/profile",
                                                    target: "_blank",
                                                    rel: "noreferrer noopener",
                                                    Icon { name: "key".to_owned(), size: 14 }
                                                    span { "Manage passkeys" }
                                                }
                                            }
                                            if is_admin {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        edit_disp.set(me_open.display_name.clone());
                                                        edit_legal.set(me_open.legal_name.clone().unwrap_or_default());
                                                        edit_mail.set(me_open.mail.join(", "));
                                                        detail.set(GateDetail::Person(me_open.name.clone()));
                                                    },
                                                    Icon { name: "user".to_owned(), size: 14 }
                                                    span { "Account details" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if is_admin {
                            div { class: "id-kpis",
                                div { class: "id-kpi", span { class: "id-kpi-label", "People" } span { class: "id-kpi-val", "{snap.persons.len()}" } span { class: "id-kpi-sub", "{passkey_people} with passkeys" } }
                                div { class: "id-kpi", span { class: "id-kpi-label", "Groups" } span { class: "id-kpi-val", "{snap.groups.len()}" } span { class: "id-kpi-sub", "{policy_groups} policy groups" } }
                                div { class: "id-kpi", span { class: "id-kpi-label", "OAuth2 Apps" } span { class: "id-kpi-val", "{snap.oauth2_clients.len()}" } span { class: "id-kpi-sub", "{snap.domain.domain}" } }
                                div { class: "id-kpi", span { class: "id-kpi-label", "Service Accounts" } span { class: "id-kpi-val", "{snap.service_accounts.len()}" } span { class: "id-kpi-sub", "{snap.recycle_bin.len()} in recycle bin" } }
                            }
                        }

                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "overview".to_owned(), size: 20 }
                                span { "Applications" }
                            }
                        }

                        if snap.oauth2_clients.is_empty() {
                            div { class: "id-box", div { class: "id-empty", "No OAuth2 applications registered yet." } }
                        } else {
                            div { class: "id-app-grid",
                                for cl in &snap.oauth2_clients {
                                    {
                                        let abbr: String = cl.display_name.chars().take(2).collect();
                                        let landing = if cl.origin_landing.is_empty() { &cl.origin_url } else { &cl.origin_landing };
                                        let role = user_role_for_app(me, cl);
                                        rsx! {
                                            a {
                                                class: "id-app-card",
                                                href: "{landing}",
                                                target: "_blank",
                                                rel: "noreferrer noopener",
                                                div { class: "id-app-top",
                                                    span { class: "id-app-name",
                                                        span { class: "id-app-ico", "{abbr}" }
                                                        span { "{cl.display_name}" }
                                                    }
                                                    if let Some((rl, rt)) = role {
                                                        Badge { label: rl, tone: rt }
                                                    }
                                                }
                                                div { class: "id-app-host", "{host_of(landing)}" }
                                                div { class: "id-app-foot",
                                                    span { if cl.pkce_enabled { "PKCE" } else { "Legacy OIDC" } }
                                                    Icon { name: "external".to_owned(), size: 16 }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "persons" && is_admin {
                        {
                            let q = person_q().trim().to_lowercase();
                            let shown: Vec<_> = snap.persons.iter().filter(|p| {
                                q.is_empty() || format!("{} {} {} {}", p.name, p.display_name, p.mail.join(" "), p.groups.join(" ")).to_lowercase().contains(&q)
                            }).collect();
                            rsx! {
                                div { class: "id-head",
                                    div { class: "id-title", Icon { name: "user".to_owned(), size: 20 } span { "People ({shown.len()})" } }
                                    div { class: "id-actions",
                                        input { placeholder: "Filter people…", value: "{person_q}", oninput: move |e| person_q.set(e.value()) }
                                        button { r#type: "button", class: "id-btn primary", onclick: move |_| show_person_drawer.set(!show_person_drawer()), Icon { name: "plus".to_owned(), size: 14 } span { "New person" } }
                                    }
                                }
                                if show_person_drawer() {
                                    div { class: "id-box", style: "margin-bottom:var(--s4)",
                                        div { class: "id-box-head", span { "Create Person" } button { r#type: "button", class: "iconbtn", onclick: move |_| show_person_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } } }
                                        div { class: "id-box-body",
                                            div { class: "stack",
                                                div { class: "fields",
                                                    label { "username" } input { placeholder: "alice", value: "{p_name}", oninput: move |e| p_name.set(e.value()) }
                                                    label { "display name" } input { placeholder: "Alice Smith", value: "{p_display}", oninput: move |e| p_display.set(e.value()) }
                                                    label { "email" } input { placeholder: "alice@bresilla.com", value: "{p_mail}", oninput: move |e| p_mail.set(e.value()) }
                                                }
                                                div { class: "actions",
                                                    {
                                                        let c = transport.clone();
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                onclick: move |_| {
                                                                    let req = CreatePersonReq {
                                                                        name: p_name().trim().to_owned(),
                                                                        display_name: p_display().trim().to_owned(),
                                                                        mail: Some(p_mail().trim().to_owned()).filter(|s| !s.is_empty()),
                                                                    };
                                                                    let client = c.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.create_person(&client, req).await {
                                                                            Ok(r) => {
                                                                                p_name.set(String::new());
                                                                                p_display.set(String::new());
                                                                                p_mail.set(String::new());
                                                                                show_person_drawer.set(false);
                                                                                on_flash.call(Flash::success(r.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Create person"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "id-box",
                                    for p in shown {
                                        {
                                            let p_open = p.clone();
                                            let (clabel, ctone) = cred_badge(&p.credential_type);
                                            rsx! {
                                                div { class: "id-row",
                                                    div { class: "id-row-info",
                                                        div { class: "id-row-title",
                                                            b { "{p.display_name}" }
                                                            span { class: "id-mono mute", "@{p.name}" }
                                                            Badge { label: clabel, tone: ctone }
                                                            if p.locked { Badge { label: "locked", tone: StatusTone::Fail } }
                                                        }
                                                        div { class: "id-row-sub",
                                                            span { "{p.mail.join(\", \")}" }
                                                            span { "· {p.groups.len()} groups · {p.passkey_count} passkeys" }
                                                        }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            edit_disp.set(p_open.display_name.clone());
                                                            edit_legal.set(p_open.legal_name.clone().unwrap_or_default());
                                                            edit_mail.set(p_open.mail.join(", "));
                                                            detail.set(GateDetail::Person(p_open.name.clone()));
                                                        },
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

                    if active_tab == "groups" && is_admin {
                        {
                            let q = group_q().trim().to_lowercase();
                            let cat = group_cat();
                            let shown: Vec<_> = snap.groups.iter().filter(|g| {
                                (cat == "all" || GateStore::group_category(&g.name) == cat)
                                    && (q.is_empty() || g.name.to_lowercase().contains(&q) || g.description.to_lowercase().contains(&q))
                            }).collect();
                            rsx! {
                                div { class: "id-head",
                                    div { class: "id-title", Icon { name: "users".to_owned(), size: 20 } span { "Groups ({shown.len()})" } }
                                    div { class: "id-actions",
                                        input { placeholder: "Filter groups…", value: "{group_q}", oninput: move |e| group_q.set(e.value()) }
                                        div { class: "seg",
                                            for (id, lbl) in [("all", "All"), ("site", "Site"), ("custom", "Custom"), ("system", "System")] {
                                                button { r#type: "button", class: if group_cat() == id { "on" } else { "" }, onclick: move |_| group_cat.set(id.to_owned()), "{lbl}" }
                                            }
                                        }
                                        button { r#type: "button", class: "id-btn primary", onclick: move |_| show_group_drawer.set(!show_group_drawer()), Icon { name: "plus".to_owned(), size: 14 } span { "New group" } }
                                    }
                                }
                                if show_group_drawer() {
                                    div { class: "id-box", style: "margin-bottom:var(--s4)",
                                        div { class: "id-box-head", span { "Create Group" } button { r#type: "button", class: "iconbtn", onclick: move |_| show_group_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } } }
                                        div { class: "id-box-body",
                                            div { class: "stack",
                                                div { class: "fields",
                                                    label { "name" } input { placeholder: "dev_team", value: "{g_name}", oninput: move |e| g_name.set(e.value()) }
                                                    label { "description" } input { value: "{g_desc}", oninput: move |e| g_desc.set(e.value()) }
                                                }
                                                div { class: "actions",
                                                    {
                                                        let c = transport.clone();
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                onclick: move |_| {
                                                                    let req = CreateGroupReq { name: g_name().trim().to_owned(), description: g_desc().trim().to_owned() };
                                                                    let client = c.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.create_group(&client, req).await {
                                                                            Ok(r) => {
                                                                                g_name.set(String::new());
                                                                                g_desc.set(String::new());
                                                                                show_group_drawer.set(false);
                                                                                on_flash.call(Flash::success(r.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Create group"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "id-box",
                                    for g in shown {
                                        {
                                            let g_open = g.clone();
                                            rsx! {
                                                div { class: "id-row",
                                                    div { class: "id-row-info",
                                                        div { class: "id-row-title",
                                                            b { "{g.name}" }
                                                            if g.account_policy_enabled { Badge { label: "policy", tone: StatusTone::Ok } }
                                                        }
                                                        div { class: "id-row-sub",
                                                            span { "{g.members.len()} member(s)" }
                                                            if !g.description.is_empty() { span { "· {g.description}" } }
                                                        }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            edit_g_desc.set(g_open.description.clone());
                                                            edit_g_cred.set(g_open.credential_type_minimum.clone().unwrap_or_default());
                                                            detail.set(GateDetail::Group(g_open.name.clone()));
                                                        },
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

                    if active_tab == "oauth2" && is_admin {
                        div { class: "id-head",
                            div { class: "id-title", Icon { name: "shield".to_owned(), size: 20 } span { "OAuth2 Clients ({snap.oauth2_clients.len()})" } }
                            button { r#type: "button", class: "id-btn primary", onclick: move |_| show_oauth_drawer.set(!show_oauth_drawer()), Icon { name: "plus".to_owned(), size: 14 } span { "New OAuth2 client" } }
                        }
                        if show_oauth_drawer() {
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Create OAuth2 Client" } button { r#type: "button", class: "iconbtn", onclick: move |_| show_oauth_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } } }
                                div { class: "id-box-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "client id" } input { placeholder: "myapp", value: "{oa_name}", oninput: move |e| oa_name.set(e.value()) }
                                            label { "display name" } input { placeholder: "My App", value: "{oa_disp}", oninput: move |e| oa_disp.set(e.value()) }
                                            label { "landing url" } input { placeholder: "https://myapp.bresilla.com", value: "{oa_landing}", oninput: move |e| oa_landing.set(e.value()) }
                                        }
                                        label { class: "choice",
                                            input { r#type: "checkbox", checked: oa_public(), onchange: move |_| oa_public.set(!oa_public()) }
                                            b { "Public client (PKCE only, no client secret)" }
                                        }
                                        div { class: "actions",
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = CreateOAuth2Req {
                                                                name: oa_name().trim().to_owned(),
                                                                display_name: oa_disp().trim().to_owned(),
                                                                origin_landing: oa_landing().trim().to_owned(),
                                                                public: oa_public(),
                                                            };
                                                            let client = c.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_oauth2(&client, req).await {
                                                                    Ok(r) => {
                                                                        oa_name.set(String::new());
                                                                        oa_disp.set(String::new());
                                                                        oa_landing.set(String::new());
                                                                        show_oauth_drawer.set(false);
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Create client"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "id-box",
                            for cl in &snap.oauth2_clients {
                                {
                                    let cname = cl.name.clone();
                                    rsx! {
                                        div { class: "id-row",
                                            div { class: "id-row-info",
                                                div { class: "id-row-title",
                                                    b { "{cl.display_name}" }
                                                    code { "{cl.name}" }
                                                    if cl.pkce_enabled { Badge { label: "PKCE", tone: StatusTone::Ok } }
                                                    if cl.prefer_short_username { Badge { label: "short-user", tone: StatusTone::None } }
                                                }
                                                div { class: "id-row-sub", span { "{cl.origin_landing}" } span { "· {cl.redirect_urls.len()} redirects" } }
                                            }
                                            button { r#type: "button", class: "id-btn", onclick: move |_| detail.set(GateDetail::OAuth2(cname.clone())), "Configure" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "service_accounts" && is_admin {
                        div { class: "id-head",
                            div { class: "id-title", Icon { name: "key".to_owned(), size: 20 } span { "Service Accounts ({snap.service_accounts.len()})" } }
                            button { r#type: "button", class: "id-btn primary", onclick: move |_| show_sa_drawer.set(!show_sa_drawer()), Icon { name: "plus".to_owned(), size: 14 } span { "New service account" } }
                        }
                        if show_sa_drawer() {
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head", span { "Create Service Account" } button { r#type: "button", class: "iconbtn", onclick: move |_| show_sa_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } } }
                                div { class: "id-box-body",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "name" } input { placeholder: "ci-bot", value: "{sa_name}", oninput: move |e| sa_name.set(e.value()) }
                                            label { "display name" } input { placeholder: "CI Bot", value: "{sa_disp}", oninput: move |e| sa_disp.set(e.value()) }
                                        }
                                        div { class: "actions",
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let req = CreateSaReq {
                                                                name: sa_name().trim().to_owned(),
                                                                display_name: sa_disp().trim().to_owned(),
                                                                managed_by: None,
                                                            };
                                                            let client = c.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_service_account(&client, req).await {
                                                                    Ok(r) => {
                                                                        sa_name.set(String::new());
                                                                        sa_disp.set(String::new());
                                                                        show_sa_drawer.set(false);
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Create service account"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        for sa in &snap.service_accounts {
                            {
                                let sa_del = sa.name.clone();
                                let sa_tok = sa.name.clone();
                                let c_del = transport.clone();
                                let c_tok = transport.clone();
                                rsx! {
                                    div { class: "id-box", style: "margin-bottom:var(--s4)",
                                        div { class: "id-box-head",
                                            span { b { "{sa.display_name}" } " " code { "{sa.name}" } }
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c_del.clone();
                                                    let nm = sa_del.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_service_account(&client, &nm).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                            }
                                        }
                                        for t in &sa.tokens {
                                            {
                                                let sa_r = sa.name.clone();
                                                let tid = t.id.clone();
                                                let c_r = transport.clone();
                                                rsx! {
                                                    div { class: "id-row",
                                                        div { class: "id-row-info",
                                                            div { class: "id-row-title",
                                                                span { "{t.label}" }
                                                                Badge { label: if t.read_write { "read-write" } else { "read-only" }, tone: if t.read_write { StatusTone::Warn } else { StatusTone::None } }
                                                            }
                                                        }
                                                        ConfirmButton {
                                                            label: "Revoke".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_r.clone();
                                                                let nm = sa_r.clone();
                                                                let id = tid.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.revoke_sa_token(&client, &nm, &id).await {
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
                                        div { class: "id-box-body",
                                            div { class: "row",
                                                input { placeholder: "Token label", value: "{sa_tok_label}", oninput: move |e| sa_tok_label.set(e.value()) }
                                                label { class: "row",
                                                    input { r#type: "checkbox", checked: sa_tok_rw(), onchange: move |_| sa_tok_rw.set(!sa_tok_rw()) }
                                                    "read-write"
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn",
                                                    onclick: move |_| {
                                                        let lbl = sa_tok_label().trim().to_owned();
                                                        if lbl.is_empty() { return; }
                                                        let req = CreateSaTokenReq { label: lbl, read_write: sa_tok_rw() };
                                                        let client = c_tok.clone();
                                                        let nm = sa_tok.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.create_sa_token(&client, &nm, req).await {
                                                                Ok(_) => {
                                                                    sa_tok_label.set(String::new());
                                                                    on_flash.call(Flash::success("API token generated"));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Generate API token"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "system" && is_admin {
                        div { class: "id-head",
                            div { class: "id-title", Icon { name: "settings".to_owned(), size: 20 } span { "System & PQ Authority" } }
                        }
                        nav { class: "tabs", aria_label: "System sections",
                            for (id, lbl) in [("domain", "Domain & JWKS"), ("tokens", "PQ Tokens"), ("revocations", "Revocations"), ("policies", "Policies"), ("recycle", "Recycle Bin")] {
                                button { r#type: "button", class: if sys_subtab() == id { "on" } else { "" }, onclick: move |_| sys_subtab.set(id.to_owned()), "{lbl}" }
                            }
                        }

                        if sys_subtab() == "domain" {
                            div { class: "id-box", style: "margin-bottom:var(--s4)",
                                div { class: "id-box-head",
                                    span { StatusDot { tone: if snap.readyz.status == "ok" { StatusTone::Ok } else { StatusTone::Warn } } "Domain Info" }
                                    span { class: "id-mono mute", "level {snap.domain.level}" }
                                }
                                div { class: "id-box-body",
                                    dl { class: "kv",
                                        dt { "Domain" } dd { code { "{snap.domain.domain}" } }
                                        dt { "Display name" } dd { "{snap.domain.display_name}" }
                                        dt { "Domain UUID" } dd { code { "{snap.domain.uuid}" } }
                                        dt { "Directory URL" } dd { code { "{snap.domain.kanidm_url}" } }
                                    }
                                    div { class: "row", style: "margin-top:var(--s3)",
                                        input { placeholder: "New display name…", value: "{domain_disp_in}", oninput: move |e| domain_disp_in.set(e.value()) }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn",
                                                    onclick: move |_| {
                                                        let d = domain_disp_in().trim().to_owned();
                                                        if d.is_empty() { return; }
                                                        let client = c.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.update_domain_display_name(&client, d).await {
                                                                Ok(r) => {
                                                                    domain_disp_in.set(String::new());
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Update display name"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box",
                                div { class: "id-box-head", span { "Active JWKS Keys ({snap.jwks_keys.len()})" } }
                                for k in &snap.jwks_keys {
                                    div { class: "id-row", code { "{k.kid}" } Badge { label: k.alg.clone(), tone: if k.active { StatusTone::Ok } else { StatusTone::None } } }
                                }
                            }
                        } else if sys_subtab() == "recycle" {
                            div { class: "id-box",
                                div { class: "id-box-head", span { "Recycle Bin ({snap.recycle_bin.len()})" } }
                                if snap.recycle_bin.is_empty() {
                                    div { class: "id-empty", "Recycle bin is empty." }
                                } else {
                                    for obj in &snap.recycle_bin {
                                        {
                                            let nm = obj.name.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                div { class: "id-row",
                                                    div { class: "id-row-info",
                                                        div { class: "id-row-title",
                                                            b { "{obj.name}" }
                                                            for cls in &obj.classes {
                                                                Badge { label: cls.clone(), tone: StatusTone::None }
                                                            }
                                                        }
                                                        div { class: "id-row-sub", span { class: "id-mono", "{obj.uuid}" } }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "id-btn",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let n = nm.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.revive_object(&client, n).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Revive"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else if sys_subtab() == "revocations" {
                            div { class: "id-box",
                                div { class: "id-box-head", span { "Revoked Token JTIs ({snap.revocations.len()})" } }
                                if snap.revocations.is_empty() {
                                    div { class: "id-empty", "No active revocations." }
                                } else {
                                    for r in &snap.revocations {
                                        div { class: "id-row",
                                            code { "{r.jti}" }
                                            span { class: "mute", "{r.sub.as_deref().unwrap_or(\"—\")} · {r.reason.as_deref().unwrap_or(\"revoked\")}" }
                                        }
                                    }
                                }
                            }
                        } else if sys_subtab() == "policies" {
                            div { class: "id-head",
                                span { b { "Group Policies ({snap.policies.len()})" } }
                                button { r#type: "button", class: "id-btn primary", onclick: move |_| show_policy_drawer.set(!show_policy_drawer()), "Upsert policy" }
                            }
                            if show_policy_drawer() {
                                div { class: "id-box", style: "margin-bottom:var(--s4)",
                                    div { class: "id-box-body",
                                        div { class: "stack",
                                            div { class: "fields",
                                                label { "group" } input { value: "{pol_group}", oninput: move |e| pol_group.set(e.value()) }
                                                label { "description" } input { value: "{pol_desc}", oninput: move |e| pol_desc.set(e.value()) }
                                            }
                                            label { class: "choice", input { r#type: "checkbox", checked: pol_admin(), onchange: move |_| pol_admin.set(!pol_admin()) } b { "Admin privileges" } }
                                            div { class: "actions",
                                                {
                                                    let c = transport.clone();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            onclick: move |_| {
                                                                let req = UpsertPolicyReq {
                                                                    group: pol_group().trim().to_owned(),
                                                                    description: pol_desc().trim().to_owned(),
                                                                    admin: pol_admin(),
                                                                    audiences: Vec::new(),
                                                                    claims: serde_json::json!({}),
                                                                };
                                                                let client = c.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.upsert_policy(&client, req).await {
                                                                        Ok(r) => {
                                                                            show_policy_drawer.set(false);
                                                                            on_flash.call(Flash::success(r.message));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "Save policy"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box",
                                for pol in &snap.policies {
                                    {
                                        let g = pol.group.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            div { class: "id-row",
                                                div { class: "id-row-info",
                                                    div { class: "id-row-title",
                                                        b { "{pol.group}" }
                                                        if pol.admin { Badge { label: "admin", tone: StatusTone::Warn } }
                                                    }
                                                    div { class: "id-row-sub", span { "{pol.description}" } }
                                                }
                                                ConfirmButton {
                                                    label: "Delete".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c.clone();
                                                        let grp = g.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.delete_policy(&client, &grp).await {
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
                            if let Some(created) = &current.last_created_token {
                                div { class: "id-secret-banner",
                                    div { b { "Minted PQ token for {created.sub} ({created.alg}) — copy now:" } }
                                    div { class: "row", style: "margin-top:6px",
                                        code { "{created.token}" }
                                        CopyButton { text: created.token.clone(), title: "Copy PQ token".to_owned() }
                                    }
                                }
                            }
                            div { class: "id-head",
                                span { b { "PQ JWS Tokens ({snap.tokens.len()})" } }
                                button { r#type: "button", class: "id-btn primary", onclick: move |_| show_token_drawer.set(!show_token_drawer()), "Mint PQ token" }
                            }
                            if show_token_drawer() {
                                div { class: "id-box", style: "margin-bottom:var(--s4)",
                                    div { class: "id-box-body",
                                        div { class: "stack",
                                            div { class: "fields",
                                                label { "subject" } input { placeholder: "bresilla", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
                                                label { "label" } input { placeholder: "cli-session", value: "{tok_name}", oninput: move |e| tok_name.set(e.value()) }
                                            }
                                            div { class: "actions",
                                                {
                                                    let c = transport.clone();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            onclick: move |_| {
                                                                let req = CreateGateTokenReq {
                                                                    sub: tok_sub().trim().to_owned(),
                                                                    name: Some(tok_name().trim().to_owned()).filter(|s| !s.is_empty()),
                                                                    ttl_seconds: Some(86400 * 30),
                                                                    alg: None,
                                                                    audiences: Vec::new(),
                                                                    claims: serde_json::json!({}),
                                                                };
                                                                let client = c.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.create_token(&client, req).await {
                                                                        Ok(_) => {
                                                                            tok_sub.set(String::new());
                                                                            tok_name.set(String::new());
                                                                            show_token_drawer.set(false);
                                                                            on_flash.call(Flash::success("PQ token minted"));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "Mint token"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "id-box",
                                for t in &snap.tokens {
                                    {
                                        let jti = t.jti.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            div { class: "id-row",
                                                div { class: "id-row-info",
                                                    div { class: "id-row-title",
                                                        b { "{t.sub}" }
                                                        if let Some(n) = &t.name { span { class: "mute", "{n}" } }
                                                        Badge { label: t.alg.clone(), tone: StatusTone::Ok }
                                                        if t.revoked_at.is_some() { Badge { label: "revoked", tone: StatusTone::Fail } }
                                                    }
                                                    div { class: "id-row-sub", code { "{t.jti}" } }
                                                }
                                                if t.revoked_at.is_none() {
                                                    ConfirmButton {
                                                        label: "Revoke".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = jti.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.revoke_token(&client, &id).await {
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
        }
    }
}

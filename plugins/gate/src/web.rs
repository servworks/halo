//! Dioxus web plugin for `gate` (Kanidm directory, PQ JWS tokens, revocations, policies & JWKS).

use crate::protocol::{
    AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, UpsertPolicyReq,
};
use crate::state::{GateStore, LoadState};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, SshKeysPanel, StatusDot},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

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

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![("ssh".to_owned(), "SSH Keys".to_owned())]
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            GateView {
                transport: host.transport,
                active_tab: host.active_tab,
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

#[component]
pub fn GateView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(GateStore::default);
    let mut loaded = use_signal(|| false);
    let mut sys_subtab = use_signal(|| "domain".to_owned());
    let mut show_self_details = use_signal(|| false);
    let mut person_q = use_signal(String::new);
    let mut group_cat = use_signal(|| "all".to_owned());
    let mut group_q = use_signal(String::new);
    let mut show_person_drawer = use_signal(|| false);
    let mut show_group_drawer = use_signal(|| false);
    let mut show_token_drawer = use_signal(|| false);
    let mut show_policy_drawer = use_signal(|| false);
    let mut show_redir_drawer = use_signal(|| false);
    let mut p_name = use_signal(String::new);
    let mut p_display = use_signal(String::new);
    let mut p_mail = use_signal(String::new);
    let mut g_name = use_signal(String::new);
    let mut g_desc = use_signal(String::new);
    let mut tok_sub = use_signal(String::new);
    let mut tok_name = use_signal(String::new);
    let mut pol_group = use_signal(String::new);
    let mut pol_desc = use_signal(String::new);
    let mut pol_admin = use_signal(|| false);
    let mut redir_client = use_signal(String::new);
    let mut redir_url = use_signal(String::new);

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
        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! {
                div { class: "id-box", div { class: "id-empty", "Loading gate directory & PQ authority…" } }
            },
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Ready(snap) => {
                let passkey_people = snap
                    .persons
                    .iter()
                    .filter(|p| p.credential_type == "passkey" || p.credential_type == "attested_passkey")
                    .count();
                let policy_groups = snap.groups.iter().filter(|g| g.account_policy_enabled).count();

                rsx! {
                    if active_tab == "overview" {
                        if let Some(me) = snap.persons.first() {
                            {
                                let initial = me
                                    .display_name
                                    .chars()
                                    .next()
                                    .or_else(|| me.name.chars().next())
                                    .unwrap_or('U')
                                    .to_uppercase()
                                    .to_string();
                                let (clabel, ctone) = cred_badge(&me.credential_type);
                                rsx! {
                                    div { class: "id-self-card",
                                        div { class: "id-self-main",
                                            span { class: "id-avatar", "{initial}" }
                                            div { class: "id-self-meta",
                                                div { class: "id-self-name",
                                                    span { "{me.display_name}" }
                                                    Badge { label: clabel, tone: ctone }
                                                    Badge { label: "gate_admin", tone: StatusTone::None }
                                                }
                                                div { class: "id-self-sub",
                                                    span { class: "id-mono", "{me.spn}" }
                                                    if let Some(m) = me.mail.first() {
                                                        span { "· {m}" }
                                                    }
                                                    span { "· {me.passkey_count} passkeys" }
                                                    span { "· {me.sessions.len()} active sessions" }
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
                                            button {
                                                r#type: "button",
                                                class: "id-btn primary",
                                                onclick: move |_| show_self_details.set(!show_self_details()),
                                                Icon { name: "user".to_owned(), size: 14 }
                                                span { "Account details" }
                                            }
                                        }
                                    }
                                    if show_self_details() {
                                        div { class: "id-box", style: "margin-bottom:var(--s4)",
                                            div { class: "id-box-head",
                                                span { "Account details — {me.display_name}" }
                                                span { class: "id-mono mute", "{me.uuid}" }
                                            }
                                            div { class: "id-row",
                                                div { class: "id-row-info",
                                                    div { class: "id-row-title", b { "Groups ({me.groups.len()})" } }
                                                    div { class: "id-row-sub", span { "{me.groups.join(\", \")}" } }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "id-kpis",
                            div { class: "id-kpi",
                                span { class: "id-kpi-label", "People" }
                                span { class: "id-kpi-val", "{snap.persons.len()}" }
                                span { class: "id-kpi-sub", "{passkey_people} with passkeys" }
                            }
                            div { class: "id-kpi",
                                span { class: "id-kpi-label", "Groups" }
                                span { class: "id-kpi-val", "{snap.groups.len()}" }
                                span { class: "id-kpi-sub", "{policy_groups} policy groups" }
                            }
                            div { class: "id-kpi",
                                span { class: "id-kpi-label", "OAuth2 Apps" }
                                span { class: "id-kpi-val", "{snap.oauth2_clients.len()}" }
                                span { class: "id-kpi-sub", "{snap.domain.domain}" }
                            }
                            div { class: "id-kpi",
                                span { class: "id-kpi-label", "Service Accounts" }
                                span { class: "id-kpi-val", "{snap.service_accounts.len()}" }
                                span { class: "id-kpi-sub", "{snap.recycle_bin.len()} in recycle bin" }
                            }
                        }

                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "overview".to_owned(), size: 20 }
                                span { "Applications" }
                            }
                            div { class: "id-actions",
                                a {
                                    class: "id-btn",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        show_redir_drawer.set(true);
                                    },
                                    Icon { name: "shield".to_owned(), size: 14 }
                                    span { "Configure OAuth2" }
                                }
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
                                                    Badge { label: "admin", tone: StatusTone::Ok }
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

                    if active_tab == "persons" {
                        {
                            let q = person_q().trim().to_lowercase();
                            let shown: Vec<_> = snap
                                .persons
                                .iter()
                                .filter(|p| {
                                    q.is_empty()
                                        || format!("{} {} {} {}", p.name, p.display_name, p.mail.join(" "), p.groups.join(" "))
                                            .to_lowercase()
                                            .contains(&q)
                                })
                                .collect();
                            rsx! {
                                div { class: "id-head",
                                    div { class: "id-title",
                                        Icon { name: "user".to_owned(), size: 20 }
                                        span { "People ({snap.persons.len()})" }
                                    }
                                    div { class: "id-actions",
                                        button {
                                            r#type: "button",
                                            class: "id-btn primary",
                                            onclick: move |_| show_person_drawer.set(!show_person_drawer()),
                                            Icon { name: "plus".to_owned(), size: 14 }
                                            span { "New person" }
                                        }
                                    }
                                }
                                if show_person_drawer() {
                                    div { class: "id-drawer",
                                        div { class: "id-drawer-head",
                                            span { "Create person account" }
                                            button { r#type: "button", class: "id-btn ghost", onclick: move |_| show_person_drawer.set(false), "×" }
                                        }
                                        div { class: "id-form",
                                            div { class: "id-form-grid",
                                                div { class: "id-field",
                                                    label { "Account ID (username)" }
                                                    input { placeholder: "alice", value: "{p_name}", oninput: move |e| p_name.set(e.value()) }
                                                }
                                                div { class: "id-field",
                                                    label { "Display name" }
                                                    input { placeholder: "Alice Example", value: "{p_display}", oninput: move |e| p_display.set(e.value()) }
                                                }
                                                div { class: "id-field span2",
                                                    label { "Email (optional)" }
                                                    input { placeholder: "alice@bresilla.com", value: "{p_mail}", oninput: move |e| p_mail.set(e.value()) }
                                                }
                                            }
                                            div { class: "id-actions",
                                                {
                                                    let c = transport.clone();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            class: "id-btn primary",
                                                            onclick: move |_| {
                                                                let client = c.clone();
                                                                let mail = Some(p_mail()).filter(|s| !s.trim().is_empty());
                                                                let req = CreatePersonReq { name: p_name(), display_name: p_display(), mail };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.create_person(&client, req).await {
                                                                        Ok(res) => {
                                                                            p_name.set(String::new());
                                                                            p_display.set(String::new());
                                                                            p_mail.set(String::new());
                                                                            show_person_drawer.set(false);
                                                                            on_flash.call(Flash::success(res.message));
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
                                div { class: "id-search",
                                    input {
                                        placeholder: "Filter people by username, email, or group…",
                                        value: "{person_q}",
                                        oninput: move |e| person_q.set(e.value()),
                                    }
                                    button { r#type: "button", aria_label: "Search", Icon { name: "search".to_owned(), size: 15 } }
                                }
                                div { class: "id-box",
                                    if shown.is_empty() {
                                        div { class: "id-empty", "No matching people." }
                                    } else {
                                        for person in shown {
                                            {
                                                let init = person
                                                    .display_name
                                                    .chars()
                                                    .next()
                                                    .or_else(|| person.name.chars().next())
                                                    .unwrap_or('?')
                                                    .to_uppercase()
                                                    .to_string();
                                                let (clabel, ctone) = cred_badge(&person.credential_type);
                                                let sub_mail = person.mail.first().map(|s| s.as_str()).unwrap_or(&person.spn);
                                                rsx! {
                                                    div { class: "id-row",
                                                        div { class: "id-row-main",
                                                            span { class: "id-avatar sm", "{init}" }
                                                            div { class: "id-row-info",
                                                                div { class: "id-row-title",
                                                                    b { "{person.display_name}" }
                                                                    span { class: "id-mono mute", "@{person.name}" }
                                                                    Badge { label: clabel, tone: ctone }
                                                                    if person.locked { Badge { label: "Locked", tone: StatusTone::Fail } }
                                                                }
                                                                div { class: "id-row-sub",
                                                                    span { "{sub_mail}" }
                                                                    span { "· {person.groups.len()} groups" }
                                                                    span { "· {person.ssh_keys.len()} SSH keys" }
                                                                    span { "· {person.sessions.len()} sessions" }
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

                    if active_tab == "groups" {
                        {
                            let cat = group_cat();
                            let q = group_q().trim().to_lowercase();
                            let c_all = snap.groups.len();
                            let c_site = snap.groups.iter().filter(|g| GateStore::group_category(&g.name) == "site").count();
                            let c_sys = snap.groups.iter().filter(|g| GateStore::group_category(&g.name) == "system").count();
                            let c_cust = snap.groups.iter().filter(|g| GateStore::group_category(&g.name) == "custom").count();
                            let shown: Vec<_> = snap
                                .groups
                                .iter()
                                .filter(|g| {
                                    (cat == "all" || GateStore::group_category(&g.name) == cat)
                                        && (q.is_empty()
                                            || format!("{} {} {}", g.name, g.description, g.members.join(" "))
                                                .to_lowercase()
                                                .contains(&q))
                                })
                                .collect();
                            rsx! {
                                div { class: "id-grid",
                                    aside { class: "id-side-nav", aria_label: "Group categories",
                                        div { class: "id-side-head", "Categories" }
                                        for (key, label, cnt) in [("all", "All groups", c_all), ("site", "Site access", c_site), ("system", "System policies", c_sys), ("custom", "Custom", c_cust)] {
                                            {
                                                let k = key.to_owned();
                                                let cls = if cat == key { "id-side-link on" } else { "id-side-link" };
                                                rsx! {
                                                    a {
                                                        class: "{cls}",
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            group_cat.set(k.clone());
                                                        },
                                                        span { "{label}" }
                                                        span { class: "id-cnt", "{cnt}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    div {
                                        div { class: "id-head",
                                            div { class: "id-title",
                                                Icon { name: "user".to_owned(), size: 20 }
                                                span { "Groups & Policies" }
                                            }
                                            div { class: "id-actions",
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| show_group_drawer.set(!show_group_drawer()),
                                                    Icon { name: "plus".to_owned(), size: 14 }
                                                    span { "New group" }
                                                }
                                            }
                                        }
                                        if show_group_drawer() {
                                            div { class: "id-drawer",
                                                div { class: "id-drawer-head",
                                                    span { "Create group" }
                                                    button { r#type: "button", class: "id-btn ghost", onclick: move |_| show_group_drawer.set(false), "×" }
                                                }
                                                div { class: "id-form",
                                                    div { class: "id-form-grid",
                                                        div { class: "id-field",
                                                            label { "Group slug" }
                                                            input { placeholder: "labs_users", value: "{g_name}", oninput: move |e| g_name.set(e.value()) }
                                                        }
                                                        div { class: "id-field",
                                                            label { "Description" }
                                                            input { placeholder: "Access to experimental services", value: "{g_desc}", oninput: move |e| g_desc.set(e.value()) }
                                                        }
                                                    }
                                                    div { class: "id-actions",
                                                        {
                                                            let c = transport.clone();
                                                            rsx! {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "id-btn primary",
                                                                    onclick: move |_| {
                                                                        let client = c.clone();
                                                                        let req = CreateGroupReq { name: g_name(), description: g_desc() };
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.create_group(&client, req).await {
                                                                                Ok(res) => {
                                                                                    g_name.set(String::new());
                                                                                    g_desc.set(String::new());
                                                                                    show_group_drawer.set(false);
                                                                                    on_flash.call(Flash::success(res.message));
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
                                        div { class: "id-search",
                                            input {
                                                placeholder: "Filter groups or members…",
                                                value: "{group_q}",
                                                oninput: move |e| group_q.set(e.value()),
                                            }
                                            button { r#type: "button", aria_label: "Search", Icon { name: "search".to_owned(), size: 15 } }
                                        }
                                        div { class: "id-box",
                                            if shown.is_empty() {
                                                div { class: "id-empty", "No matching groups." }
                                            } else {
                                                for g in shown {
                                                    div { class: "id-row",
                                                        div { class: "id-row-info",
                                                            div { class: "id-row-title",
                                                                b { "{g.name}" }
                                                                Badge { label: GateStore::group_category(&g.name), tone: StatusTone::None }
                                                                if let Some(min_c) = &g.credential_type_minimum {
                                                                    Badge { label: format!("min: {min_c}"), tone: StatusTone::Ok }
                                                                }
                                                            }
                                                            div { class: "id-row-sub",
                                                                span { if g.description.is_empty() { "{g.spn}" } else { "{g.description}" } }
                                                                span { "· {g.members.len()} members" }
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

                    if active_tab == "oauth2" {
                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "shield".to_owned(), size: 20 }
                                span { "OAuth2 / OIDC Clients ({snap.oauth2_clients.len()})" }
                            }
                            div { class: "id-actions",
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| show_redir_drawer.set(!show_redir_drawer()),
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { "Add redirect URL" }
                                }
                            }
                        }
                        if show_redir_drawer() {
                            div { class: "id-drawer",
                                div { class: "id-drawer-head",
                                    span { "Add supplemental OAuth2 redirect URL" }
                                    button { r#type: "button", class: "id-btn ghost", onclick: move |_| show_redir_drawer.set(false), "×" }
                                }
                                div { class: "id-form",
                                    div { class: "id-form-grid",
                                        div { class: "id-field",
                                            label { "Client name" }
                                            input { placeholder: "bank", value: "{redir_client}", oninput: move |e| redir_client.set(e.value()) }
                                        }
                                        div { class: "id-field",
                                            label { "Redirect URL" }
                                            input { placeholder: "https://app.bresilla.com/oauth2/callback", value: "{redir_url}", oninput: move |e| redir_url.set(e.value()) }
                                        }
                                    }
                                    div { class: "id-actions",
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let name = redir_client();
                                                        let req = AddRedirectUrlReq { url: redir_url() };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.add_redirect_url(&client, name, req).await {
                                                                Ok(res) => {
                                                                    redir_url.set(String::new());
                                                                    show_redir_drawer.set(false);
                                                                    on_flash.call(Flash::success(res.message));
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
                        }
                        div { class: "id-box",
                            if snap.oauth2_clients.is_empty() {
                                div { class: "id-empty", "No OAuth2 clients registered." }
                            } else {
                                for cl in &snap.oauth2_clients {
                                    div { class: "id-row",
                                        div { class: "id-row-info",
                                            div { class: "id-row-title",
                                                b { "{cl.display_name}" }
                                                span { class: "id-mono mute", "{cl.name}" }
                                                Badge { label: if cl.pkce_enabled { "PKCE" } else { "No PKCE" }, tone: if cl.pkce_enabled { StatusTone::Ok } else { StatusTone::Warn } }
                                                Badge { label: if cl.legacy_crypto { "RS256" } else { "ES256" }, tone: if cl.legacy_crypto { StatusTone::Warn } else { StatusTone::None } }
                                            }
                                            div { class: "id-row-sub",
                                                span { class: "id-mono", "{cl.origin_landing}" }
                                                span { "· {cl.scope_maps.len()} scope maps" }
                                                span { "· {cl.claim_maps.len()} claim maps" }
                                                if !cl.redirect_urls.is_empty() {
                                                    span { "· {cl.redirect_urls.len()} redirects" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "service_accounts" {
                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "bot".to_owned(), size: 20 }
                                span { "Service Accounts ({snap.service_accounts.len()})" }
                            }
                        }
                        div { class: "id-box",
                            if snap.service_accounts.is_empty() {
                                div { class: "id-empty", "No service accounts registered." }
                            } else {
                                for sa in &snap.service_accounts {
                                    div { class: "id-row",
                                        div { class: "id-row-info",
                                            div { class: "id-row-title",
                                                b { "{sa.display_name}" }
                                                span { class: "id-mono mute", "{sa.spn}" }
                                                Badge { label: format!("{} tokens", sa.tokens.len()), tone: StatusTone::None }
                                            }
                                            div { class: "id-row-sub",
                                                if !sa.managed_by.is_empty() {
                                                    span { "managed by {sa.managed_by}" }
                                                }
                                                span { "· {sa.groups.len()} groups" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "system" {
                        {
                            let ssub = sys_subtab();
                            rsx! {
                                div { class: "id-head",
                                    div { class: "id-title",
                                        Icon { name: "settings".to_owned(), size: 20 }
                                        span { "System & PQ Authority" }
                                    }
                                    div { class: "id-actions",
                                        for (key, label) in [
                                            ("domain", "Domain & JWKS"),
                                            ("tokens", "PQ Tokens"),
                                            ("policies", "Policies"),
                                            ("recycle", "Recycle Bin"),
                                        ] {
                                            {
                                                let k = key.to_owned();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: if ssub == key { "id-btn primary" } else { "id-btn" },
                                                        onclick: move |_| sys_subtab.set(k.clone()),
                                                        "{label}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if ssub == "domain" {
                                    div { class: "id-box", style: "margin-bottom:var(--s4)",
                                        div { class: "id-box-head",
                                            span { "Domain Information" }
                                            span { class: "id-mono mute", "{snap.readyz.status}" }
                                        }
                                        table { class: "id-table",
                                            tbody {
                                                tr { td { class: "mute", "Domain" } td { class: "id-mono", "{snap.domain.domain}" } }
                                                tr { td { class: "mute", "Display name" } td { "{snap.domain.display_name}" } }
                                                tr { td { class: "mute", "Level" } td { "{snap.domain.level}" } }
                                                tr { td { class: "mute", "Origin" } td { class: "id-mono", "{snap.domain.public_origin}" } }
                                            }
                                        }
                                    }
                                    div { class: "id-box",
                                        div { class: "id-box-head",
                                            span {
                                                Icon { name: "shield".to_owned(), size: 15 }
                                                "Active ML-DSA-65 PQ JWKS Keys ({snap.jwks_keys.len()})"
                                            }
                                        }
                                        if snap.jwks_keys.is_empty() {
                                            div { class: "id-empty", "No JWKS keys published." }
                                        } else {
                                            table { class: "id-table",
                                                thead { tr { th { "KID" } th { "Alg" } th { "Status" } } }
                                                tbody {
                                                    for k in &snap.jwks_keys {
                                                        tr {
                                                            td { class: "id-mono", "{k.kid}" }
                                                            td { "{k.alg}" }
                                                            td { Badge { label: if k.active { "signing" } else { "verify-only" }, tone: StatusTone::Ok } }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if ssub == "recycle" {
                                    div { class: "id-box",
                                        div { class: "id-box-head", span { "Recycle Bin ({snap.recycle_bin.len()})" } }
                                        if snap.recycle_bin.is_empty() {
                                            div { class: "id-empty", "Recycle bin is empty." }
                                        } else {
                                            table { class: "id-table",
                                                thead { tr { th { "Name" } th { "UUID" } th { "Classes" } } }
                                                tbody {
                                                    for obj in &snap.recycle_bin {
                                                        tr {
                                                            td { b { "{obj.name}" } }
                                                            td { class: "id-mono mute", "{obj.uuid}" }
                                                            td { "{obj.classes.join(\", \")}" }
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

                    if active_tab == "tokens" || (active_tab == "system" && sys_subtab() == "tokens") {
                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "key".to_owned(), size: 20 }
                                span { "PQ JWS Tokens ({snap.tokens.len()})" }
                            }
                            div { class: "id-actions",
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| show_token_drawer.set(!show_token_drawer()),
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { "Mint ML-DSA-65 token" }
                                }
                                {
                                    let c = transport.clone();
                                    rsx! {
                                        ConfirmButton {
                                            label: "Revoke All My Tokens".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.revoke_all_my_tokens(&client).await {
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
                        if let Some(created) = &current.last_created_token {
                            div { class: "id-secret-banner",
                                div {
                                    StatusDot { tone: StatusTone::Ok }
                                    " "
                                    b { "Issued ML-DSA-65 token for {created.sub}" }
                                    " (shown once):"
                                }
                                div { class: "id-secret-line", code { "{created.token}" } }
                            }
                        }
                        if show_token_drawer() {
                            div { class: "id-drawer",
                                div { class: "id-drawer-head",
                                    span { "Mint PQ JWS token" }
                                    button { r#type: "button", class: "id-btn ghost", onclick: move |_| show_token_drawer.set(false), "×" }
                                }
                                div { class: "id-form",
                                    div { class: "id-form-grid",
                                        div { class: "id-field",
                                            label { "Subject" }
                                            input { placeholder: "alice", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
                                        }
                                        div { class: "id-field",
                                            label { "Label" }
                                            input { placeholder: "cli-session", value: "{tok_name}", oninput: move |e| tok_name.set(e.value()) }
                                        }
                                    }
                                    div { class: "id-actions",
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let req = CreateGateTokenReq {
                                                            sub: tok_sub(),
                                                            name: Some(tok_name()).filter(|s| !s.is_empty()),
                                                            ttl_seconds: Some(86400),
                                                            alg: Some("ML-DSA-65".to_owned()),
                                                            audiences: Vec::new(),
                                                            claims: serde_json::json!({}),
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.create_token(&client, req).await {
                                                                Ok(_) => {
                                                                    show_token_drawer.set(false);
                                                                    on_flash.call(Flash::success("PQ JWS token minted"));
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
                        div { class: "id-box",
                            if snap.tokens.is_empty() {
                                div { class: "id-empty", "No issued PQ tokens." }
                            } else {
                                table { class: "id-table",
                                    thead { tr { th { "JTI" } th { "Subject" } th { "Alg" } th { "Status" } th { "" } } }
                                    tbody {
                                        for t in &snap.tokens {
                                            {
                                                let jti = t.jti.clone();
                                                let c = transport.clone();
                                                let revoked = t.revoked_at.is_some();
                                                rsx! {
                                                    tr {
                                                        td { class: "id-mono", "{t.jti}" }
                                                        td { b { "{t.sub}" } }
                                                        td { "{t.alg}" }
                                                        td { Badge { label: if revoked { "revoked" } else { "active" }, tone: if revoked { StatusTone::Fail } else { StatusTone::Ok } } }
                                                        td { style: "text-align:right",
                                                            if !revoked {
                                                                ConfirmButton {
                                                                    label: "Revoke".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c.clone();
                                                                        let id = jti.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.revoke_token(&client, &id).await {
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

                    if active_tab == "policies" || (active_tab == "system" && sys_subtab() == "policies") {
                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "shield".to_owned(), size: 20 }
                                span { "Group Claim Policies ({snap.policies.len()})" }
                            }
                            div { class: "id-actions",
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| show_policy_drawer.set(!show_policy_drawer()),
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { "Add policy" }
                                }
                            }
                        }
                        if show_policy_drawer() {
                            div { class: "id-drawer",
                                div { class: "id-drawer-head",
                                    span { "Upsert group → Servworks claims policy" }
                                    button { r#type: "button", class: "id-btn ghost", onclick: move |_| show_policy_drawer.set(false), "×" }
                                }
                                div { class: "id-form",
                                    div { class: "id-form-grid",
                                        div { class: "id-field",
                                            label { "Group" }
                                            input { placeholder: "bank_admins", value: "{pol_group}", oninput: move |e| pol_group.set(e.value()) }
                                        }
                                        div { class: "id-field",
                                            label { "Description" }
                                            input { placeholder: "Admin access for binary caches", value: "{pol_desc}", oninput: move |e| pol_desc.set(e.value()) }
                                        }
                                    }
                                    label { style: "display:inline-flex;align-items:center;gap:6px;font-size:var(--site-font-small)",
                                        input { r#type: "checkbox", checked: pol_admin(), onchange: move |_| pol_admin.set(!pol_admin()) }
                                        "Grant admin claim"
                                    }
                                    div { class: "id-actions",
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "id-btn primary",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let req = UpsertPolicyReq {
                                                            group: pol_group(),
                                                            description: pol_desc(),
                                                            admin: pol_admin(),
                                                            audiences: Vec::new(),
                                                            claims: serde_json::json!({}),
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.upsert_policy(&client, req).await {
                                                                Ok(res) => {
                                                                    show_policy_drawer.set(false);
                                                                    on_flash.call(Flash::success(res.message));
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
                        div { class: "id-box",
                            if snap.policies.is_empty() {
                                div { class: "id-empty", "No group policies configured." }
                            } else {
                                table { class: "id-table",
                                    thead { tr { th { "Group" } th { "Description" } th { "Role" } th { "" } } }
                                    tbody {
                                        for pol in &snap.policies {
                                            {
                                                let grp = pol.group.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td { b { "{pol.group}" } }
                                                        td { "{pol.description}" }
                                                        td { Badge { label: if pol.admin { "admin" } else { "scoped" }, tone: if pol.admin { StatusTone::Warn } else { StatusTone::Ok } } }
                                                        td { style: "text-align:right",
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c.clone();
                                                                    let g = grp.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_policy(&client, &g).await {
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
        }
    }
}

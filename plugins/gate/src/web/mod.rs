//! Dioxus web plugin for `gate` (Kanidm directory, PQ JWS tokens, revocations, policies & JWKS).

mod directory;
mod system;

use crate::protocol::{AddGateSshKeyReq, GateSnapshot, GateSshKeyItem, IdPerson, OAuth2Client};
use crate::state::{GateStore, LoadState};
use dioxus::prelude::*;
use halo_core::{PaletteItem, PaletteKind};
use halo_plugin::{
    kit::{
        Badge, ConfirmButton, CopyButton, EmptyState, Icon, RelativeTime, ShortcutHint,
        SkeletonRows, SkeletonTiles, StatusDot, set_palette_items, set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone};

pub(crate) const SERVWORKS_AUDIENCES: [&str; 6] = ["gate", "bank", "cast", "silo", "veco", "warp"];
const SSH_CLAIMS_PLACEHOLDER: &str = r#"{"bank": {"caches": {"*": {"read": true}}}}"#;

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

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab
            .strip_prefix("new:")
            .unwrap_or(tab)
            .split(':')
            .next()
            .unwrap_or(tab)
        {
            "person" => "persons",
            "group" => "groups",
            "token" => "system",
            section => section,
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        let is_admin = session.is_some_and(|s| s.is_admin);
        if is_admin {
            self.nav_tabs()
        } else {
            vec![
                ("overview".to_owned(), "Apps".to_owned()),
                ("inspector".to_owned(), "Token Inspector".to_owned()),
            ]
        }
    }

    fn create_tabs(&self) -> Vec<(String, String, String)> {
        vec![
            (
                "new:person".to_owned(),
                "New person".to_owned(),
                "user".to_owned(),
            ),
            (
                "new:group".to_owned(),
                "New group".to_owned(),
                "users".to_owned(),
            ),
            (
                "new:oauth2".to_owned(),
                "New OAuth2 client".to_owned(),
                "shield".to_owned(),
            ),
            (
                "new:token".to_owned(),
                "Mint PQ token".to_owned(),
                "key".to_owned(),
            ),
        ]
    }

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![
            ("ssh".to_owned(), "SSH Keys".to_owned()),
            ("inspector".to_owned(), "Token Inspector".to_owned()),
        ]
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

pub(crate) fn cred_badge(cred: &str) -> (&'static str, StatusTone) {
    match cred {
        "attested_passkey" => ("Attested Passkey", StatusTone::Ok),
        "passkey" => ("Passkey", StatusTone::Ok),
        "mfa" => ("MFA", StatusTone::Warn),
        "password" => ("Password", StatusTone::Warn),
        _ => ("Unenrolled", StatusTone::Fail),
    }
}

pub(crate) fn readyz_tone(status: &str) -> StatusTone {
    let s = status.trim().to_ascii_lowercase();
    if s == "ready" || s == "ok" {
        StatusTone::Ok
    } else if s.is_empty() || s == "degraded" {
        StatusTone::Warn
    } else {
        StatusTone::Fail
    }
}

pub(crate) fn host_of(url: &str) -> &str {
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
pub(crate) enum GateDetail {
    #[default]
    None,
    Person(String),
    Group(String),
    OAuth2(String),
}

fn parse_nav_target(
    raw_tab: &str,
    is_admin: bool,
) -> (String, Option<String>, GateDetail, Option<String>) {
    if let Some(sub) = raw_tab.strip_prefix("system:") {
        return (
            if is_admin { "system" } else { "inspector" }.to_owned(),
            Some(sub.to_owned()),
            GateDetail::None,
            None,
        );
    }
    if let Some(kind) = raw_tab.strip_prefix("new:") {
        if !is_admin {
            return ("overview".to_owned(), None, GateDetail::None, None);
        }
        return match kind {
            "person" => (
                "persons".to_owned(),
                None,
                GateDetail::None,
                Some("person".to_owned()),
            ),
            "group" => (
                "groups".to_owned(),
                None,
                GateDetail::None,
                Some("group".to_owned()),
            ),
            "oauth2" => (
                "oauth2".to_owned(),
                None,
                GateDetail::None,
                Some("oauth2".to_owned()),
            ),
            "token" => (
                "system".to_owned(),
                Some("tokens".to_owned()),
                GateDetail::None,
                Some("token".to_owned()),
            ),
            _ => ("overview".to_owned(), None, GateDetail::None, None),
        };
    }
    if let Some(pname) = raw_tab.strip_prefix("person:") {
        return (
            "persons".to_owned(),
            None,
            GateDetail::Person(pname.to_owned()),
            None,
        );
    }
    if let Some(gname) = raw_tab.strip_prefix("group:") {
        return (
            "groups".to_owned(),
            None,
            GateDetail::Group(gname.to_owned()),
            None,
        );
    }
    if let Some(cname) = raw_tab.strip_prefix("oauth2:") {
        return (
            "oauth2".to_owned(),
            None,
            GateDetail::OAuth2(cname.to_owned()),
            None,
        );
    }
    (raw_tab.to_owned(), None, GateDetail::None, None)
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
    let mut last_nav = use_signal(|| u64::MAX);
    let mut last_raw_tab = use_signal(String::new);

    let mut effective_tab = use_signal(|| "overview".to_owned());
    let mut detail = use_signal(GateDetail::default);
    let mut sys_subtab = use_signal(|| "domain".to_owned());
    let mut open_drawer = use_signal(|| Option::<String>::None);
    let inspect_seed = use_signal(String::new);

    if last_nav() != nav_seq || last_raw_tab() != active_tab {
        last_nav.set(nav_seq);
        last_raw_tab.set(active_tab.clone());
        let (tab, sub, det, drw) = parse_nav_target(&active_tab, is_admin);
        effective_tab.set(tab);
        if let Some(s) = sub {
            sys_subtab.set(s);
        }
        detail.set(det);
        open_drawer.set(drw);
    }

    // Register plugin keyboard shortcut hints once.
    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "Ctrl+K".to_owned(),
                label: "Jump to person, group, OAuth2 client, or tab".to_owned(),
            },
            ShortcutHint {
                keys: "/".to_owned(),
                label: "Search command palette".to_owned(),
            },
        ]);
    });

    // Initial snapshot load.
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

    // Publish dynamic Ctrl+K palette entities whenever the snapshot refreshes.
    use_effect(move || {
        let st = store.read();
        let Some(snap) = st.snapshot.data() else {
            return;
        };
        let mut items =
            Vec::with_capacity(snap.persons.len() + snap.groups.len() + snap.oauth2_clients.len());
        for p in &snap.persons {
            items.push(PaletteItem {
                id: format!("person:{}", p.name),
                label: format!("{} (@{})", p.display_name, p.name),
                description: format!("Person · {}", p.credential_type),
                icon: "user".to_owned(),
                kind: PaletteKind::Entity,
                target: format!("tab:person:{}", p.name),
                is_current: false,
            });
        }
        for g in &snap.groups {
            items.push(PaletteItem {
                id: format!("group:{}", g.name),
                label: g.name.clone(),
                description: format!("Group · {} member(s)", g.members.len()),
                icon: "users".to_owned(),
                kind: PaletteKind::Entity,
                target: format!("tab:group:{}", g.name),
                is_current: false,
            });
        }
        for cl in &snap.oauth2_clients {
            items.push(PaletteItem {
                id: format!("oauth2:{}", cl.name),
                label: format!("{} ({})", cl.display_name, cl.name),
                description: format!("OAuth2 · {}", host_of(&cl.origin_landing)),
                icon: "shield".to_owned(),
                kind: PaletteKind::Entity,
                target: format!("tab:oauth2:{}", cl.name),
                is_current: false,
            });
        }
        set_palette_items(items);
    });

    let current = store.read().clone();
    let tab_now = effective_tab();

    if tab_now == "ssh" {
        return rsx! {
            GateSshKeysPanel {
                transport: transport.clone(),
                is_admin,
                on_flash,
            }
        };
    }

    rsx! {
        if let Some(sec) = &current.last_secret {
            div { class: "id-secret-banner",
                div {
                    b { "{sec.label}" }
                    div { class: "id-secret-line", style: "margin-top:6px",
                        code { "{sec.secret}" }
                        div { class: "id-actions",
                            CopyButton { text: sec.secret.clone(), title: "Copy secret".to_owned() }
                            if sec.secret.starts_with("http://") || sec.secret.starts_with("https://") {
                                a {
                                    class: "id-btn primary",
                                    href: "{sec.secret}",
                                    target: "_blank",
                                    rel: "noreferrer noopener",
                                    Icon { name: "external".to_owned(), size: 13 }
                                    span { "Open link" }
                                }
                            }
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
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! {
                SkeletonTiles { count: 4 }
                div { style: "margin-top:var(--s4)", SkeletonRows { count: 6 } }
            },
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Ready(snap) => {
                // Detail Workspaces
                if let GateDetail::Person(pname) = detail()
                    && let Some(person) = snap.persons.iter().find(|p| p.name == pname).cloned()
                {
                    return rsx! {
                        directory::PersonDetailView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            person,
                            is_admin,
                            on_back: move |_| detail.set(GateDetail::None),
                            on_flash,
                        }
                    };
                }
                if let GateDetail::Group(gname) = detail()
                    && let Some(group) = snap.groups.iter().find(|g| g.name == gname).cloned()
                {
                    return rsx! {
                        directory::GroupDetailView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            group,
                            on_back: move |_| detail.set(GateDetail::None),
                            on_flash,
                        }
                    };
                }
                if let GateDetail::OAuth2(cname) = detail()
                    && let Some(client) = snap.oauth2_clients.iter().find(|c| c.name == cname).cloned()
                {
                    return rsx! {
                        directory::OAuth2DetailView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            client,
                            on_back: move |_| detail.set(GateDetail::None),
                            on_flash,
                        }
                    };
                }

                rsx! {
                    if tab_now == "overview" {
                        OverviewHub {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            current_user: current_user.clone(),
                            is_admin,
                            on_open_person: move |name: String| detail.set(GateDetail::Person(name)),
                            on_open_inspector: move |_| {
                                if is_admin {
                                    effective_tab.set("system".to_owned());
                                    sys_subtab.set("inspector".to_owned());
                                } else {
                                    effective_tab.set("inspector".to_owned());
                                }
                            },
                            on_flash,
                        }
                    } else if tab_now == "inspector" {
                        div { class: "id-head",
                            div { class: "id-title",
                                Icon { name: "search".to_owned(), size: 20 }
                                span { "PQ JWS Token Inspector & Exchange" }
                            }
                        }
                        system::TokenInspectorPanel {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            seed: inspect_seed,
                            on_flash,
                        }
                    } else if tab_now == "persons" && is_admin {
                        directory::PersonsListView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            initial_open_drawer: open_drawer() == Some("person".to_owned()),
                            on_select: move |name: String| detail.set(GateDetail::Person(name)),
                            on_flash,
                        }
                    } else if tab_now == "groups" && is_admin {
                        directory::GroupsListView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            initial_open_drawer: open_drawer() == Some("group".to_owned()),
                            on_select: move |name: String| detail.set(GateDetail::Group(name)),
                            on_flash,
                        }
                    } else if tab_now == "oauth2" && is_admin {
                        directory::OAuth2ListView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            initial_open_drawer: open_drawer() == Some("oauth2".to_owned()),
                            on_select: move |name: String| detail.set(GateDetail::OAuth2(name)),
                            on_flash,
                        }
                    } else if tab_now == "service_accounts" && is_admin {
                        directory::ServiceAccountsView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            on_flash,
                        }
                    } else if tab_now == "system" && is_admin {
                        system::SystemView {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            sys_subtab,
                            open_drawer,
                            inspect_seed,
                            on_flash,
                        }
                    } else {
                        OverviewHub {
                            transport: transport.clone(),
                            store,
                            snap: snap.clone(),
                            current_user: current_user.clone(),
                            is_admin,
                            on_open_person: move |name: String| detail.set(GateDetail::Person(name)),
                            on_open_inspector: move |_| effective_tab.set("inspector".to_owned()),
                            on_flash,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn OverviewHub(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    current_user: Option<String>,
    is_admin: bool,
    on_open_person: EventHandler<String>,
    on_open_inspector: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let me = current_user.as_deref().and_then(|u| {
        snap.persons
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(u) || p.spn.eq_ignore_ascii_case(u))
    });

    let origin = if snap.domain.public_origin.is_empty() {
        "https://gate.bresilla.com".to_owned()
    } else {
        snap.domain.public_origin.trim_end_matches('/').to_owned()
    };

    let uname = current_user
        .as_deref()
        .or_else(|| me.map(|p| p.name.as_str()))
        .unwrap_or("");
    let my_active_tokens: Vec<_> = snap
        .tokens
        .iter()
        .filter(|t| !uname.is_empty() && t.sub.eq_ignore_ascii_case(uname) && !t.is_revoked())
        .cloned()
        .collect();

    let passkey_people = snap
        .persons
        .iter()
        .filter(|p| p.credential_type == "passkey" || p.credential_type == "attested_passkey")
        .count();
    let policy_groups = snap
        .groups
        .iter()
        .filter(|g| g.account_policy_enabled)
        .count();
    let active_tokens_total = snap.tokens.iter().filter(|t| !t.is_revoked()).count();

    let cli_web = format!("gate login prod {origin} --web");
    let cli_ssh = format!("gate login prod {origin} --ssh");
    let cli_whoami = "gate whoami".to_owned();

    rsx! {
        if let Some(me_person) = me {
            {
                let initial = me_person
                    .display_name
                    .chars()
                    .next()
                    .or_else(|| me_person.name.chars().next())
                    .unwrap_or('U')
                    .to_uppercase()
                    .to_string();
                let (clabel, ctone) = cred_badge(&me_person.credential_type);
                let me_name = me_person.name.clone();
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
                                    if me_person.passkey_count == 1 {
                                        span { "· 1 passkey" }
                                    } else {
                                        span { "· {me_person.passkey_count} passkeys" }
                                    }
                                    span { "· {me_person.sessions.len()} sessions" }
                                    span { "· {my_active_tokens.len()} active PQ tokens" }
                                }
                            }
                        }
                        div { class: "id-actions",
                            a {
                                class: "id-btn",
                                href: "/auth/profile",
                                Icon { name: "key".to_owned(), size: 14 }
                                span { "Manage sign-in" }
                            }
                            button {
                                r#type: "button",
                                class: "id-btn",
                                onclick: move |_| on_open_inspector.call(()),
                                Icon { name: "search".to_owned(), size: 14 }
                                span { "Token Inspector" }
                            }
                            if is_admin {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| on_open_person.call(me_name.clone()),
                                    Icon { name: "user".to_owned(), size: 14 }
                                    span { "Account details" }
                                }
                            }
                        }
                    }
                }
            }
        } else if let Some(user) = current_user.as_deref() {
            div { class: "id-self-card",
                span { class: "id-self-name", "{user}" }
                a { class: "id-btn", href: "/auth/profile",
                    Icon { name: "key".to_owned(), size: 14 }
                    span { "Manage sign-in" }
                }
            }
        }

        // Self-service CLI login & active PQ tokens hub for all signed-in users
        div { class: "id-grid-2", style: "margin-bottom:var(--s4)",
            div { class: "id-box", style: "margin-bottom:0",
                div { class: "id-box-head",
                    span { Icon { name: "code".to_owned(), size: 15 } "CLI Quick Login" }
                    span { class: "id-mono mute", "{host_of(&origin)}" }
                }
                div { class: "id-box-body",
                    for (lbl, cmd) in [("Web passkey login", cli_web), ("SSH key login", cli_ssh), ("Verify identity", cli_whoami)] {
                        div { class: "id-cli-item",
                            span { class: "id-cli-label", "{lbl}" }
                            div { class: "id-secret-line",
                                code { "{cmd}" }
                                CopyButton { text: cmd, title: format!("Copy {lbl}") }
                            }
                        }
                    }
                }
            }

            div { class: "id-box", style: "margin-bottom:0",
                div { class: "id-box-head",
                    span { Icon { name: "key".to_owned(), size: 15 } "My Active PQ Tokens ({my_active_tokens.len()})" }
                    if !my_active_tokens.is_empty() && !uname.eq_ignore_ascii_case("halo-ui") {
                        {
                            let c = transport.clone();
                            rsx! {
                                ConfirmButton {
                                    label: "Revoke all my tokens".to_owned(),
                                    on_confirm: move |_| {
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.revoke_all_my_tokens(&client).await {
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
                if my_active_tokens.is_empty() {
                    EmptyState {
                        icon: "key".to_owned(),
                        title: "No active PQ tokens".to_owned(),
                        hint: "Run `gate login` from your terminal to mint a session token.".to_owned(),
                    }
                } else {
                    for t in my_active_tokens {
                        {
                            let jti = t.jti.clone();
                            let c = transport.clone();
                            let is_protected = t.sub.eq_ignore_ascii_case("halo-ui");
                            rsx! {
                                div { class: "id-row",
                                    div { class: "id-row-info",
                                        div { class: "id-row-title",
                                            b { "{t.name.as_deref().unwrap_or(\"session-token\")}" }
                                            Badge { label: t.alg.clone(), tone: StatusTone::Ok }
                                            for a in &t.audiences {
                                                span { class: "id-chip", "{a}" }
                                            }
                                        }
                                        div { class: "id-row-sub",
                                            code { "{t.jti}" }
                                            CopyButton { text: t.jti.clone(), title: "Copy JTI".to_owned() }
                                            span { "· expires " RelativeTime { ts: Some(t.expires_at) } }
                                        }
                                    }
                                    if is_protected {
                                        Badge { label: "protected", tone: StatusTone::Warn }
                                    } else {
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

        if is_admin {
            div { class: "id-kpis",
                div { class: "id-kpi", span { class: "id-kpi-label", "People" } span { class: "id-kpi-val", "{snap.persons.len()}" } span { class: "id-kpi-sub", "{passkey_people} with passkeys" } }
                div { class: "id-kpi", span { class: "id-kpi-label", "Groups" } span { class: "id-kpi-val", "{snap.groups.len()}" } span { class: "id-kpi-sub", "{policy_groups} policy groups" } }
                div { class: "id-kpi", span { class: "id-kpi-label", "OAuth2 Apps" } span { class: "id-kpi-val", "{snap.oauth2_clients.len()}" } span { class: "id-kpi-sub", "{snap.domain.domain}" } }
                div { class: "id-kpi", span { class: "id-kpi-label", "PQ Tokens" } span { class: "id-kpi-val", "{active_tokens_total}" } span { class: "id-kpi-sub", "{snap.revocations.len()} revoked" } }
                div { class: "id-kpi",
                    span { class: "id-kpi-label", "Gate Health" }
                    span { class: "id-kpi-val",
                        StatusDot { tone: readyz_tone(&snap.readyz.status) }
                        "{snap.readyz.status}"
                    }
                    span { class: "id-kpi-sub",
                        if !snap.readyz.version.is_empty() { "v{snap.readyz.version}" } else { "{snap.service_accounts.len()} service accounts" }
                    }
                }
            }
        }

        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "overview".to_owned(), size: 20 }
                span { "Applications" }
            }
        }

        if snap.oauth2_clients.is_empty() {
            div { class: "id-box",
                EmptyState {
                    icon: "shield".to_owned(),
                    title: "No OAuth2 applications available".to_owned(),
                    hint: "Applications assigned to your groups appear here.".to_owned(),
                }
            }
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
}

#[component]
fn GateSshKeysPanel(
    transport: BrowserTransport,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut keys = use_signal(Vec::<GateSshKeyItem>::new);
    let mut loaded = use_signal(|| false);
    let mut key_name = use_signal(String::new);
    let mut pubkey = use_signal(String::new);
    let mut selected_auds = use_signal(Vec::<String>::new);
    let mut claims_json = use_signal(String::new);

    let t_load = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = t_load.clone();
            spawn(async move {
                if let Ok(list) = GateStore::list_gate_ssh_keys(&client).await {
                    keys.set(list);
                }
            });
        }
    });

    let t_add = transport.clone();
    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "key".to_owned(), size: 20 }
                span { "Gate SSH Login Keys ({keys().len()})" }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head", span { "Register SSH Key" } }
            div { class: "id-box-body",
                div { class: "id-form-grid",
                    div { class: "id-field",
                        label { "Key name" }
                        input {
                            placeholder: "laptop-ed25519",
                            value: "{key_name}",
                            oninput: move |e| key_name.set(e.value()),
                        }
                    }
                    div { class: "id-field",
                        label { "OpenSSH public key" }
                        input {
                            placeholder: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA...",
                            value: "{pubkey}",
                            oninput: move |e| pubkey.set(e.value()),
                        }
                    }
                    div { class: "id-field span2",
                        label { "Optional audience restriction (leave empty to inherit caller scope)" }
                        div { class: "id-chips",
                            for aud in SERVWORKS_AUDIENCES {
                                {
                                    let active = selected_auds().iter().any(|a| a == aud);
                                    let a_str = aud.to_owned();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "fpill on" } else { "fpill" },
                                            onclick: move |_| {
                                                let mut cur = selected_auds();
                                                if let Some(pos) = cur.iter().position(|x| x == &a_str) {
                                                    cur.remove(pos);
                                                } else {
                                                    cur.push(a_str.clone());
                                                }
                                                selected_auds.set(cur);
                                            },
                                            "{aud}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "id-field span2",
                        label { "Optional Servworks claims JSON (leave blank to inherit)" }
                        textarea {
                            rows: "2",
                            class: "id-mono",
                            placeholder: "{SSH_CLAIMS_PLACEHOLDER}",
                            value: "{claims_json}",
                            oninput: move |e| claims_json.set(e.value()),
                        }
                    }
                }
                div { class: "id-actions",
                    button {
                        r#type: "button",
                        class: "id-btn primary",
                        onclick: move |_| {
                            let raw_claims = claims_json().trim().to_owned();
                            let parsed_claims = if raw_claims.is_empty() {
                                None
                            } else {
                                match serde_json::from_str::<serde_json::Value>(&raw_claims) {
                                    Ok(v) if v.is_object() => Some(v),
                                    Ok(_) => {
                                        on_flash.call(Flash::error("Claims must be a JSON object"));
                                        return;
                                    }
                                    Err(e) => {
                                        on_flash.call(Flash::error(format!("Invalid claims JSON: {e}")));
                                        return;
                                    }
                                }
                            };
                            let auds = selected_auds();
                            let req = AddGateSshKeyReq {
                                name: key_name().trim().to_owned(),
                                public_key: pubkey().trim().to_owned(),
                                audiences: (!auds.is_empty()).then_some(auds),
                                claims: parsed_claims,
                            };
                            let client = t_add.clone();
                            spawn(async move {
                                match GateStore::add_gate_ssh_key(&client, &req).await {
                                    Ok(_) => {
                                        key_name.set(String::new());
                                        pubkey.set(String::new());
                                        selected_auds.set(Vec::new());
                                        claims_json.set(String::new());
                                        if let Ok(list) = GateStore::list_gate_ssh_keys(&client).await {
                                            keys.set(list);
                                        }
                                        on_flash.call(Flash::success("SSH key registered"));
                                    }
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                            });
                        },
                        Icon { name: "plus".to_owned(), size: 14 }
                        span { "Register SSH key" }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head",
                span { if is_admin { "All Registered SSH Keys" } else { "My Registered SSH Keys" } }
            }
            if keys().is_empty() {
                EmptyState {
                    icon: "key".to_owned(),
                    title: "No SSH keys registered".to_owned(),
                    hint: "Add an OpenSSH key above to enable `gate login --ssh`.".to_owned(),
                }
            } else {
                table { class: "id-table record-table",
                    thead {
                        tr {
                            th { "Name" }
                            if is_admin { th { "Subject" } }
                            th { "Fingerprint" }
                            th { "Created" }
                            th { "" }
                        }
                    }
                    tbody {
                        for k in keys() {
                            {
                                let kid = k.id.clone();
                                let c = transport.clone();
                                let created_ts = k.created_at.as_deref().and_then(|s| s.parse::<i64>().ok());
                                rsx! {
                                    tr {
                                        td { "data-label": "Name", b { "{k.name}" } }
                                        if is_admin {
                                            td { "data-label": "Subject", span { class: "id-chip", "{k.subject}" } }
                                        }
                                        td { "data-label": "Fingerprint",
                                            span { class: "id-inline",
                                                code { class: "id-mono", "{k.fingerprint}" }
                                                CopyButton { text: k.fingerprint.clone(), title: "Copy fingerprint".to_owned() }
                                            }
                                        }
                                        td { "data-label": "Created",
                                            if let Some(ts) = created_ts {
                                                RelativeTime { ts: Some(ts) }
                                            } else {
                                                span { class: "mute", "{k.created_at.as_deref().unwrap_or(\"—\")}" }
                                            }
                                        }
                                        td { "data-label": "", style: "text-align:right",
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                on_confirm: move |_| {
                                                    let del_id = kid.clone();
                                                    let client = c.clone();
                                                    spawn(async move {
                                                        match GateStore::delete_gate_ssh_key(&client, &del_id).await {
                                                            Ok(r) => {
                                                                keys.write().retain(|x| x.id != del_id);
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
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

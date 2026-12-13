//! Dioxus web plugin for `gate` (Kanidm directory, PQ JWS tokens, revocations, policies & JWKS).

use crate::protocol::{
    AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, UpsertPolicyReq,
};
use crate::state::{GateStore, LoadState};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel, StatGrid},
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

#[component]
pub fn GateView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(GateStore::default);
    let mut loaded = use_signal(|| false);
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

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "gate" }
                div { class: "summary", "Identity authority · PQ ML-DSA-65 JWKS · Tokens, revocations & group claim policies" }
            }
        }

        if active_tab == "ssh" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else {
            match &current.snapshot {
                LoadState::Idle | LoadState::Loading => rsx! { div { class: "card", "Loading gate directory & PQ authority..." } },
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                LoadState::Ready(snap) => rsx! {
                    StatGrid {
                        items: vec![
                            ("Readyz".into(), snap.readyz.status.clone()),
                            ("JWKS KIDs".into(), snap.jwks_keys.len().to_string()),
                            ("Persons".into(), snap.persons.len().to_string()),
                            ("Tokens".into(), snap.tokens.len().to_string()),
                            ("Revocations".into(), snap.revocations.len().to_string()),
                            ("Policies".into(), snap.policies.len().to_string()),
                        ]
                    }

                    if active_tab == "overview" {
                        section { class: "set",
                            h3 { "Active ML-DSA-65 PQ JWKS Keys" }
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "KID" } th { "Alg" } th { "Status" } } }
                                    tbody {
                                        for k in &snap.jwks_keys {
                                            tr {
                                                td { code { "{k.kid}" } }
                                                td { "{k.alg}" }
                                                td { Badge { label: if k.active { "signing" } else { "verify-only" }, tone: StatusTone::Ok } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "persons" {
                        section { class: "set",
                            h3 { "Create Person" }
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "username", value: "{p_name}", oninput: move |e| p_name.set(e.value()) }
                                    input { placeholder: "Display Name", value: "{p_display}", oninput: move |e| p_display.set(e.value()) }
                                    input { placeholder: "mail@example.com", value: "{p_mail}", oninput: move |e| p_mail.set(e.value()) }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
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
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Create Person"
                                            }
                                        }
                                    }
                                }
                                table {
                                    thead { tr { th { "Name" } th { "Display Name" } th { "Mail" } th { "Groups" } } }
                                    tbody {
                                        for person in &snap.persons {
                                            tr {
                                                td { b { "{person.name}" } }
                                                td { "{person.display_name}" }
                                                td { "{person.mail.join(\", \")}" }
                                                td { class: "mute", "{person.groups.len()}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "groups" {
                        section { class: "set",
                            h3 { "Groups ({snap.groups.len()})" }
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "group_name", value: "{g_name}", oninput: move |e| g_name.set(e.value()) }
                                    input { placeholder: "Description", value: "{g_desc}", oninput: move |e| g_desc.set(e.value()) }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let req = CreateGroupReq { name: g_name(), description: g_desc() };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_group(&client, req).await {
                                                            Ok(res) => {
                                                                g_name.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Create Group"
                                            }
                                        }
                                    }
                                }
                                table {
                                    thead { tr { th { "Name" } th { "Category" } th { "Members" } } }
                                    tbody {
                                        for g in current.filtered_groups() {
                                            tr {
                                                td { b { "{g.name}" } }
                                                td { Badge { label: GateStore::group_category(&g.name), tone: StatusTone::None } }
                                                td { class: "num", "{g.members.len()}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "oauth2" {
                        section { class: "set",
                            h3 { "OAuth2 Clients & Supplemental Redirect URLs" }
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "client name", value: "{redir_client}", oninput: move |e| redir_client.set(e.value()) }
                                    input { placeholder: "https://app.example/oauth2/callback", value: "{redir_url}", oninput: move |e| redir_url.set(e.value()) }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let name = redir_client();
                                                    let req = AddRedirectUrlReq { url: redir_url() };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.add_redirect_url(&client, name, req).await {
                                                            Ok(res) => {
                                                                redir_url.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Add Redirect URL"
                                            }
                                        }
                                    }
                                }
                                table {
                                    thead { tr { th { "Client" } th { "Origin" } th { "Redirect URLs" } } }
                                    tbody {
                                        for cl in &snap.oauth2_clients {
                                            tr {
                                                td { b { "{cl.name}" } }
                                                td { code { "{cl.origin_url}" } }
                                                td { "{cl.redirect_urls.join(\", \")}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "tokens" {
                        section { class: "set",
                            h3 {
                                span { "Mint PQ JWS Token" }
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
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "subject (e.g. alice)", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
                                    input { placeholder: "label", value: "{tok_name}", oninput: move |e| tok_name.set(e.value()) }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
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
                                                            Ok(_) => on_flash.call(Flash::success("PQ JWS token minted")),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Mint ML-DSA-65 Token"
                                            }
                                        }
                                    }
                                }
                                if let Some(created) = &current.last_created_token {
                                    div { class: "flash ok", code { "{created.token}" } }
                                }
                                table {
                                    thead { tr { th { "JTI" } th { "Subject" } th { "Alg" } th { "Status" } th { "" } } }
                                    tbody {
                                        for t in &snap.tokens {
                                            {
                                                let jti = t.jti.clone();
                                                let c = transport.clone();
                                                let revoked = t.revoked_at.is_some();
                                                rsx! {
                                                    tr {
                                                        td { code { "{t.jti}" } }
                                                        td { "{t.sub}" }
                                                        td { "{t.alg}" }
                                                        td { Badge { label: if revoked { "revoked" } else { "active" }, tone: if revoked { StatusTone::Fail } else { StatusTone::Ok } } }
                                                        td { class: "num",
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

                    if active_tab == "policies" {
                        section { class: "set",
                            h3 { "Group → Servworks Claims Policies" }
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "group", value: "{pol_group}", oninput: move |e| pol_group.set(e.value()) }
                                    input { placeholder: "description", value: "{pol_desc}", oninput: move |e| pol_desc.set(e.value()) }
                                    label { class: "row",
                                        input { r#type: "checkbox", checked: pol_admin(), onchange: move |_| pol_admin.set(!pol_admin()) }
                                        "admin"
                                    }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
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
                                                            Ok(res) => on_flash.call(Flash::success(res.message)),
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
                                table {
                                    thead { tr { th { "Group" } th { "Description" } th { "Admin" } th { "" } } }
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
                                                        td { class: "num",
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

//! Dioxus web plugin and views for the `bank` (Nix binary cache, pins, tokens & artifacts) app.

use crate::protocol::{CreateBankTokenReq, CreateCacheReq, PutPinReq};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel, StatGrid},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

pub struct BankWebPlugin;

impl HaloWebPlugin for BankWebPlugin {
    fn id(&self) -> &'static str {
        "bank"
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
            BankView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

#[component]
pub fn BankView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(BankStore::default);
    let mut loaded = use_signal(|| false);
    let mut cache_name = use_signal(String::new);
    let mut cache_public = use_signal(|| false);
    let mut pin_cache = use_signal(|| "packages".to_owned());
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);
    let mut tok_cache = use_signal(|| "packages".to_owned());
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                st.load_tokens(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();
    let t_gc = transport.clone();

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "bank" }
                div { class: "summary", "Nix binary caches, native SQLite pins, tokens, artifacts, LFS & OCI" }
            }
            button {
                class: "ghost small",
                onclick: move |_| {
                    let c = t_gc.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        match st.trigger_gc(&c).await {
                            Ok(res) => on_flash.call(Flash::success(res.message)),
                            Err(e) => on_flash.call(Flash::error(e.message)),
                        }
                        store.set(st);
                    });
                },
                "Run GC"
            }
        }

        if active_tab == "ssh" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else if active_tab == "pins" {
            section { class: "set",
                h3 { "Create / Update Pin" }
                div { class: "body",
                    div { class: "fields",
                        label { "Cache" }
                        input { value: "{pin_cache}", oninput: move |e| pin_cache.set(e.value()) }
                        label { "Pin Name" }
                        input { placeholder: "nixos-hive", value: "{pin_name}", oninput: move |e| pin_name.set(e.value()) }
                        label { "Store Path" }
                        input { placeholder: "/nix/store/...", value: "{pin_path}", oninput: move |e| pin_path.set(e.value()) }
                    }
                    div { class: "tb", style: "margin-top: 10px;",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = PutPinReq { cache: pin_cache(), name: pin_name(), store_path: pin_path() };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.put_pin(&client, req).await {
                                                Ok(res) => {
                                                    pin_name.set(String::new());
                                                    pin_path.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save Pin"
                                }
                            }
                        }
                    }
                }
            }
            if let Some(ov) = current.overview.data() {
                section { class: "set",
                    h3 { "Pins ({ov.pins.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Cache" } th { "Pin" } th { "Store Path" } th { "Updated" } th { "" } } }
                            tbody {
                                for p in &ov.pins {
                                    {
                                        let pc = p.cache.clone();
                                        let pn = p.name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { "{p.cache}" }
                                                td { b { "{p.name}" } }
                                                td { code { "{p.store_path}" } }
                                                td { class: "mute", "{p.updated_at}" }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Remove".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let cache = pc.clone();
                                                            let name = pn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_pin(&client, cache, name).await {
                                                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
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
        } else if active_tab == "tokens" {
            section { class: "set",
                h3 { "Issue Cache Token" }
                div { class: "body",
                    div { class: "fields",
                        label { "Cache" }
                        input { value: "{tok_cache}", oninput: move |e| tok_cache.set(e.value()) }
                        label { "Subject" }
                        input { placeholder: "ci-builder", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
                        label { "Access" }
                        select { value: "{tok_access}", onchange: move |e| tok_access.set(e.value()),
                            option { value: "pull", "pull" }
                            option { value: "pull and push", "pull and push" }
                        }
                    }
                    div { class: "tb", style: "margin-top: 10px;",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = CreateBankTokenReq {
                                            cache: tok_cache(),
                                            sub: tok_sub(),
                                            access: tok_access(),
                                            validity: "1y".to_owned(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_token(&client, req).await {
                                                Ok(_) => on_flash.call(Flash::success("Token minted")),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Mint Token"
                                }
                            }
                        }
                    }
                    if let Some(created) = &current.last_created_token {
                        div { class: "flash ok", code { "{created.token}" } }
                    }
                }
            }
            if let Some(tokens) = current.tokens.data() {
                section { class: "set",
                    h3 { "Token Ledger ({tokens.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "ID" } th { "Subject" } th { "Cache" } th { "Access" } th { "Status" } th { "" } } }
                            tbody {
                                for t in tokens {
                                    {
                                        let tid = t.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{t.id}" } }
                                                td { "{t.sub}" }
                                                td { "{t.cache}" }
                                                td { "{t.access}" }
                                                td { Badge { label: if t.revoked { "revoked" } else { "active" }, tone: if t.revoked { StatusTone::Fail } else { StatusTone::Ok } } }
                                                td { class: "num",
                                                    if !t.revoked {
                                                        ConfirmButton {
                                                            label: "Revoke".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let id = tid.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.revoke_token(&client, id).await {
                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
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
        } else if active_tab == "artifacts" {
            if let Some(ov) = current.overview.data() {
                StatGrid {
                    items: vec![
                        ("Artifacts".into(), ov.artifacts.len().to_string()),
                        ("OCI Repos".into(), ov.oci_repos.len().to_string()),
                        ("LFS Objects".into(), ov.lfs.object_count.to_string()),
                        ("LFS Size".into(), format_bytes(ov.lfs.total_bytes)),
                    ]
                }
                section { class: "set",
                    h3 { "Generic Artifacts" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Cache" } th { "Path" } th { "Size" } th { "SHA-256" } } }
                            tbody {
                                for a in &ov.artifacts {
                                    tr {
                                        td { "{a.cache}" }
                                        td { code { "{a.path}" } }
                                        td { class: "num", "{format_bytes(a.size_bytes)}" }
                                        td { code { "{a.sha256}" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            if let Some(ov) = current.overview.data() {
                StatGrid {
                    items: vec![
                        ("Caches".into(), ov.caches.len().to_string()),
                        ("Pins".into(), ov.pins.len().to_string()),
                        ("Status".into(), ov.readyz.status.clone()),
                    ]
                }
                section { class: "set",
                    h3 { "Caches" }
                    div { class: "body",
                        div { class: "tb",
                            input { placeholder: "new-cache", value: "{cache_name}", oninput: move |e| cache_name.set(e.value()) }
                            label { class: "row",
                                input { r#type: "checkbox", checked: cache_public(), onchange: move |_| cache_public.set(!cache_public()) }
                                "public"
                            }
                            {
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let req = CreateCacheReq { name: cache_name(), is_public: cache_public() };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.create_cache(&client, req).await {
                                                    Ok(res) => {
                                                        cache_name.set(String::new());
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Create Cache"
                                    }
                                }
                            }
                        }
                        table {
                            thead { tr { th { "Name" } th { "Visibility" } th { "Paths" } th { "Size" } th { "" } } }
                            tbody {
                                for c_item in &ov.caches {
                                    {
                                        let cname = c_item.name.clone();
                                        let c_open = transport.clone();
                                        rsx! {
                                            tr {
                                                td {
                                                    button {
                                                        class: "ghost small",
                                                        onclick: move |_| {
                                                            let client = c_open.clone();
                                                            let cn = cname.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                st.load_paths(&client, cn, 1).await;
                                                                store.set(st);
                                                            });
                                                        },
                                                        "{c_item.name}"
                                                    }
                                                }
                                                td { Badge { label: if c_item.is_public { "public" } else { "private" }, tone: StatusTone::Ok } }
                                                td { class: "num", "{c_item.path_count}" }
                                                td { class: "num", "{format_bytes(c_item.total_size_bytes)}" }
                                                td {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let LoadState::Ready(list) = &current.paths {
                section { class: "set",
                    h3 { "Store Paths (page {list.page} / {list.total_pages}, {list.total} total)" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Name" } th { "Hash" } th { "Size" } } }
                            tbody {
                                for p in &list.items {
                                    tr {
                                        td { "{p.name}" }
                                        td { code { "{p.hash}" } }
                                        td { class: "num", "{format_bytes(p.nar_size_bytes)}" }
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

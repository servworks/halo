//! Dioxus web plugin and views for the `bank` (Nix binary cache, pins, tokens & artifacts) app.

use crate::protocol::{CreateBankTokenReq, CreateCacheReq, PathRetentionState, PutPinReq};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_count};
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, CopyButton, Icon, PageBand, SshKeysPanel},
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

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("tokens".to_owned(), "Tokens".to_owned()),
                ("artifacts".to_owned(), "Admin & Maintenance".to_owned()),
                ("ssh".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            Vec::new()
        }
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            BankView {
                transport: host.transport,
                active_tab: host.active_tab,
                is_admin,
                on_flash,
            }
        }
    }
}

fn fmt_when(stamp: Option<&str>) -> String {
    match stamp {
        Some(s) if s.len() >= 16 => s[..16].replace('T', " "),
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => "—".to_owned(),
    }
}

fn state_badge(state: Option<PathRetentionState>) -> (&'static str, StatusTone) {
    match state {
        Some(PathRetentionState::Pinned) => ("pinned", StatusTone::Ok),
        Some(PathRetentionState::Needed) => ("needed", StatusTone::Ok),
        Some(PathRetentionState::Unpinned) => ("unpinned", StatusTone::Warn),
        Some(PathRetentionState::New) => ("new", StatusTone::None),
        _ => ("kept", StatusTone::None),
    }
}

#[component]
pub fn BankView(
    transport: BrowserTransport,
    active_tab: String,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(BankStore::default);
    let mut loaded = use_signal(|| false);
    let mut tokens_loaded = use_signal(|| false);
    let mut filter_q = use_signal(String::new);
    let mut vis_filter = use_signal(|| "all".to_owned());
    let mut selected_cache = use_signal(|| Option::<String>::None);
    let mut cache_subtab = use_signal(|| "paths".to_owned());
    let mut cache_name = use_signal(String::new);
    let mut cache_public = use_signal(|| true);
    let mut pin_cache = use_signal(|| "packages".to_owned());
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);
    let mut tok_cache = use_signal(|| "*".to_owned());
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());
    let mut tok_validity = use_signal(|| "1y".to_owned());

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

    let t_tok = transport.clone();
    use_effect(move || {
        if is_admin && !tokens_loaded() {
            tokens_loaded.set(true);
            let c = t_tok.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_tokens(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();
    let public_url = "https://bank.bresilla.com";

    if active_tab == "ssh" {
        return rsx! {
            PageBand {
                title: "SSH Keys".to_owned(),
                icon: "key".to_owned(),
                summary: rsx! { span { "SSH public keys authorized for bank CLI" } },
            }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    if active_tab == "pins" {
        let pin_count = current.overview.data().map(|o| o.pins.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Pins".to_owned(),
                icon: "pin".to_owned(),
                summary: rsx! {
                    span { "{pin_count} pins · JSON feed at " code { "{public_url}/-/pins" } }
                },
            }
            p { class: "mute",
                "Pins protect a build and its full closure from nightly cleanup. Machines read the Cachix-compatible feed at "
                code { "{public_url}/-/pins" }
                "."
            }
            if is_admin {
                div { class: "toolbar",
                    details { class: "reveal",
                        summary {
                            Icon { name: "pin".to_owned(), size: 15 }
                            "Set a pin"
                        }
                        div { class: "panel",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "cache" }
                                    input { value: "{pin_cache}", oninput: move |e| pin_cache.set(e.value()) }
                                    label { "pin name" }
                                    input { placeholder: "e.g. halo-x86_64-linux", value: "{pin_name}", oninput: move |e| pin_name.set(e.value()) }
                                    label { "store path" }
                                    input { placeholder: "/nix/store/...", value: "{pin_path}", oninput: move |e| pin_path.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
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
                                                "Set pin"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(ov) = current.overview.data() {
                section { class: "set",
                    h3 { "All pins" }
                    div {
                        if ov.pins.is_empty() {
                            div { class: "empty", "No pins yet." }
                        } else {
                            table {
                                thead {
                                    tr {
                                        th { "Pin" }
                                        th { "Target" }
                                        th { "Caches" }
                                        th { "Source" }
                                        th { class: "num", "Closure" }
                                        th { "Updated" }
                                        if is_admin { th { "" } }
                                    }
                                }
                                tbody {
                                    for p in &ov.pins {
                                        {
                                            let pc = p.cache.clone();
                                            let pn = p.name.clone();
                                            let c = transport.clone();
                                            let short_name = p
                                                .store_path
                                                .strip_prefix("/nix/store/")
                                                .and_then(|s| s.split_once('-'))
                                                .map(|(_, n)| n)
                                                .unwrap_or(&p.store_path);
                                            let short_hash = p
                                                .store_path
                                                .strip_prefix("/nix/store/")
                                                .map(|s| &s[..s.len().min(14)])
                                                .unwrap_or("");
                                            rsx! {
                                                tr {
                                                    td { b { "{p.name}" } }
                                                    td {
                                                        div { class: "path-cell", title: "{p.store_path}",
                                                            span { class: "pname", "{short_name}" }
                                                            small { "{short_hash}" }
                                                        }
                                                    }
                                                    td { span { class: "chip", "{p.cache}" } }
                                                    td { Badge { label: if p.source.is_empty() { "CI".to_owned() } else { p.source.clone() }, tone: if p.source == "github" { StatusTone::None } else { StatusTone::Ok } } }
                                                    td { class: "num", "{p.closure_count} paths" }
                                                    td { class: "mute", "{fmt_when(Some(&p.updated_at))}" }
                                                    if is_admin {
                                                        td { class: "num",
                                                            ConfirmButton {
                                                                label: "Unpin".to_owned(),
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
                }
            }
        };
    }

    if active_tab == "tokens" {
        let tok_count = current.tokens.data().map(|t| t.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Tokens".to_owned(),
                icon: "key".to_owned(),
                summary: rsx! { span { "{tok_count} issued tokens" } },
            }
            if let Some(created) = &current.last_created_token {
                div { class: "token-banner",
                    b { "New token — copy now, it is never shown again" }
                    div { class: "cmd",
                        CopyButton { text: created.token.clone(), title: "Copy token".to_owned() }
                        pre { "{created.token}" }
                    }
                }
            }
            section { class: "set",
                h3 {
                    "Bank auth tokens"
                    span { class: "note", "{tok_count} issued" }
                }
                div {
                    div { class: "toolbar",
                        details { class: "reveal",
                            summary {
                                Icon { name: "key".to_owned(), size: 15 }
                                "Mint token"
                            }
                            div { class: "panel",
                                div { class: "stack",
                                    div { class: "fields",
                                        label { "scope" }
                                        input { value: "{tok_cache}", oninput: move |e| tok_cache.set(e.value()) }
                                        label { "subject" }
                                        input { placeholder: "e.g. ci", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
                                        label { "access" }
                                        select { value: "{tok_access}", onchange: move |e| tok_access.set(e.value()),
                                            option { value: "pull", "pull only" }
                                            option { value: "pull and push", "pull and push" }
                                        }
                                        label { "validity" }
                                        select { value: "{tok_validity}", onchange: move |e| tok_validity.set(e.value()),
                                            option { value: "30d", "30 days" }
                                            option { value: "1y", "1 year" }
                                            option { value: "5y", "5 years" }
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
                                                        let req = CreateBankTokenReq {
                                                            cache: tok_cache(),
                                                            sub: tok_sub(),
                                                            access: tok_access(),
                                                            validity: tok_validity(),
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
                                                    "Mint token"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(tokens) = current.tokens.data() {
                        if tokens.is_empty() {
                            p { class: "mute", "No tokens minted yet." }
                        } else {
                            table {
                                thead { tr { th { "scope" } th { "subject" } th { "access" } th { "validity" } th { "status" } th { "" } } }
                                tbody {
                                    for t in tokens {
                                        {
                                            let tid = t.id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { code { "{t.cache}" } }
                                                    td { b { "{t.sub}" } }
                                                    td { Badge { label: t.access.clone(), tone: if t.access.contains("push") { StatusTone::Ok } else { StatusTone::None } } }
                                                    td { "{t.validity}" }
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
            }
        };
    }

    if active_tab == "artifacts" {
        return rsx! {
            PageBand {
                title: "Maintenance".to_owned(),
                icon: "settings".to_owned(),
                summary: rsx! { span { "Garbage collection, generic artifacts, OCI, and LFS" } },
            }
            if let Some(ov) = current.overview.data() {
                div { class: "kpis",
                    div { class: "kpi",
                        span { class: "label", "Valid chunks" }
                        span { class: "val", "{format_count(ov.storage.valid_chunks)}" }
                        span { class: "sub", "{format_bytes(ov.storage.stored_bytes)} stored" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Pending deletion" }
                        span { class: "val", "{ov.storage.deleted_chunks}" }
                        span { class: "sub", "{ov.storage.gc_last}" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Artifacts & OCI" }
                        span { class: "val", "{ov.artifacts.len()} / {ov.oci_repos.len()}" }
                        span { class: "sub", "LFS {ov.lfs.object_count} ({format_bytes(ov.lfs.total_bytes)})" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Disk free" }
                        span { class: "val", "{format_bytes(ov.storage.free_disk_bytes)}" }
                        span { class: "sub", "{ov.readyz.status}" }
                    }
                }
                section { class: "set",
                    h3 { "Garbage collection" }
                    div {
                        p { class: "mute",
                            "Nightly cleanup deletes unpinned builds older than 24h from pruned caches while keeping every pinned closure intact."
                        }
                        div { class: "toolbar",
                            {
                                let t_gc = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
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
                                        "Prune unpinned & run GC"
                                    }
                                }
                            }
                        }
                    }
                }
                if !ov.artifacts.is_empty() {
                    section { class: "set",
                        h3 { "Generic Artifacts" }
                        div {
                            table {
                                thead { tr { th { "Cache" } th { "Path" } th { class: "num", "Size" } th { "SHA-256" } } }
                                tbody {
                                    for a in &ov.artifacts {
                                        tr {
                                            td { span { class: "chip", "{a.cache}" } }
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
            }
        };
    }

    // Single-cache workspace when a cache card is clicked
    if let Some(sel) = selected_cache()
        && let Some(ov) = current.overview.data()
        && let Some(cache) = ov.caches.iter().find(|c| c.name == sel)
    {
        let sub_url = format!("{public_url}/{}", cache.name);
        let nixos_snippet = format!(
            "nix.settings = {{\n  extra-substituters = [ \"{sub_url}\" ];\n  extra-trusted-public-keys = [ \"{}\" ];\n}};",
            cache.public_key
        );
        let nix_conf_snippet = format!(
            "extra-substituters = {sub_url}\nextra-trusted-public-keys = {}",
            cache.public_key
        );
        let flake_snippet = format!(
            "nixConfig = {{\n  extra-substituters = [ \"{sub_url}\" ];\n  extra-trusted-public-keys = [ \"{}\" ];\n}};",
            cache.public_key
        );
        let push_snippet = format!(
            "bank login home {public_url} <token>\nbank push home:{} ./result",
            cache.name
        );
        let subtab = cache_subtab();

        return rsx! {
            PageBand {
                title: cache.name.clone(),
                icon: if cache.is_public { "public".to_owned() } else { "private".to_owned() },
                crumbs: vec![("caches".to_owned(), "Caches".to_owned())],
                on_crumb: move |_| selected_cache.set(None),
                summary: rsx! {
                    Badge { label: if cache.is_public { "public" } else { "private" }, tone: if cache.is_public { StatusTone::Ok } else { StatusTone::None } }
                    span { "{format_bytes(cache.total_size_bytes)} · {cache.path_count} paths · {cache.pin_count} pins · last push {fmt_when(cache.newest_push.as_deref())}" }
                },
                tabs: vec![
                    BandTab {
                        id: "paths".to_owned(),
                        label: "Paths".to_owned(),
                        icon: "paths".to_owned(),
                        count: Some(cache.path_count.to_string()),
                        tone: StatusTone::None,
                        active: subtab == "paths",
                    },
                    BandTab {
                        id: "connect".to_owned(),
                        label: "Connect".to_owned(),
                        icon: "push".to_owned(),
                        count: None,
                        tone: StatusTone::None,
                        active: subtab == "connect",
                    },
                ],
                on_tab: move |t| cache_subtab.set(t),
            }
            if subtab == "connect" {
                div { class: "key",
                    span { class: "mute", "Public signing key" }
                    code { "{cache.public_key}" }
                    CopyButton { text: cache.public_key.clone(), title: "Copy signing key".to_owned() }
                }
                div { class: "connect-grid", style: "margin-top: 16px;",
                    div { class: "cmd-card",
                        div { class: "ch", b { "NixOS module" } span { class: "mute", "configuration.nix" } }
                        div { class: "cb", div { class: "cmd", CopyButton { text: nixos_snippet.clone(), title: "Copy snippet".to_owned() } pre { "{nixos_snippet}" } } }
                    }
                    div { class: "cmd-card",
                        div { class: "ch", b { "nix.conf" } span { class: "mute", "/etc/nix/nix.conf" } }
                        div { class: "cb", div { class: "cmd", CopyButton { text: nix_conf_snippet.clone(), title: "Copy snippet".to_owned() } pre { "{nix_conf_snippet}" } } }
                    }
                    div { class: "cmd-card",
                        div { class: "ch", b { "Flake nixConfig" } span { class: "mute", "flake.nix" } }
                        div { class: "cb", div { class: "cmd", CopyButton { text: flake_snippet.clone(), title: "Copy snippet".to_owned() } pre { "{flake_snippet}" } } }
                    }
                    div { class: "cmd-card",
                        div { class: "ch", b { "Push builds" } span { class: "mute", "bank CLI" } }
                        div { class: "cb",
                            div { class: "cmd", CopyButton { text: push_snippet.clone(), title: "Copy snippet".to_owned() } pre { "{push_snippet}" } }
                            p { class: "mute", style: "margin:0", "Served over NetBird on {public_url}." }
                        }
                    }
                }
            } else if let LoadState::Ready(list) = &current.paths {
                section { class: "set",
                    h3 {
                        "Store paths"
                        span { class: "note", "{list.total} found · page {list.page} of {list.total_pages}" }
                    }
                    div {
                        if list.items.is_empty() {
                            div { class: "empty", "No store paths in this cache yet." }
                        } else {
                            table {
                                thead { tr { th { "Store path" } th { "Retention" } th { "System" } th { class: "num", "NAR size" } th { "Pushed" } } }
                                tbody {
                                    for p in &list.items {
                                        {
                                            let (st_label, st_tone) = state_badge(p.state);
                                            let short_hash = &p.hash[..p.hash.len().min(14)];
                                            rsx! {
                                                tr {
                                                    td {
                                                        div { class: "path-cell", title: "{p.store_path}",
                                                            span { class: "pname", "{p.name}" }
                                                            small { "{short_hash}" }
                                                            if !p.held_by_pins.is_empty() {
                                                                div { class: "holders",
                                                                    for h in &p.held_by_pins {
                                                                        span { class: "holder", "pin: {h}" }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    td { Badge { label: st_label, tone: st_tone } }
                                                    td {
                                                        if p.system.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            span { class: "chip", "{p.system}" }
                                                        }
                                                    }
                                                    td { class: "num", "{format_bytes(p.nar_size_bytes)}" }
                                                    td { class: "mute", "{fmt_when(Some(&p.created_at))}" }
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
                div { class: "card mute", "Loading store paths…" }
            }
        };
    }

    // Default Home (/): KPI summary strip, search/visibility filters, rich cache cards
    rsx! {
        match &current.overview {
            LoadState::Idle | LoadState::Loading => rsx! {
                PageBand { title: "Binary Caches".to_owned(), icon: "database".to_owned() }
                div { class: "card mute", "Loading caches…" }
            },
            LoadState::Error(err) => rsx! {
                PageBand { title: "Binary Caches".to_owned(), icon: "database".to_owned() }
                div { class: "flash fail", "{err}" }
            },
            LoadState::Ready(ov) => {
                let total_bytes: u64 = ov.caches.iter().map(|c| c.total_size_bytes).sum();
                let total_paths: u64 = ov.caches.iter().map(|c| c.path_count).sum();
                let total_unpinned: u64 = ov.caches.iter().map(|c| c.unpinned_count).sum();
                let stored = if ov.storage.stored_bytes > 0 { ov.storage.stored_bytes } else { total_bytes };
                let pub_count = ov.caches.iter().filter(|c| c.is_public).count();
                let priv_count = ov.caches.len().saturating_sub(pub_count);
                let q = filter_q().trim().to_lowercase();
                let vis = vis_filter();
                let shown: Vec<_> = ov
                    .caches
                    .iter()
                    .filter(|c| {
                        (q.is_empty() || c.name.to_lowercase().contains(&q))
                            && match vis.as_str() {
                                "public" => c.is_public,
                                "private" => !c.is_public,
                                _ => true,
                            }
                    })
                    .collect();

                rsx! {
                    PageBand {
                        title: "Binary Caches".to_owned(),
                        icon: "database".to_owned(),
                        summary: rsx! { span { "{ov.caches.len()} caches · {format_bytes(total_bytes)}" } },
                    }
                    div { class: "kpis",
                        div { class: "kpi",
                            span { class: "label", "Stored on disk" }
                            span { class: "val", "{format_bytes(stored)}" }
                            span { class: "sub", "{format_count(ov.storage.valid_chunks)} valid chunks" }
                        }
                        div { class: "kpi",
                            span { class: "label", "Caches" }
                            span { class: "val", "{ov.caches.len()}" }
                            span { class: "sub", "{format_count(total_paths)} store paths" }
                        }
                        div { class: "kpi",
                            span { class: "label", "Active pins" }
                            span { class: "val", "{ov.pins.len()}" }
                            span { class: "sub", "{format_count(total_unpinned)} unpinned >24h" }
                        }
                        div { class: "kpi",
                            span { class: "label", "Cleanup" }
                            span { class: "val",
                                if ov.storage.deleted_chunks > 0 {
                                    Badge { label: format!("{} pending", ov.storage.deleted_chunks), tone: StatusTone::Warn }
                                } else {
                                    Badge { label: "clean", tone: StatusTone::Ok }
                                }
                            }
                            span { class: "sub", "{ov.storage.gc_last}" }
                        }
                    }
                    div { class: "toolbar",
                        div { class: "joined",
                            input {
                                placeholder: "Filter caches…",
                                value: "{filter_q}",
                                oninput: move |e| filter_q.set(e.value()),
                            }
                            button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 15 } }
                        }
                        if is_admin {
                            details { class: "reveal",
                                summary {
                                    Icon { name: "plus".to_owned(), size: 15 }
                                    "New cache"
                                }
                                div { class: "panel",
                                    div { class: "stack",
                                        div { class: "fields",
                                            label { "name" }
                                            input { placeholder: "my-cache", value: "{cache_name}", oninput: move |e| cache_name.set(e.value()) }
                                        }
                                        div { class: "options",
                                            label { class: "choice",
                                                input {
                                                    r#type: "radio",
                                                    name: "vis",
                                                    checked: cache_public(),
                                                    onchange: move |_| cache_public.set(true),
                                                }
                                                b { "Public" }
                                                span { "anyone can pull; pushing requires a token" }
                                            }
                                            label { class: "choice",
                                                input {
                                                    r#type: "radio",
                                                    name: "vis",
                                                    checked: !cache_public(),
                                                    onchange: move |_| cache_public.set(false),
                                                }
                                                b { "Private" }
                                                span { "pulling requires a token; hidden when signed out" }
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
                                                        "Create cache"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "filter-pills",
                        button {
                            r#type: "button",
                            class: if vis == "all" { "fpill on" } else { "fpill" },
                            onclick: move |_| vis_filter.set("all".to_owned()),
                            "All ({ov.caches.len()})"
                        }
                        button {
                            r#type: "button",
                            class: if vis == "public" { "fpill on" } else { "fpill" },
                            onclick: move |_| vis_filter.set("public".to_owned()),
                            "Public ({pub_count})"
                        }
                        button {
                            r#type: "button",
                            class: if vis == "private" { "fpill on" } else { "fpill" },
                            onclick: move |_| vis_filter.set("private".to_owned()),
                            "Private ({priv_count})"
                        }
                    }
                    if shown.is_empty() {
                        div { class: "card empty", "No caches match this filter." }
                    } else {
                        div { class: "cache-grid",
                            for c_item in shown {
                                {
                                    let share_pct = if total_bytes > 0 {
                                        ((c_item.total_size_bytes as f64 / total_bytes as f64) * 100.0).round().clamp(3.0, 100.0) as u64
                                    } else {
                                        0
                                    };
                                    let sub_url = format!("{public_url}/{}", c_item.name);
                                    let cname_open = c_item.name.clone();
                                    let cname_paths = c_item.name.clone();
                                    let cname_conn = c_item.name.clone();
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    rsx! {
                                        article { class: "cache-card",
                                            div { class: "head",
                                                a {
                                                    class: "name",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let cn = cname_open.clone();
                                                        let client = c1.clone();
                                                        selected_cache.set(Some(cn.clone()));
                                                        cache_subtab.set("paths".to_owned());
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_paths(&client, cn, 1).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{c_item.name}"
                                                }
                                                div { class: "badges",
                                                    Badge { label: if c_item.is_public { "public" } else { "private" }, tone: if c_item.is_public { StatusTone::Ok } else { StatusTone::None } }
                                                    Badge { label: if c_item.pruned { "pruned" } else { "permanent" }, tone: if c_item.pruned { StatusTone::None } else { StatusTone::Ok } }
                                                }
                                            }
                                            div { class: "meter", title: "{share_pct}% of cached NARs",
                                                i { style: "width: {share_pct}%;" }
                                            }
                                            div { class: "stats",
                                                span { small { "Size" } b { "{format_bytes(c_item.total_size_bytes)}" } }
                                                span { small { "Paths" } b { "{format_count(c_item.path_count)}" } }
                                                span { small { "Pins" } b { "{format_count(c_item.pin_count)}" } }
                                            }
                                            div { class: "url-row",
                                                code { "{sub_url}" }
                                                CopyButton { text: sub_url.clone(), title: "Copy substituter URL".to_owned() }
                                            }
                                            div { class: "card-actions",
                                                span { "Last push {fmt_when(c_item.newest_push.as_deref())}" }
                                                div {
                                                    a {
                                                        class: "btn small",
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let cn = cname_paths.clone();
                                                            let client = c2.clone();
                                                            selected_cache.set(Some(cn.clone()));
                                                            cache_subtab.set("paths".to_owned());
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                st.load_paths(&client, cn, 1).await;
                                                                store.set(st);
                                                            });
                                                        },
                                                        Icon { name: "paths".to_owned(), size: 14 }
                                                        "Paths"
                                                    }
                                                    a {
                                                        class: "btn ghost small",
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            selected_cache.set(Some(cname_conn.clone()));
                                                            cache_subtab.set("connect".to_owned());
                                                        },
                                                        Icon { name: "push".to_owned(), size: 14 }
                                                        "Connect"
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

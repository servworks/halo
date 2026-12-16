//! Dioxus web plugin and views for the `bank` (Nix binary cache, pins, tokens, OCI, artifacts, releases & LFS) app.

mod assets;
mod pages;
mod workspace;

use crate::protocol::{CreateCacheReq, PathRetentionState};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::{
    PaletteItem, PaletteKind,
    format::{format_bytes, format_count},
};
use halo_plugin::{
    kit::{
        Badge, CopyButton, Icon, PageBand, ShortcutHint, SkeletonTiles, set_palette_items,
        set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone};
use pages::{BankSshKeysPage, GlobalPinsPage, GlobalTokensPage, MaintenancePage};
use workspace::CacheWorkspace;

pub(crate) const PUBLIC_URL: &str = "https://bank.bresilla.com";
pub(crate) const ADMINS_ONLY: &str = "only cache admins on gate.bresilla.com may do that";

pub struct BankWebPlugin;

impl HaloWebPlugin for BankWebPlugin {
    fn id(&self) -> &'static str {
        "bank"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn nav_tabs(&self) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(None)
    }

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab.split(':').next().unwrap_or(tab) {
            "new-cache" | "cache" => "caches",
            "new-pin" => "pins",
            section => section,
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(session)
    }

    fn create_tabs(&self) -> Vec<(String, String, String)> {
        vec![
            (
                "new-cache".to_owned(),
                "New cache".to_owned(),
                "database".to_owned(),
            ),
            ("new-pin".to_owned(), "New pin".to_owned(), "pin".to_owned()),
            (
                "new-token".to_owned(),
                "New token".to_owned(),
                "key".to_owned(),
            ),
        ]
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
        let is_admin = host
            .session
            .as_ref()
            .is_some_and(|s| s.is_admin || s.identity.is_admin_for("bank"));
        rsx! {
            BankView {
                transport: host.transport,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                is_admin,
                on_flash,
            }
        }
    }
}

pub(crate) fn fmt_when(stamp: Option<&str>) -> String {
    match stamp {
        Some(s) if s.len() >= 16 => s[..16].replace('T', " "),
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => "—".to_owned(),
    }
}

pub(crate) fn state_badge(state: Option<PathRetentionState>) -> (&'static str, StatusTone) {
    match state {
        Some(PathRetentionState::Pinned) => ("pinned", StatusTone::Ok),
        Some(PathRetentionState::Needed) => ("needed", StatusTone::Ok),
        Some(PathRetentionState::Unpinned) => ("unpinned", StatusTone::Warn),
        Some(PathRetentionState::New) => ("new", StatusTone::None),
        _ => ("kept", StatusTone::None),
    }
}

pub(crate) fn store_path_parts(store_path: &str) -> (&str, &str) {
    let base = store_path.strip_prefix("/nix/store/").unwrap_or(store_path);
    let short_name = base.split_once('-').map(|(_, n)| n).unwrap_or(store_path);
    let short_hash = &base[..base.len().min(14)];
    (short_name, short_hash)
}

#[component]
pub fn BankView(
    transport: BrowserTransport,
    active_tab: String,
    nav_seq: u64,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(BankStore::default);
    let mut loaded = use_signal(|| false);
    let mut tokens_loaded = use_signal(|| false);
    let mut pin_token_loaded = use_signal(|| false);
    let mut filter_q = use_signal(String::new);
    let mut global_q = use_signal(String::new);
    let mut vis_filter = use_signal(|| "all".to_owned());
    let mut selected_cache = use_signal(|| Option::<String>::None);
    let mut cache_subtab = use_signal(|| "paths".to_owned());
    let mut inspect_path = use_signal(|| Option::<String>::None);
    let mut last_nav_seq = use_signal(|| nav_seq);
    let mut cache_name = use_signal(String::new);
    let mut cache_public = use_signal(|| true);

    if nav_seq != last_nav_seq() {
        last_nav_seq.set(nav_seq);
        inspect_path.set(None);
        if let Some(cname) = active_tab.strip_prefix("cache:") {
            selected_cache.set(Some(cname.to_owned()));
            cache_subtab.set("paths".to_owned());
        } else {
            selected_cache.set(None);
        }
    }

    // Register bank shortcuts once.
    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "Ctrl+K".to_owned(),
                label: "Jump to any cache, pin, or bank section".to_owned(),
            },
            ShortcutHint {
                keys: "Enter".to_owned(),
                label: "Run global or per-cache store path search".to_owned(),
            },
        ]);
    });

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                store.write().overview = st.overview;
            });
        }
    });

    let t_tok = transport.clone();
    use_effect(use_reactive((&is_admin,), move |(is_admin,)| {
        if is_admin && !tokens_loaded() {
            tokens_loaded.set(true);
            let c = t_tok.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_tokens(&c).await;
                store.write().tokens = st.tokens;
            });
        }
    }));

    let t_pin_tok = transport.clone();
    use_effect(use_reactive((&is_admin,), move |(is_admin,)| {
        if is_admin && !pin_token_loaded() {
            pin_token_loaded.set(true);
            let c = t_pin_tok.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_pin_token(&c).await;
                store.write().pin_token = st.pin_token;
            });
        }
    }));

    // Sync dynamic command palette items with loaded caches and top pins.
    use_effect(move || {
        let st = store.read();
        if let Some(ov) = st.overview.data() {
            let mut items = Vec::new();
            for c in &ov.caches {
                items.push(PaletteItem {
                    id: format!("bank:cache:{}", c.name),
                    label: c.name.clone(),
                    description: format!(
                        "{} cache · {} paths · {}",
                        if c.is_public { "Public" } else { "Private" },
                        format_count(c.path_count),
                        format_bytes(c.total_size_bytes)
                    ),
                    icon: if c.is_public {
                        "public".to_owned()
                    } else {
                        "private".to_owned()
                    },
                    kind: PaletteKind::Entity,
                    target: format!("tab:cache:{}", c.name),
                    is_current: false,
                });
            }
            for p in ov.pins.iter().take(12) {
                let target_tab = if !p.cache.is_empty() {
                    format!("tab:cache:{}", p.cache)
                } else {
                    "tab:pins".to_owned()
                };
                items.push(PaletteItem {
                    id: format!("bank:pin:{}", p.name),
                    label: format!("pin: {}", p.name),
                    description: format!(
                        "{} · {} closure paths",
                        p.cache,
                        format_count(p.closure_count)
                    ),
                    icon: "pin".to_owned(),
                    kind: PaletteKind::Entity,
                    target: target_tab,
                    is_current: false,
                });
            }
            set_palette_items(items);
        }
    });

    let current = store.read().clone();

    let open_cache_path = {
        let t_open = transport.clone();
        move |(cname, sp): (String, String)| {
            let client = t_open.clone();
            {
                let mut st = store.write();
                if st.active_cache.as_deref() != Some(cname.as_str()) {
                    st.reset_path_filters();
                    st.reset_cache_substates();
                    st.paths = LoadState::Loading;
                }
                st.active_cache = Some(cname.clone());
            }
            selected_cache.set(Some(cname.clone()));
            cache_subtab.set("paths".to_owned());
            inspect_path.set(Some(sp));
            spawn(async move {
                let mut st = store.read().clone();
                st.load_paths(&client, cname, 1).await;
                let mut dst = store.write();
                dst.active_cache = st.active_cache;
                dst.path_page = st.path_page;
                dst.paths = st.paths;
            });
        }
    };

    if active_tab == "ssh" {
        return rsx! {
            BankSshKeysPage {
                transport: transport.clone(),
                store,
                is_admin,
                on_flash,
            }
        };
    }

    if let Some(sel) = selected_cache()
        && let Some(ov) = current.overview.data()
        && let Some(cache) = ov.caches.iter().find(|c| c.name == sel).cloned()
    {
        return rsx! {
            CacheWorkspace {
                transport: transport.clone(),
                store,
                cache,
                subtab: cache_subtab,
                inspect_path,
                is_admin,
                on_close: move |_| {
                    inspect_path.set(None);
                    selected_cache.set(None);
                },
                on_flash,
            }
        };
    }

    if active_tab == "pins" || active_tab == "new-pin" {
        return rsx! {
            GlobalPinsPage {
                transport: transport.clone(),
                store,
                is_admin,
                open_create: active_tab == "new-pin",
                on_open_cache_pins: move |cname: String| {
                    selected_cache.set(Some(cname));
                    cache_subtab.set("pins".to_owned());
                },
                on_flash,
            }
        };
    }

    if active_tab == "tokens" || active_tab == "new-token" {
        return rsx! {
            GlobalTokensPage {
                transport: transport.clone(),
                store,
                is_admin,
                open_create: active_tab == "new-token",
                on_flash,
            }
        };
    }

    if active_tab == "artifacts" {
        return rsx! {
            MaintenancePage {
                transport: transport.clone(),
                store,
                is_admin,
                on_open_path: open_cache_path,
                on_flash,
            }
        };
    }

    let trigger_global_search = {
        let client = transport.clone();
        move || {
            let q = global_q();
            let c = client.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.search_global_paths(&c, q).await;
                store.write().global_search = st.global_search;
            });
        }
    };
    let gs_enter = trigger_global_search.clone();
    let gs_click = trigger_global_search;

    rsx! {
        match &current.overview {
            LoadState::Idle | LoadState::Loading => rsx! {
                PageBand { title: "Binary Caches".to_owned(), icon: "database".to_owned() }
                SkeletonTiles { count: 4 }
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
                let uncomp = ov.analytics.uncompressed_nar_bytes;
                let saved_note = if uncomp > 0 && stored > 0 && stored < uncomp {
                    let pct = ((1.0 - (stored as f64 / uncomp as f64)) * 100.0).round() as u64;
                    format!("{pct}% saved · {} valid chunks", format_count(ov.storage.valid_chunks))
                } else {
                    format!("{} valid chunks", format_count(ov.storage.valid_chunks))
                };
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
                        summary: rsx! {
                            span {
                                "{ov.caches.len()} caches · {format_bytes(total_bytes)}"
                                if !ov.oci_repos.is_empty() { " · {ov.oci_repos.len()} OCI repos" }
                                if ov.lfs.object_count > 0 { " · {ov.lfs.object_count} LFS ({format_bytes(ov.lfs.total_bytes)})" }
                            }
                        },
                    }
                    div { class: "kpis",
                        div { class: "kpi",
                            span { class: "label", "Stored on disk" }
                            span { class: "val", "{format_bytes(stored)}" }
                            span { class: "sub", "{saved_note}" }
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
                            span { class: "label", "OCI · Artifacts · LFS" }
                            span { class: "val", "{ov.oci_repos.len()} · {ov.artifacts.len()} · {ov.lfs.object_count}" }
                            span { class: "sub",
                                if ov.lfs.total_bytes > 0 {
                                    "LFS {format_bytes(ov.lfs.total_bytes)}"
                                } else {
                                    "unified artifact store"
                                }
                            }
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
                    // Global Multi-Cache Store Path Search
                    div { class: "global-search-bar",
                        div { class: "joined",
                            input {
                                r#type: "search",
                                aria_label: "Search store paths in all caches",
                                placeholder: "Path or hash prefix…",
                                value: "{global_q}",
                                oninput: move |e| global_q.set(e.value()),
                                onkeydown: move |e| {
                                    if e.key() == Key::Enter {
                                        gs_enter();
                                    }
                                },
                            }
                            button {
                                r#type: "button",
                                class: "ghost",
                                onclick: move |_| gs_click(),
                                Icon { name: "paths".to_owned(), size: 15 }
                                "Search paths"
                            }
                        }
                        if !matches!(current.global_search, LoadState::Idle) {
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    global_q.set(String::new());
                                    store.write().global_search = LoadState::Idle;
                                },
                                "Clear"
                            }
                        }
                    }
                    match &current.global_search {
                        LoadState::Loading => rsx! {
                            div { class: "card mute", style: "margin-bottom: 16px;", "Searching store paths across caches…" }
                        },
                        LoadState::Error(err) => rsx! {
                            div { class: "flash fail", "{err}" }
                        },
                        LoadState::Ready(hits) => rsx! {
                            section { class: "set", style: "margin-bottom: 20px;",
                                h3 {
                                    "Global store path search results"
                                    span { class: "note", "{hits.len()} match(es)" }
                                }
                                div {
                                    if hits.is_empty() {
                                        div { class: "empty", "No store paths matched across permitted caches." }
                                    } else {
                                        table { class: "record-table",
                                            thead {
                                                tr {
                                                    th { "Cache" }
                                                    th { "Store path" }
                                                    th { "System" }
                                                    th { class: "num", "NAR size" }
                                                    th { "Pushed" }
                                                }
                                            }
                                            tbody {
                                                for h in hits {
                                                    {
                                                        let cname = h.cache.clone();
                                                        let cname_chip = h.cache.clone();
                                                        let sp = h.store_path.clone();
                                                        let shash = &h.hash[..h.hash.len().min(14)];
                                                        let mut open_hit = open_cache_path.clone();
                                                        let c_chip = transport.clone();
                                                        rsx! {
                                                            tr {
                                                                td { "data-label": "Cache",
                                                                    a {
                                                                        class: "chip",
                                                                        href: "#",
                                                                        onclick: move |e| {
                                                                            e.prevent_default();
                                                                            let cn = cname_chip.clone();
                                                                            let client = c_chip.clone();
                                                                            selected_cache.set(Some(cn.clone()));
                                                                            cache_subtab.set("paths".to_owned());
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                st.load_paths(&client, cn, 1).await;
                                                                                store.set(st);
                                                                            });
                                                                        },
                                                                        "{h.cache}"
                                                                    }
                                                                }
                                                                td { "data-label": "Store path",
                                                                    div { class: "path-cell", title: "{h.store_path}",
                                                                        a {
                                                                            href: "#",
                                                                            class: "pname path-link",
                                                                            onclick: move |e| {
                                                                                e.prevent_default();
                                                                                open_hit((cname.clone(), sp.clone()));
                                                                            },
                                                                            "{h.name}"
                                                                        }
                                                                        small { "{shash}" }
                                                                    }
                                                                }
                                                                td { "data-label": "System",
                                                                    if h.system.is_empty() {
                                                                        span { class: "mute", "—" }
                                                                    } else {
                                                                        span { class: "chip", "{h.system}" }
                                                                    }
                                                                }
                                                                td { "data-label": "NAR size", class: "num", "{format_bytes(h.nar_size_bytes)}" }
                                                                td { "data-label": "Pushed", class: "mute", "{fmt_when(Some(&h.created_at))}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                        LoadState::Idle => rsx! {},
                    }
                    div { class: "toolbar",
                        halo_plugin::kit::FilterField {
                    placeholder: "Filter caches…",
                    value: "{filter_q}",
                    on_filter: move |value| filter_q.set(value),
                }
                        if is_admin {
                            details { class: "reveal", open: active_tab == "new-cache",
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
                                                            let new_name = cache_name().trim().to_owned();
                                                            let req = CreateCacheReq { name: new_name.clone(), is_public: cache_public() };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.create_cache(&client, req).await {
                                                                    Ok(res) => {
                                                                        cache_name.set(String::new());
                                                                        st.reset_path_filters();
                                                                        st.reset_cache_substates();
                                                                        st.load_paths(&client, new_name.clone(), 1).await;
                                                                        store.set(st);
                                                                        selected_cache.set(Some(new_name));
                                                                        cache_subtab.set("paths".to_owned());
                                                                        on_flash.call(Flash::success(res.message));
                                                                    }
                                                                    Err(e) => {
                                                                        store.set(st);
                                                                        on_flash.call(Flash::error(e.message));
                                                                    }
                                                                }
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
                        if ov.caches.is_empty() {
                            halo_plugin::kit::EmptyState { icon: "database", title: "No caches yet", hint: if is_admin { "Create a cache to start storing build outputs." } else { "No caches are visible to your account." } }
                        } else {
                            halo_plugin::kit::EmptyState { icon: "search", title: "No matching caches", hint: "Try a different name or visibility filter." }
                        }
                    } else {
                        div { class: "cache-grid",
                            for c_item in shown {
                                {
                                    let share_pct = if total_bytes > 0 {
                                        ((c_item.total_size_bytes as f64 / total_bytes as f64) * 100.0).round().clamp(3.0, 100.0) as u64
                                    } else {
                                        0
                                    };
                                    let sub_url = format!("{PUBLIC_URL}/{}", c_item.name);
                                    let cname_open = c_item.name.clone();
                                    let cname_paths = c_item.name.clone();
                                    let cname_conn = c_item.name.clone();
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    rsx! {
                                        article { class: "cache-card open-row",
                                            div { class: "head",
                                                a {
                                                    class: "name row-target",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let cn = cname_open.clone();
                                                        let client = c1.clone();
                                                        {
                                                            let mut st = store.write();
                                                            if st.active_cache.as_deref() != Some(cn.as_str()) {
                                                                st.reset_path_filters();
                                                                st.reset_cache_substates();
                                                                st.paths = LoadState::Loading;
                                                            }
                                                            st.active_cache = Some(cn.clone());
                                                        }
                                                        selected_cache.set(Some(cn.clone()));
                                                        cache_subtab.set("paths".to_owned());
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_paths(&client, cn, 1).await;
                                                            let mut dst = store.write();
                                                            dst.active_cache = st.active_cache;
                                                            dst.path_page = st.path_page;
                                                            dst.paths = st.paths;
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
                                            if c_item.oci_count > 0 || c_item.artifact_count > 0 || c_item.lfs_count > 0 {
                                                div { class: "chips",
                                                    if c_item.oci_count > 0 {
                                                        span { class: "chip", "OCI: {c_item.oci_count}" }
                                                    }
                                                    if c_item.artifact_count > 0 {
                                                        span { class: "chip", "Artifacts: {c_item.artifact_count}" }
                                                    }
                                                    if c_item.release_count > 0 {
                                                        span { class: "chip", "Releases: {c_item.release_count}" }
                                                    }
                                                    if c_item.lfs_count > 0 {
                                                        span { class: "chip", "LFS: {c_item.lfs_count}" }
                                                    }
                                                }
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
                                                            {
                                                                let mut st = store.write();
                                                                if st.active_cache.as_deref() != Some(cn.as_str()) {
                                                                    st.reset_path_filters();
                                                                    st.reset_cache_substates();
                                                                    st.paths = LoadState::Loading;
                                                                }
                                                                st.active_cache = Some(cn.clone());
                                                            }
                                                            selected_cache.set(Some(cn.clone()));
                                                            cache_subtab.set("paths".to_owned());
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                st.load_paths(&client, cn, 1).await;
                                                                let mut dst = store.write();
                                                                dst.active_cache = st.active_cache;
                                                                dst.path_page = st.path_page;
                                                                dst.paths = st.paths;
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

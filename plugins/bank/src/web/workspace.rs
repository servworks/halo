//! Single-cache workspace with Paths, Pins, Connect, and Settings tabs.

use super::{ADMINS_ONLY, PUBLIC_URL, fmt_when, state_badge, store_path_parts};
use crate::protocol::{CacheSummary, CreateBankTokenReq, PathRetentionState, PutPinReq, SYSTEMS};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, CopyButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub(crate) fn CacheWorkspace(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    mut subtab: Signal<String>,
    is_admin: bool,
    on_close: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let active = subtab();
    let cname_tab = cache.name.clone();
    let t_tab = transport.clone();

    let mut tabs = vec![
        BandTab {
            id: "paths".to_owned(),
            label: "Paths".to_owned(),
            icon: "paths".to_owned(),
            count: Some(cache.path_count.to_string()),
            tone: StatusTone::None,
            active: active == "paths",
        },
        BandTab {
            id: "pins".to_owned(),
            label: "Pins".to_owned(),
            icon: "pin".to_owned(),
            count: Some(cache.pin_count.to_string()),
            tone: StatusTone::None,
            active: active == "pins",
        },
        BandTab {
            id: "connect".to_owned(),
            label: "Connect".to_owned(),
            icon: "push".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: active == "connect",
        },
    ];
    if is_admin {
        tabs.push(BandTab {
            id: "settings".to_owned(),
            label: "Settings".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: active == "settings",
        });
    }

    rsx! {
        PageBand {
            title: cache.name.clone(),
            icon: if cache.is_public { "public".to_owned() } else { "private".to_owned() },
            crumbs: vec![("caches".to_owned(), "Caches".to_owned())],
            on_crumb: move |_| on_close.call(()),
            summary: rsx! {
                Badge { label: if cache.is_public { "public" } else { "private" }, tone: if cache.is_public { StatusTone::Ok } else { StatusTone::None } }
                span { "{format_bytes(cache.total_size_bytes)} · {cache.path_count} paths · {cache.pin_count} pins · last push {fmt_when(cache.newest_push.as_deref())}" }
            },
            tabs,
            on_tab: move |t: String| {
                subtab.set(t.clone());
                if t == "paths" {
                    let cn = cname_tab.clone();
                    let client = t_tab.clone();
                    let need_load = {
                        let st = store.read();
                        st.active_cache.as_deref() != Some(cn.as_str())
                            || matches!(st.paths, LoadState::Idle | LoadState::Error(_))
                    };
                    if need_load {
                        {
                            let mut st = store.write();
                            if st.active_cache.as_deref() != Some(cn.as_str()) {
                                st.reset_path_filters();
                            }
                            st.active_cache = Some(cn.clone());
                            st.paths = LoadState::Loading;
                        }
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.load_paths(&client, cn, 1).await;
                            let mut dst = store.write();
                            dst.active_cache = st.active_cache;
                            dst.path_page = st.path_page;
                            dst.paths = st.paths;
                        });
                    }
                } else if t == "settings" && is_admin && !store.read().tokens.is_ready() {
                    let client = t_tab.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_tokens(&client).await;
                        store.write().tokens = st.tokens;
                    });
                }
            },
        }
        if active == "connect" {
            CacheConnectTab { cache: cache.clone() }
        } else if active == "pins" {
            CachePinsTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "settings" {
            if is_admin {
                CacheSettingsTab {
                    transport: transport.clone(),
                    store,
                    cache: cache.clone(),
                    on_deleted: on_close,
                    on_flash,
                }
            } else {
                div { class: "flash warn", "{ADMINS_ONLY}" }
            }
        } else {
            CachePathsTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        }
    }
}

#[component]
fn CachePathsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let mut search_input = use_signal(|| current.path_query.clone());
    let active_state = current
        .path_state_filter
        .clone()
        .unwrap_or_else(|| "all".to_owned());
    let active_sys = current.path_system_filter.clone().unwrap_or_default();

    let cname_effect = cache.name.clone();
    let t_effect = transport.clone();
    use_effect(move || {
        let cn = cname_effect.clone();
        let need = {
            let st = store.read();
            st.active_cache.as_deref() != Some(cn.as_str()) || matches!(st.paths, LoadState::Idle)
        };
        if need {
            {
                let mut st = store.write();
                if st.active_cache.as_deref() != Some(cn.as_str()) {
                    st.reset_path_filters();
                }
                st.active_cache = Some(cn.clone());
                st.paths = LoadState::Loading;
            }
            let client = t_effect.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_paths(&client, cn, 1).await;
                let mut dst = store.write();
                dst.active_cache = st.active_cache;
                dst.path_page = st.path_page;
                dst.paths = st.paths;
            });
        }
    });

    let trigger_search = {
        let client = transport.clone();
        let cn = cache.name.clone();
        move || {
            let q = search_input();
            let c = client.clone();
            let name = cn.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.path_query = q;
                st.load_paths(&c, name, 1).await;
                store.set(st);
            });
        }
    };

    let t_search_enter = trigger_search.clone();
    let t_search_click = trigger_search;

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input {
                    placeholder: "Search store paths or pin names…",
                    value: "{search_input}",
                    oninput: move |e| search_input.set(e.value()),
                    onkeydown: move |e| {
                        if e.key() == Key::Enter {
                            t_search_enter();
                        }
                    },
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    onclick: move |_| t_search_click(),
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }
        }
        match &current.paths {
            LoadState::Idle | LoadState::Loading => rsx! {
                div { class: "card mute", "Loading store paths…" }
            },
            LoadState::Error(err) => rsx! {
                div { class: "flash fail", "{err}" }
            },
            LoadState::Ready(list) => {
                let count_of = |k: &str| list.counts.get(k).copied().unwrap_or(0);
                let state_choices: Vec<(&str, &str, usize)> = if cache.pruned {
                    vec![
                        ("all", "All", count_of("all")),
                        ("pinned", "Pinned", count_of("pinned")),
                        ("needed", "Needed by pin", count_of("needed")),
                        ("unpinned", "GC-eligible", count_of("unpinned")),
                        ("new", "Fresh <24h", count_of("new")),
                    ]
                } else {
                    vec![
                        ("all", "All", count_of("all")),
                        ("pinned", "Pinned", count_of("pinned")),
                        ("needed", "Needed by pin", count_of("needed")),
                        ("kept", "Kept", count_of("kept")),
                    ]
                };

                let mut sys_choices: Vec<String> = vec![String::new()];
                for s in SYSTEMS {
                    if list.systems.iter().any(|x| x == s) {
                        sys_choices.push(s.to_owned());
                    }
                }
                for s in &list.systems {
                    if !sys_choices.contains(s) {
                        sys_choices.push(s.clone());
                    }
                }

                let note = if list.total_pages > 1 {
                    format!("{} found · page {} of {}", list.total, list.page, list.total_pages)
                } else {
                    format!("{} shown", list.total)
                };

                rsx! {
                    div { class: "filter-pills",
                        div { class: "filter-group",
                            for (key, label, cnt) in state_choices {
                                {
                                    let k = key.to_owned();
                                    let is_on = active_state == key;
                                    let c = transport.clone();
                                    let cn = cache.name.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if is_on { "fpill on" } else { "fpill" },
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let name = cn.clone();
                                                let next_state = if k == "all" { None } else { Some(k.clone()) };
                                                let q = search_input();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.path_state_filter = next_state;
                                                    st.path_query = q;
                                                    st.load_paths(&client, name, 1).await;
                                                    store.set(st);
                                                });
                                            },
                                            "{label} "
                                            b { "{cnt}" }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "filter-group end",
                            for sys in sys_choices {
                                {
                                    let s = sys.clone();
                                    let label = if s.is_empty() { "All systems".to_owned() } else { s.clone() };
                                    let is_on = active_sys == s;
                                    let c = transport.clone();
                                    let cn = cache.name.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if is_on { "fpill on" } else { "fpill" },
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let name = cn.clone();
                                                let next_sys = if s.is_empty() { None } else { Some(s.clone()) };
                                                let q = search_input();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.path_system_filter = next_sys;
                                                    st.path_query = q;
                                                    st.load_paths(&client, name, 1).await;
                                                    store.set(st);
                                                });
                                            },
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    section { class: "set",
                        h3 {
                            "Store paths"
                            span { class: "note", "{note}" }
                        }
                        div {
                            if list.items.is_empty() {
                                div { class: "empty", "No store paths match this filter." }
                            } else {
                                table {
                                    thead {
                                        tr {
                                            th { "Store path" }
                                            th { "Retention" }
                                            th { "System" }
                                            th { class: "num", "NAR size" }
                                            th { "Pushed" }
                                            if is_admin { th { "" } }
                                        }
                                    }
                                    tbody {
                                        for p in &list.items {
                                            {
                                                let (st_label, st_tone) = state_badge(p.state);
                                                let short_hash = &p.hash[..p.hash.len().min(14)];
                                                let locked = matches!(
                                                    p.state,
                                                    Some(PathRetentionState::Pinned | PathRetentionState::Needed)
                                                );
                                                let sp = p.store_path.clone();
                                                let cn = cache.name.clone();
                                                let c = transport.clone();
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
                                                        if is_admin {
                                                            td { class: "num",
                                                                if locked {
                                                                    span { class: "mute", title: "Protected by a pin", "locked" }
                                                                } else {
                                                                    ConfirmButton {
                                                                        label: "Delete".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c.clone();
                                                                            let cname = cn.clone();
                                                                            let path = sp.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.delete_path(&client, cname, path).await {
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
                    if list.total_pages > 1 {
                        {
                            let cur_page = list.page;
                            let total_pages = list.total_pages;
                            let c_prev = transport.clone();
                            let c_next = transport.clone();
                            let cn_prev = cache.name.clone();
                            let cn_next = cache.name.clone();
                            rsx! {
                                div { class: "pager",
                                    if cur_page > 1 {
                                        a {
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                let client = c_prev.clone();
                                                let name = cn_prev.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.load_paths(&client, name, cur_page - 1).await;
                                                    store.set(st);
                                                });
                                            },
                                            "← Newer"
                                        }
                                    } else {
                                        span {}
                                    }
                                    span { class: "mute", "page {cur_page} of {total_pages}" }
                                    if cur_page < total_pages {
                                        a {
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                let client = c_next.clone();
                                                let name = cn_next.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.load_paths(&client, name, cur_page + 1).await;
                                                    store.set(st);
                                                });
                                            },
                                            "Older →"
                                        }
                                    } else {
                                        span {}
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

#[component]
fn CachePinsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);

    let current = store.read().clone();
    let cache_pins: Vec<_> = current
        .overview
        .data()
        .map(|ov| {
            ov.pins
                .iter()
                .filter(|p| p.caches.iter().any(|c| c == &cache.name) || p.cache == cache.name)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        p { class: "mute",
            "Pins protect a build and its full closure from nightly cleanup. Machines read the Cachix-compatible feed at "
            code { "{PUBLIC_URL}/-/pins" }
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
                            div { class: "split-2",
                                div { class: "fields",
                                    label { "pin name" }
                                    input {
                                        placeholder: "e.g. eva-x86_64-linux",
                                        value: "{pin_name}",
                                        oninput: move |e| pin_name.set(e.value()),
                                    }
                                }
                                div { class: "fields",
                                    label { "store path" }
                                    input {
                                        placeholder: "/nix/store/...",
                                        value: "{pin_path}",
                                        oninput: move |e| pin_path.set(e.value()),
                                    }
                                }
                            }
                            div { class: "actions",
                                {
                                    let c = transport.clone();
                                    let cn = cache.name.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let req = PutPinReq {
                                                    cache: cn.clone(),
                                                    name: pin_name().trim().to_owned(),
                                                    store_path: pin_path().trim().to_owned(),
                                                };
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
        section { class: "set",
            h3 { "Pins in this cache" }
            div {
                if cache_pins.is_empty() {
                    div { class: "empty", "No pins target this cache yet." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "Pin" }
                                th { "Target" }
                                th { "Source" }
                                th { class: "num", "Closure" }
                                th { "Updated" }
                                if is_admin { th { "" } }
                            }
                        }
                        tbody {
                            for p in &cache_pins {
                                {
                                    let (short_name, short_hash) = store_path_parts(&p.store_path);
                                    let is_gh = p.source == "github";
                                    let src_label = if is_gh { "GitHub mirror" } else { "CI" };
                                    let src_tone = if is_gh { StatusTone::None } else { StatusTone::Ok };
                                    let pn = p.name.clone();
                                    let cn = cache.name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        tr {
                                            td { b { "{p.name}" } }
                                            td {
                                                div { class: "path-cell", title: "{p.store_path}",
                                                    span { class: "pname", "{short_name}" }
                                                    small { "{short_hash}" }
                                                }
                                            }
                                            td { Badge { label: src_label, tone: src_tone } }
                                            td { class: "num", "{p.closure_count} paths" }
                                            td { class: "mute", "{fmt_when(Some(&p.updated_at))}" }
                                            if is_admin {
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Unpin".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let cname = cn.clone();
                                                            let name = pn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_pin(&client, Some(cname), name).await {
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
}

#[component]
fn CacheConnectTab(cache: CacheSummary) -> Element {
    let sub_url = format!("{PUBLIC_URL}/{}", cache.name);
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
        "bank login home {PUBLIC_URL} <token>\nbank push home:{} ./result",
        cache.name
    );

    rsx! {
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
                    p { class: "mute", style: "margin:0", "Served over NetBird on {PUBLIC_URL}." }
                }
            }
        }
    }
}

#[component]
fn CacheSettingsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    on_deleted: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());
    let mut tok_validity = use_signal(|| "1y".to_owned());
    let mut confirm_name = use_signal(String::new);

    let current = store.read().clone();
    let scoped_tokens: Vec<_> = current
        .tokens
        .data()
        .map(|all| {
            all.iter()
                .filter(|t| t.cache == cache.name)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let fresh_scoped = current
        .last_created_token
        .as_ref()
        .filter(|t| t.cache == cache.name);

    let other_vis = if cache.is_public { "private" } else { "public" };

    rsx! {
        section { class: "set",
            h3 {
                "Scoped tokens"
                span { class: "note", "{scoped_tokens.len()} issued" }
            }
            div {
                if let Some(created) = fresh_scoped {
                    div { class: "token-banner",
                        b { "New token — copy now, it is never shown again" }
                        div { class: "cmd",
                            CopyButton { text: created.token.clone(), title: "Copy token".to_owned() }
                            pre { "{created.token}" }
                        }
                    }
                }
                div { class: "toolbar",
                    details { class: "reveal",
                        summary {
                            Icon { name: "key".to_owned(), size: 15 }
                            "Mint cache token"
                        }
                        div { class: "panel",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "subject" }
                                    input {
                                        placeholder: "e.g. ci-push",
                                        value: "{tok_sub}",
                                        oninput: move |e| tok_sub.set(e.value()),
                                    }
                                    label { "access" }
                                    select {
                                        value: "{tok_access}",
                                        onchange: move |e| tok_access.set(e.value()),
                                        option { value: "pull", "pull only" }
                                        option { value: "push", "pull and push" }
                                    }
                                    label { "validity" }
                                    select {
                                        value: "{tok_validity}",
                                        onchange: move |e| tok_validity.set(e.value()),
                                        option { value: "30d", "30 days" }
                                        option { value: "1y", "1 year" }
                                        option { value: "5y", "5 years" }
                                    }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        let cn = cache.name.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let sub = tok_sub().trim().to_owned();
                                                    let req = CreateBankTokenReq {
                                                        cache: cn.clone(),
                                                        sub: sub.clone(),
                                                        access: tok_access(),
                                                        validity: tok_validity(),
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.create_token(&client, req).await {
                                                            Ok(_) => {
                                                                tok_sub.set(String::new());
                                                                on_flash.call(Flash::success(format!("minted token for {sub}")));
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
                if scoped_tokens.is_empty() {
                    p { class: "mute", "No tokens minted yet." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "subject" }
                                th { "access" }
                                th { "validity" }
                                th { "issued" }
                                th { "by" }
                                th { "" }
                            }
                        }
                        tbody {
                            for t in &scoped_tokens {
                                {
                                    let tid = t.id.clone();
                                    let c = transport.clone();
                                    let by_text = if t.created_by.is_empty() { "—" } else { t.created_by.as_str() };
                                    let val_text = if t.validity.is_empty() { "—" } else { t.validity.as_str() };
                                    rsx! {
                                        tr {
                                            td { b { "{t.sub}" } }
                                            td { Badge { label: t.access.clone(), tone: if t.access.contains("push") { StatusTone::Ok } else { StatusTone::None } } }
                                            td { "{val_text}" }
                                            td { class: "mute", "{fmt_when(Some(&t.created_at))}" }
                                            td { class: "mute", "{by_text}" }
                                            td { class: "num",
                                                if !t.id.is_empty() && !t.revoked {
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
                                                } else if t.revoked {
                                                    Badge { label: "revoked", tone: StatusTone::Fail }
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

        section { class: "set",
            h3 { "Visibility" }
            div {
                p {
                    "Currently "
                    Badge { label: if cache.is_public { "public" } else { "private" }, tone: if cache.is_public { StatusTone::Ok } else { StatusTone::None } }
                    ". "
                    if cache.is_public {
                        "Anyone can pull store paths without a token."
                    } else {
                        "Pulling requires a valid pull token."
                    }
                }
                details { class: "reveal ghost",
                    summary {
                        Icon { name: other_vis.to_owned(), size: 15 }
                        "Switch to {other_vis}"
                    }
                    div { class: "panel",
                        div { class: "actions",
                            {
                                let c = transport.clone();
                                let cn = cache.name.clone();
                                let next_pub = !cache.is_public;
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "ghost",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let name = cn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.update_cache(&client, name, next_pub).await {
                                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Make {other_vis}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        section { class: "set",
            h3 { "Retention" }
            div {
                if cache.pruned {
                    p { class: "mute",
                        "Pruned nightly: unpinned builds older than 24h ({cache.unpinned_count} right now) are removed while pinned closures stay."
                    }
                    {
                        let c = transport.clone();
                        let cn = cache.name.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "danger small",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let name = cn.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.prune_unpinned(&client, Some(name)).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Prune unpinned builds now"
                            }
                        }
                    }
                } else {
                    p { class: "mute", "Permanent cache: nothing is ever pruned automatically." }
                }
            }
        }

        section { class: "set danger",
            h3 { "Danger zone" }
            div {
                p {
                    "Deleting "
                    b { "{cache.name}" }
                    " destroys its signing key and all store paths. Caches holding active pins cannot be deleted."
                }
                if cache.pin_count > 0 {
                    p { class: "mute",
                        "This cache currently holds {cache.pin_count} active pin(s); unpin them before deleting."
                    }
                }
                details { class: "reveal danger",
                    summary {
                        Icon { name: "trash".to_owned(), size: 15 }
                        "Delete cache"
                    }
                    div { class: "panel",
                        div { class: "stack",
                            div { class: "fields",
                                label { "confirm cache name" }
                                input {
                                    placeholder: "type {cache.name}",
                                    value: "{confirm_name}",
                                    oninput: move |e| confirm_name.set(e.value()),
                                }
                            }
                            div { class: "actions",
                                {
                                    let c = transport.clone();
                                    let cn = cache.name.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "danger",
                                            onclick: move |_| {
                                                let typed = confirm_name().trim().to_owned();
                                                if typed != cn {
                                                    on_flash.call(Flash::error("type the cache name exactly to delete it"));
                                                    return;
                                                }
                                                let client = c.clone();
                                                let name = cn.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_cache(&client, name).await {
                                                        Ok(res) => {
                                                            confirm_name.set(String::new());
                                                            store.set(st);
                                                            on_deleted.call(());
                                                            on_flash.call(Flash::success(res.message));
                                                        }
                                                        Err(e) => {
                                                            store.set(st);
                                                            on_flash.call(Flash::error(e.message));
                                                        }
                                                    }
                                                });
                                            },
                                            "Delete {cache.name}"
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

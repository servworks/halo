//! Single-cache workspace with Paths, Pins, OCI, Artifacts, Releases, LFS, Connect, and Settings tabs.

use super::assets::{
    CacheArtifactsTab, CacheLfsTab, CacheOciTab, CacheReleasesTab, PathDetailModal,
};
use super::{ADMINS_ONLY, PUBLIC_URL, fmt_when, state_badge, store_path_parts};
use crate::protocol::{
    CacheRetentionConfig, CacheSummary, CreateBankTokenReq, CreateUpstreamReq, PathRetentionState,
    PrewarmUpstreamReq, PutPinReq, SYSTEMS, UpdateCacheReq, UpdateUpstreamReq,
};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, ConfirmDialog, CopyButton, Icon, PageBand, SkeletonRows},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeSet;

#[component]
pub(crate) fn CacheWorkspace(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    active: String,
    on_tab: EventHandler<String>,
    mut inspect_path: Signal<Option<String>>,
    is_admin: bool,
    on_close: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let (active, section) = match active.as_str() {
        "settings:access" => ("settings", "access"),
        "settings:maintenance" => ("settings", "maintenance"),
        t @ ("settings" | "pins" | "connect" | "oci" | "artifacts" | "releases" | "lfs") => {
            (t, "general")
        }
        _ => ("paths", "general"),
    };
    let opt_count = |n: u64| (n > 0).then(|| n.to_string());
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
            id: "oci".to_owned(),
            label: "OCI".to_owned(),
            icon: "box".to_owned(),
            count: opt_count(cache.oci_count),
            tone: StatusTone::None,
            active: active == "oci",
        },
        BandTab {
            id: "artifacts".to_owned(),
            label: "Artifacts".to_owned(),
            icon: "file".to_owned(),
            count: opt_count(cache.artifact_count),
            tone: StatusTone::None,
            active: active == "artifacts",
        },
        BandTab {
            id: "releases".to_owned(),
            label: "Releases".to_owned(),
            icon: "tag".to_owned(),
            count: opt_count(cache.release_count),
            tone: StatusTone::None,
            active: active == "releases",
        },
        BandTab {
            id: "lfs".to_owned(),
            label: "LFS".to_owned(),
            icon: "drive".to_owned(),
            count: opt_count(cache.lfs_count),
            tone: StatusTone::None,
            active: active == "lfs",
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
            on_crumb: move |_| {
                inspect_path.set(None);
                on_close.call(());
            },
            summary: rsx! {
                Badge { label: if cache.is_public { "public" } else { "private" }, tone: if cache.is_public { StatusTone::Ok } else { StatusTone::None } }
                span { "{format_bytes(cache.total_size_bytes)} · {cache.path_count} paths · {cache.pin_count} pins · last push {fmt_when(cache.newest_push.as_deref())}" }
            },
            tabs,
            on_tab,
        }
        if active == "connect" {
            CacheConnectTab { cache: cache.clone() }
        } else if active == "pins" {
            CachePinsTab {
                inspect_path,
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "oci" {
            CacheOciTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "artifacts" {
            CacheArtifactsTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "releases" {
            CacheReleasesTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "lfs" {
            CacheLfsTab {
                transport: transport.clone(),
                store,
                cache: cache.clone(),
                is_admin,
                on_flash,
            }
        } else if active == "settings" {
            if is_admin {
                CacheSettingsTab {
                    section: section.to_owned(),
                    on_tab,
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
                inspect_path,
                is_admin,
                on_flash,
            }
        }
        PathDetailModal {
            transport: transport.clone(),
            store,
            cache: cache.clone(),
            inspect_path,
            is_admin,
            on_flash,
        }
    }
}

#[component]
fn CachePathsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    mut inspect_path: Signal<Option<String>>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let mut search_input = use_signal(|| current.path_query.clone());
    let mut selected_paths = use_signal(BTreeSet::<String>::new);
    let mut quick_pin_target = use_signal(|| Option::<(String, String)>::None);
    let mut quick_pin_name = use_signal(String::new);

    let active_state = current
        .path_state_filter
        .clone()
        .unwrap_or_else(|| "all".to_owned());
    let active_sys = current.path_system_filter.clone().unwrap_or_default();

    let mut revision = use_signal(|| 0u64);
    let cn = cache.name.clone();
    let client = transport.clone();
    let request = use_callback(move |page: usize| {
        selected_paths.write().clear();
        let cn = cn.clone();
        let client = client.clone();
        let version = *revision.peek() + 1;
        revision.set(version);
        let mut st = store.peek().clone();
        if !st.paths.is_ready() {
            store.write().paths = LoadState::Loading;
        }
        spawn(async move {
            st.load_paths(&client, cn.clone(), page).await;
            if version == revision() && store.peek().active_cache.as_ref() == Some(&cn) {
                let mut live = store.write();
                live.paths = st.paths;
                live.path_page = st.path_page;
            }
        });
    });
    use_future(move || async move {
        let page = store.peek().path_page.max(1);
        request.call(page);
    });
    let search = use_callback(move |_: ()| {
        store.write().path_query = search_input();
        request.call(1);
    });

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input {
                    r#type:"search",aria_label:"Search paths in this cache",placeholder: "Search store paths or pin names…",
                    value: "{search_input}",
                    oninput: move |e| search_input.set(e.value()),
                    onkeydown: move |e| {
                        if e.key() == Key::Enter {
                            search.call(());
                        }
                    },
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    aria_label:"Search paths",onclick: move |_| search.call(()),
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }
        }
        match &current.paths {
            LoadState::Idle | LoadState::Loading => rsx! {
                SkeletonRows { count: 6 }
            },
            LoadState::Error(err) => rsx! {
                div { class: "flash fail", "{err}" button{class:"ghost small",onclick:move |_|search.call(()),"Retry"} }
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

                let deletable_on_page: Vec<String> = list
                    .items
                    .iter()
                    .filter(|p| {
                        !matches!(
                            p.state,
                            Some(PathRetentionState::Pinned | PathRetentionState::Needed)
                        )
                    })
                    .map(|p| p.store_path.clone())
                    .collect();
                let mut sel_set = selected_paths();
                sel_set.retain(|p|deletable_on_page.contains(p));
                let all_deletable_selected = !deletable_on_page.is_empty()
                    && deletable_on_page.iter().all(|sp| sel_set.contains(sp));
                let sel_count = sel_set.len();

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
                                    rsx! {
                                        button {
                                            r#type:"button",aria_pressed:is_on,
                                            class:if is_on{"fpill on"}else{"fpill"},
                                            onclick:move |_|{
                                                store.write().path_state_filter=if k == "all" { None } else { Some(k.clone()) };
                                                search.call(());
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
                                    rsx! {
                                        button {
                                            r#type:"button",aria_pressed:is_on,
                                            class:if is_on{"fpill on"}else{"fpill"},
                                            onclick:move |_|{
                                                store.write().path_system_filter=if s.is_empty() { None } else { Some(s.clone()) };
                                                search.call(());
                                            },
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if is_admin && sel_count > 0 {
                        {
                            let visible_selection=sel_set.clone();
                            let c_bulk = transport.clone();
                            let cn_bulk = cache.name.clone();
                            rsx! {
                                div { class: "bulk-bar",
                                    span { b { "{sel_count}" } " path(s) selected" }
                                    div { class: "row-actions",
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| selected_paths.write().clear(),
                                            "Clear"
                                        }
                                        ConfirmButton {
                                            label: format!("Delete {sel_count} selected"),
                                            on_confirm: move |_| {
                                                let client = c_bulk.clone();
                                                let cname = cn_bulk.clone();
                                                let chosen: Vec<String> = visible_selection.clone().into_iter().collect();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.bulk_delete_paths(&client, cname, chosen).await {
                                                        Ok(res) => {
                                                            selected_paths.write().clear();
                                                            on_flash.call(Flash::success(res.message));
                                                        }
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
                    section { class: "set",
                        h3 {
                            "Store paths"
                            span { class: "note", "{note}" }
                        }
                        div {
                            if list.items.is_empty() {
                                div { class: "empty", "No store paths match this filter." }
                            } else {
                                table { class: "record-table selectable",
                                    thead {
                                        tr {
                                            if is_admin {
                                                th { class: "checkbox-cell",
                                                    label {
                                                        input {
                                                            r#type: "checkbox",
                                                            title: "Select all deletable paths on page",
                                                            checked: all_deletable_selected,
                                                            disabled: deletable_on_page.is_empty(),
                                                            onchange: move |e| {
                                                                let mut set = selected_paths.write();
                                                                if e.checked() {
                                                                    for sp in &deletable_on_page {
                                                                        set.insert(sp.clone());
                                                                    }
                                                                } else {
                                                                    for sp in &deletable_on_page {
                                                                        set.remove(sp);
                                                                    }
                                                                }
                                                            },
                                                        }
                                                        span { "Select all deletable paths" }
                                                    }
                                                }
                                            }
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
                                                let is_checked = sel_set.contains(&p.store_path);
                                                let sp_chk = p.store_path.clone();
                                                let sp_open = p.store_path.clone();
                                                let sp_pin = p.store_path.clone();
                                                let default_pin = if !p.system.is_empty() {
                                                    format!("{}-{}", p.name, p.system)
                                                } else {
                                                    p.name.clone()
                                                };
                                                let sp_del = p.store_path.clone();
                                                let cn = cache.name.clone();
                                                let cn_pin = cache.name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    tr { class: "open-row",
                                                        if is_admin {
                                                            td { "data-label": "Select", class: "checkbox-cell",
                                                                if !locked {
                                                                    input {
                                                                        r#type: "checkbox",
                                                                        aria_label: "Select {p.name}",
                                                                        checked: is_checked,
                                                                        onchange: move |e| {
                                                                            let mut set = selected_paths.write();
                                                                            if e.checked() {
                                                                                set.insert(sp_chk.clone());
                                                                            } else {
                                                                                set.remove(&sp_chk);
                                                                            }
                                                                        },
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        td { "data-label": "Store path",
                                                            div { class: "path-cell", title: "{p.store_path}",
                                                                a {
                                                                    href: "#",
                                                                    class: "pname path-link row-target",
                                                                    onclick: move |e| {
                                                                        e.prevent_default();
                                                                        inspect_path.set(Some(sp_open.clone()));
                                                                    },
                                                                    "{p.name}"
                                                                }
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
                                                        td { "data-label": "Retention", Badge { label: st_label, tone: st_tone } }
                                                        td { "data-label": "System",
                                                            if p.system.is_empty() {
                                                                span { class: "mute", "—" }
                                                            } else {
                                                                span { class: "chip", "{p.system}" }
                                                            }
                                                        }
                                                        td { "data-label": "NAR size", class: "num", "{format_bytes(p.nar_size_bytes)}" }
                                                        td { "data-label": "Pushed", class: "mute", "{fmt_when(Some(&p.created_at))}" }
                                                        if is_admin {
                                                            td { "data-label": "", class: "num",
                                                                div { class: "row-actions",
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "iconbtn",
                                                                        title: "Quick pin this path",
                                                                        onclick: move |_| {
                                                                            quick_pin_name.set(default_pin.clone());
                                                                            quick_pin_target.set(Some((sp_pin.clone(), cn_pin.clone())));
                                                                        },
                                                                        Icon { name: "pin".to_owned(), size: 14 }
                                                                    }
                                                                    if locked {
                                                                        span { class: "mute", title: "Protected by a pin", "locked" }
                                                                    } else {
                                                                        ConfirmButton {
                                                                            label: "Delete".to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c.clone();
                                                                                let cname = cn.clone();
                                                                                let path = sp_del.clone();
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
                    }
                    if list.total_pages > 1 {
                        {
                            let cur_page = list.page;
                            let total_pages = list.total_pages;
                            rsx! {
                                div { class: "pager",
                                    if cur_page > 1 {
                                        a {
                                            class: "btn small ghost",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                request.call(cur_page - 1);
                                            },
                                            "← Newer"
                                        }
                                    } else {
                                        span {}
                                    }
                                    span { class: "mute", "page {cur_page} of {total_pages}" }
                                    if cur_page < total_pages {
                                        a {
                                            class: "btn small ghost",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                request.call(cur_page + 1);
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
        if let Some((qp_sp, qp_cache)) = quick_pin_target() {
            halo_plugin::kit::ModalLayer {
                label: "Quick pin",
                on_close: move |_| quick_pin_target.set(None),
                div {
                    class: "modal-card",
                    onclick: move |e| e.stop_propagation(),
                    div { class: "modal-head",
                        div { class: "modal-title-group",
                            Icon { name: "pin".to_owned(), size: 16 }
                            strong { "Quick Pin" }
                        }
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| quick_pin_target.set(None),
                            "Close"
                        }
                    }
                    div { class: "fields", style: "margin-top: 10px;",
                        label { "cache" }
                        code { "{qp_cache}" }
                        label { "store path" }
                        code { style: "overflow-wrap: anywhere;", "{qp_sp}" }
                        label { "pin name" }
                        input {
                            value: "{quick_pin_name}",
                            placeholder: "e.g. eva-x86_64-linux",
                            oninput: move |e| quick_pin_name.set(e.value()),
                        }
                    }
                    div { class: "actions", style: "justify-content: flex-end; margin-top: 14px;",
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| quick_pin_target.set(None),
                            "Cancel"
                        }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = PutPinReq {
                                            cache: qp_cache.clone(),
                                            name: quick_pin_name().trim().to_owned(),
                                            store_path: qp_sp.clone(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.put_pin(&client, req).await {
                                                Ok(res) => {
                                                    quick_pin_target.set(None);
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

#[component]
fn CachePinsTab(
    mut inspect_path: Signal<Option<String>>,
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);

    let current = store.read().clone();
    let mut query = use_signal(String::new);
    let search = query().trim().to_lowercase();
    let cache_pins: Vec<_> = current
        .overview
        .data()
        .map(|ov| {
            ov.pins
                .iter()
                .filter(|p| p.caches.iter().any(|c| c == &cache.name) || p.cache == cache.name)
                .filter(|p| super::matches_pin(p, &search))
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
        div { class: "toolbar",
            halo_plugin::kit::FilterField{placeholder:"Filter pins by name, path or author…",value:query(),on_filter:move|q|query.set(q)}
            if is_admin {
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
            h3 { "Pins in this cache" span{class:"note","{cache_pins.len()} shown"} }
            div {
                if cache_pins.is_empty() {
                    div { class: "empty", if search.is_empty(){"No pins target this cache yet."}else{"No matching pins."} }
                } else {
                    table { class: "record-table",
                        thead {
                            tr {
                                th { "Pin" }
                                th { "Target" }
                                th { "Source" }
                                th { class: "num", "Closure" }
                                th { "Updated" }
                                th { "By" }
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
                                    let target=p.store_path.clone();
                                    let cn = cache.name.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        tr { class: "open-row",
                                            td { "data-label": "Pin", b { "{p.name}" } }
                                            td { "data-label": "Target",
                                                div { class: "path-cell", title: "{p.store_path}",
                                                    a{class:"pname path-link row-target",href:"#",onclick:move|e|{e.prevent_default();inspect_path.set(Some(target.clone()));},"{short_name}"}
                                                    small { "{short_hash}" }
                                                }
                                            }
                                            td { "data-label": "Source", Badge { label: src_label, tone: src_tone } }
                                            td { "data-label": "Closure", class: "num", "{super::closure_label(p.closure_count)}" }
                                            td { "data-label": "Updated", class: "mute", "{fmt_when(Some(&p.updated_at))}" }
                                            td { "data-label": "By", class: "mute", "{p.updated_by.as_deref().unwrap_or(\"—\")}" }
                                            if is_admin {
                                                td { "data-label": "", class: "num",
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
    let host = PUBLIC_URL
        .trim_start_matches("https://")
        .trim_start_matches("http://");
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
    let oci_snippet = format!(
        "docker login {host} -u token -p <token>\ndocker tag myimage:latest {host}/{}/app:latest\ndocker push {host}/{}/app:latest",
        cache.name, cache.name
    );
    let lfs_snippet = format!(
        "git config lfs.url {PUBLIC_URL}/{}/lfs/<owner>/<repo>\ngit lfs push --all origin",
        cache.name
    );
    let artifacts_snippet = format!(
        "bank artifact push home:{} tools/app.tar.zst ./app.tar.zst --immutable\nbank release push home:{} owner/repo v1.0.0 ./app.tar.zst --latest",
        cache.name, cache.name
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
                div { class: "ch", b { "Push Nix builds" } span { class: "mute", "bank CLI" } }
                div { class: "cb",
                    div { class: "cmd", CopyButton { text: push_snippet.clone(), title: "Copy snippet".to_owned() } pre { "{push_snippet}" } }
                    p { class: "mute", style: "margin:0", "Served over NetBird on {PUBLIC_URL}." }
                }
            }
            div { class: "cmd-card",
                div { class: "ch", b { "OCI Registry" } span { class: "mute", "docker / skopeo / oras" } }
                div { class: "cb", div { class: "cmd", CopyButton { text: oci_snippet.clone(), title: "Copy OCI commands".to_owned() } pre { "{oci_snippet}" } } }
            }
            div { class: "cmd-card",
                div { class: "ch", b { "Git LFS" } span { class: "mute", "git-lfs batch v1" } }
                div { class: "cb", div { class: "cmd", CopyButton { text: lfs_snippet.clone(), title: "Copy LFS commands".to_owned() } pre { "{lfs_snippet}" } } }
            }
            div { class: "cmd-card",
                div { class: "ch", b { "Artifacts & Releases" } span { class: "mute", "bank artifact / release" } }
                div { class: "cb", div { class: "cmd", CopyButton { text: artifacts_snippet.clone(), title: "Copy artifact/release commands".to_owned() } pre { "{artifacts_snippet}" } } }
            }
        }
    }
}

#[component]
fn CacheSettingsTab(
    section: String,
    on_tab: EventHandler<String>,
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    on_deleted: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());
    let mut tok_validity = use_signal(|| "1y".to_owned());
    let mut tok_alg = use_signal(String::new);
    let mut confirm_name = use_signal(String::new);
    let mut rotate_dialog_open = use_signal(|| false);

    let mut cfg_loaded_for = use_signal(String::new);
    let mut cfg_synced_for = use_signal(String::new);
    let mut cfg_priority = use_signal(|| "41".to_owned());
    let mut cfg_store_dir = use_signal(|| "/nix/store".to_owned());
    let mut cfg_upstreams = use_signal(Vec::<String>::new);
    let mut new_upstream = use_signal(String::new);
    let mut cfg_ret_mode = use_signal(|| "global".to_owned());
    let mut cfg_ret_days = use_signal(|| "30".to_owned());
    let mut cfg_quota_gib = use_signal(String::new);
    let mut up_url = use_signal(String::new);
    let mut up_keys = use_signal(String::new);
    let mut up_priority = use_signal(|| "40".to_owned());
    let mut up_mode = use_signal(|| "pull_through".to_owned());
    let mut prewarm_paths = use_signal(String::new);
    let mut prewarm_closure = use_signal(|| true);

    let cname_load = cache.name.clone();
    let t_load = transport.clone();
    use_effect(move || {
        if cfg_loaded_for() != cname_load {
            cfg_loaded_for.set(cname_load.clone());
            cfg_synced_for.set(String::new());
            let client = t_load.clone();
            let cn = cname_load.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_cache_config(&client, cn.clone()).await;
                st.load_upstreams(&client, cn).await;
                let mut live = store.write();
                live.cache_config = st.cache_config;
                live.upstreams = st.upstreams;
            });
        }
    });

    let current = store.read().clone();
    if let LoadState::Ready(cfg) = &current.cache_config
        && cfg_synced_for() != cache.name
    {
        cfg_synced_for.set(cache.name.clone());
        cfg_priority.set(cfg.priority.to_string());
        cfg_store_dir.set(if cfg.store_dir.is_empty() {
            "/nix/store".to_owned()
        } else {
            cfg.store_dir.clone()
        });
        cfg_upstreams.set(cfg.upstream_cache_key_names.clone());
        cfg_quota_gib.set(
            cfg.quota_bytes
                .map(|b| format!("{:.2}", b as f64 / 1_073_741_824.0))
                .unwrap_or_default(),
        );
        match &cfg.retention_period {
            Some(CacheRetentionConfig::Period(0)) => {
                cfg_ret_mode.set("never".to_owned());
            }
            Some(CacheRetentionConfig::Period(secs)) => {
                cfg_ret_mode.set("custom".to_owned());
                let days = (*secs as f64 / 86_400.0).round().max(1.0) as u32;
                cfg_ret_days.set(days.to_string());
            }
            _ => {
                cfg_ret_mode.set("global".to_owned());
            }
        }
    }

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
        div{class:"filter-pills",role:"group",aria_label:"Cache settings",
            div{class:"filter-group",
                for (id,label) in [("general","General"),("access","Keys & tokens"),("maintenance","Maintenance")]{
                    button{
                        r#type:"button",aria_pressed:section==id,
                        class:if section==id{"fpill on"}else{"fpill"},
                        onclick:move |_|on_tab.call(if id=="general"{"settings".into()}else{format!("settings:{id}")}),
                        "{label}"
                    }
                }
            }
        }
        if section == "general" {
            section { class: "set",
                h3 { "Cache configuration" }
                div {
                    match &current.cache_config {
                        LoadState::Loading | LoadState::Idle => rsx! { SkeletonRows { count: 3 } },
                        LoadState::Error(err) => rsx! { div { class: "flash warn", "Could not load configuration: {err}" } },
                        LoadState::Ready(_) => rsx! {
                            div { class: "stack",
                                div { class: "fields",
                                    label { "priority" }
                                    input {
                                        r#type: "number",
                                        value: "{cfg_priority}",
                                        oninput: move |e| cfg_priority.set(e.value()),
                                    }
                                    label { "store dir" }
                                    input {
                                        value: "{cfg_store_dir}",
                                        placeholder: "/nix/store",
                                        oninput: move |e| cfg_store_dir.set(e.value()),
                                    }
                                    label { "upstream cache keys" }
                                    div { class: "tag-editor",
                                        div { class: "tag-chips",
                                            for key in cfg_upstreams() {
                                                {
                                                    let k_rem = key.clone();
                                                    rsx! {
                                                        span { class: "chip tag-chip",
                                                            "{key}"
                                                            button {
                                                                r#type: "button",
                                                                class: "chip-x",
                                                                title: "Remove upstream key",
                                                                onclick: move |_| {
                                                                    cfg_upstreams.write().retain(|x| x != &k_rem);
                                                                },
                                                                "×"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "joined", style: "margin-top: 6px;",
                                            input {
                                                placeholder: "Add key name (e.g. cache.nixos.org-1)",
                                                value: "{new_upstream}",
                                                oninput: move |e| new_upstream.set(e.value()),
                                            }
                                            button {
                                                r#type: "button",
                                                class: "ghost",
                                                onclick: move |_| {
                                                    let v = new_upstream().trim().to_owned();
                                                    if !v.is_empty() && !cfg_upstreams().contains(&v) {
                                                        cfg_upstreams.write().push(v);
                                                        new_upstream.set(String::new());
                                                    }
                                                },
                                                "Add"
                                            }
                                        }
                                    }
                                    label { "retention period" }
                                    div { class: "ret-row",
                                        select {
                                            value: "{cfg_ret_mode}",
                                            onchange: move |e| cfg_ret_mode.set(e.value()),
                                            option { value: "global", "Global default" }
                                            option { value: "never", "Never expire (0)" }
                                            option { value: "custom", "Custom (days)" }
                                        }
                                        if cfg_ret_mode() == "custom" {
                                            input {
                                                r#type: "number",
                                                min: "1",
                                                style: "max-width: 110px;",
                                                value: "{cfg_ret_days}",
                                                oninput: move |e| cfg_ret_days.set(e.value()),
                                            }
                                            span { class: "mute", "days" }
                                        }
                                    }
                                    label { "quota (GiB)" }
                                    input {
                                        placeholder: "unlimited (leave empty)",
                                        value: "{cfg_quota_gib}",
                                        oninput: move |e| cfg_quota_gib.set(e.value()),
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
                                                    let Ok(prio) = cfg_priority().trim().parse::<i32>() else {
                                                        on_flash.call(Flash::error("priority must be an integer"));
                                                        return;
                                                    };
                                                    let quota_raw = cfg_quota_gib().trim().to_owned();
                                                    let quota_bytes = if quota_raw.is_empty() {
                                                        Some(None)
                                                    } else if let Ok(gib) = quota_raw.parse::<f64>()
                                                        && gib >= 0.0
                                                    {
                                                        Some(Some((gib * 1_073_741_824.0).round() as u64))
                                                    } else {
                                                        on_flash.call(Flash::error("quota must be a non-negative number (GiB)"));
                                                        return;
                                                    };
                                                    let retention = match cfg_ret_mode().as_str() {
                                                        "never" => CacheRetentionConfig::Period(0),
                                                        "custom" => {
                                                            let days = cfg_ret_days().trim().parse::<u32>().unwrap_or(30).max(1);
                                                            CacheRetentionConfig::Period(days.saturating_mul(86_400))
                                                        }
                                                        _ => CacheRetentionConfig::Global,
                                                    };
                                                    let req = UpdateCacheReq {
                                                        priority: Some(prio),
                                                        store_dir: Some(cfg_store_dir().trim().to_owned()),
                                                        upstream_cache_key_names: Some(cfg_upstreams()),
                                                        retention_period: Some(retention),
                                                        quota_bytes,
                                                        ..UpdateCacheReq::default()
                                                    };
                                                    let client = c.clone();
                                                    let name = cn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.configure_cache(&client, name.clone(), req).await {
                                                            Ok(res) => {
                                                                cfg_synced_for.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save configuration"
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
                h3 { "Pull-through upstreams" }
                div {
                    div { class: "toolbar",
                        details { class: "reveal",
                            summary {
                                Icon { name: "plus".to_owned(), size: 15 }
                                "Add upstream"
                            }
                            div { class: "panel",
                                div { class: "stack",
                                    div { class: "fields",
                                        label { "URL" }
                                        input {
                                            placeholder: "https://cache.nixos.org",
                                            value: "{up_url}",
                                            oninput: move |e| up_url.set(e.value()),
                                        }
                                        label { "public keys (comma-separated)" }
                                        input {
                                            placeholder: "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY=",
                                            value: "{up_keys}",
                                            oninput: move |e| up_keys.set(e.value()),
                                        }
                                        label { "priority" }
                                        input {
                                            r#type: "number",
                                            value: "{up_priority}",
                                            oninput: move |e| up_priority.set(e.value()),
                                        }
                                        label { "mode" }
                                        select {
                                            value: "{up_mode}",
                                            onchange: move |e| up_mode.set(e.value()),
                                            option { value: "pull_through", "pull_through" }
                                            option { value: "mirror", "mirror" }
                                            option { value: "prewarm_only", "prewarm_only" }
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
                                                        let keys: Vec<String> = up_keys()
                                                            .split(',')
                                                            .map(|s| s.trim().to_owned())
                                                            .filter(|s| !s.is_empty())
                                                            .collect();
                                                        let req = CreateUpstreamReq {
                                                            url: up_url().trim().to_owned(),
                                                            public_keys: keys,
                                                            priority: up_priority().trim().parse::<i32>().ok(),
                                                            enabled: Some(true),
                                                            pull_through: Some(up_mode() != "prewarm_only"),
                                                            mirror_mode: Some(up_mode()),
                                                        };
                                                        let client = c.clone();
                                                        let name = cn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.create_upstream(&client, name, req).await {
                                                                Ok(_) => {
                                                                    up_url.set(String::new());
                                                                    up_keys.set(String::new());
                                                                    on_flash.call(Flash::success("upstream added"));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Add upstream"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    match &current.upstreams {
                        LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 2 } },
                        LoadState::Error(err) => rsx! { div { class: "flash warn", "{err}" } },
                        LoadState::Ready(list) if list.is_empty() => rsx! {
                            p { class: "mute", "No pull-through upstreams configured for this cache." }
                        },
                        LoadState::Ready(list) => rsx! {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "URL" }
                                        th { "Mode" }
                                        th { class: "num", "Priority" }
                                        th { "Hits / Miss / Err" }
                                        th { "Status" }
                                        th { "" }
                                    }
                                }
                                tbody {
                                    for u in list {
                                        {
                                            let uid = u.id;
                                            let next_en = !u.enabled;
                                            let c_tog = transport.clone();
                                            let cn_tog = cache.name.clone();
                                            let c_del = transport.clone();
                                            let cn_del = cache.name.clone();
                                            let c_pre = transport.clone();
                                            let cn_pre = cache.name.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "URL", code { "{u.url}" } }
                                                    td { "data-label": "Mode", Badge { label: u.mirror_mode.clone(), tone: StatusTone::None } }
                                                    td { "data-label": "Priority", class: "num", "{u.priority}" }
                                                    td { "data-label": "Stats", "{u.hits} / {u.misses} / {u.errors}" }
                                                    td { "data-label": "Status",
                                                        Badge {
                                                            label: if u.enabled { "enabled" } else { "disabled" },
                                                            tone: if u.enabled { StatusTone::Ok } else { StatusTone::Warn },
                                                        }
                                                    }
                                                    td { "data-label": "", class: "num",
                                                        div { class: "row-actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    let client = c_tog.clone();
                                                                    let name = cn_tog.clone();
                                                                    let req = UpdateUpstreamReq {
                                                                        enabled: Some(next_en),
                                                                        ..UpdateUpstreamReq::default()
                                                                    };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.update_upstream(&client, name, uid, req).await {
                                                                            Ok(_) => on_flash.call(Flash::success("upstream updated")),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                if u.enabled { "Disable" } else { "Enable" }
                                                            }
                                                            if u.enabled {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let paths: Vec<String> = prewarm_paths()
                                                                            .split_whitespace()
                                                                            .map(str::to_owned)
                                                                            .collect();
                                                                        if paths.is_empty() {
                                                                            on_flash.call(Flash::error("enter store paths below to prewarm"));
                                                                            return;
                                                                        }
                                                                        let client = c_pre.clone();
                                                                        let name = cn_pre.clone();
                                                                        let req = PrewarmUpstreamReq {
                                                                            store_paths: paths,
                                                                            include_closure: prewarm_closure(),
                                                                        };
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.prewarm_upstream(&client, name, uid, req).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Prewarm"
                                                                }
                                                            }
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c_del.clone();
                                                                    let name = cn_del.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_upstream(&client, name, uid).await {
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
                            div { class: "fields", style: "margin-top: 10px;",
                                label { "prewarm store paths (space-separated)" }
                                input {
                                    placeholder: "/nix/store/...",
                                    value: "{prewarm_paths}",
                                    oninput: move |e| prewarm_paths.set(e.value()),
                                }
                                label { style: "display:inline-flex;align-items:center;gap:8px;",
                                    input {
                                        r#type: "checkbox",
                                        checked: prewarm_closure(),
                                        onchange: move |e| prewarm_closure.set(e.checked()),
                                    }
                                    span { "Include transitive closure" }
                                }
                            }
                        }
                    }
                }
            }

        } else if section == "access" {
            section { class: "set",
                h3 { "Signing keypair" }
                div {
                    div { class: "key", style: "margin-bottom: 12px;",
                        span { class: "mute", "Current public key" }
                        code { "{cache.public_key}" }
                        CopyButton { text: cache.public_key.clone(), title: "Copy public key".to_owned() }
                    }
                    p { class: "mute",
                        "Rotating generates a brand-new Ed25519 signing keypair on the server. Existing clients must update their "
                        code { "extra-trusted-public-keys" }
                        " before trusting newly signed NARs."
                    }
                    button {
                        r#type: "button",
                        class: "danger small",
                        onclick: move |_| rotate_dialog_open.set(true),
                        Icon { name: "key".to_owned(), size: 14 }
                        "Rotate signing keypair…"
                    }
                }
            }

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
                                            option { value: "delete", "pull, push, and delete" }
                                            option { value: "admin", "full admin" }
                                        }
                                        label { "algorithm" }
                                        select {
                                            value: "{tok_alg}",
                                            onchange: move |e| tok_alg.set(e.value()),
                                            option { value: "", "Server default" }
                                            option { value: "hs512", "HS512 (HMAC-SHA512)" }
                                            option { value: "mldsa65", "ML-DSA-65 (Post-Quantum)" }
                                        }
                                        label { "validity" }
                                        input {
                                            placeholder: "e.g. 12h, 30d, 1y, 5y",
                                            value: "{tok_validity}",
                                            oninput: move |e| tok_validity.set(e.value()),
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
                                                        let alg_val = tok_alg();
                                                        let req = CreateBankTokenReq {
                                                            cache: cn.clone(),
                                                            sub: sub.clone(),
                                                            access: tok_access(),
                                                            validity: tok_validity().trim().to_owned(),
                                                            alg: (!alg_val.is_empty()).then_some(alg_val),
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
                    if let LoadState::Error(err)=&current.tokens{div{class:"flash fail","{err}"}} else if current.tokens.data().is_none(){SkeletonRows{count:2}} else if scoped_tokens.is_empty() {
                        p { class: "mute", "No tokens minted yet." }
                    } else {
                        table { class: "record-table",
                            thead {
                                tr {
                                    th { "subject" }
                                    th { "access" }
                                    th { "validity" }
                                    th { "issued" }
                                    th { "expires" }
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
                                        let tone = if t.access == "admin" {
                                            StatusTone::Warn
                                        } else if t.access.contains("push") {
                                            StatusTone::Ok
                                        } else {
                                            StatusTone::None
                                        };
                                        rsx! {
                                            tr {
                                                td { "data-label": "Subject", b { "{t.sub}" } }
                                                td { "data-label": "Access", Badge { label: t.access.clone(), tone } }
                                                td { "data-label": "Validity", "{val_text}" }
                                                td { "data-label": "Issued", class: "mute", "{fmt_when(Some(&t.created_at))}" }
                                                td { "data-label": "Expires", class: "mute", "{fmt_when(t.expires_at.as_deref())}" }
                                                td { "data-label": "By", class: "mute", "{by_text}" }
                                                td { "data-label": "", class: "num",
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

        } else {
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
                                    label { r#for: "confirm-cache-name", "Confirm cache name" }
                                    input {
                                        id: "confirm-cache-name",
                                        disabled: cache.pin_count > 0,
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
                                                disabled: cache.pin_count > 0 || confirm_name().trim() != cache.name,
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
        {
            let c_rot = transport.clone();
            let cn_rot = cache.name.clone();
            rsx! {
                ConfirmDialog {
                    open: rotate_dialog_open(),
                    title: format!("Rotate signing keypair for {}?", cache.name),
                    message: "This replaces the cache's Ed25519 signing keypair with a freshly generated one. Clients must trust the new public key to pull newly signed paths.".to_owned(),
                    confirm_phrase: Some(cache.name.clone()),
                    confirm_label: "Rotate keypair".to_owned(),
                    on_cancel: move |_| rotate_dialog_open.set(false),
                    on_confirm: move |_| {
                        rotate_dialog_open.set(false);
                        let client = c_rot.clone();
                        let name = cn_rot.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            let req = UpdateCacheReq {
                                rotate_keypair: true,
                                ..UpdateCacheReq::default()
                            };
                            match st.configure_cache(&client, name, req).await {
                                Ok(res) => {
                                    cfg_synced_for.set(String::new());
                                    on_flash.call(Flash::success(res.message));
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

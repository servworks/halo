//! Global Pins, Global Tokens, and Maintenance / GC views for `bank`.

use super::{ADMINS_ONLY, PUBLIC_URL, fmt_when, store_path_parts};
use crate::protocol::{CreateBankTokenReq, PutPinReq};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{bar_state, format_bytes, format_count};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand, StatusDot, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub(crate) fn GlobalPinsPage(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    on_open_cache_pins: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut cache_filter = use_signal(String::new);
    let mut source_filter = use_signal(String::new);
    let mut pin_cache = use_signal(|| "packages".to_owned());
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);

    let current = store.read().clone();
    let cache_names: Vec<String> = current
        .overview
        .data()
        .map(|ov| ov.caches.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();

    let cf = cache_filter();
    let sf = source_filter();
    let filtered_pins: Vec<_> = current
        .overview
        .data()
        .map(|ov| {
            ov.pins
                .iter()
                .filter(|p| {
                    let matches_cache = cf.is_empty()
                        || p.caches.iter().any(|c| c == &cf)
                        || (p.caches.is_empty() && p.cache == cf);
                    let src = if p.source.is_empty() {
                        "api"
                    } else {
                        p.source.as_str()
                    };
                    let matches_src = sf.is_empty() || src == sf;
                    matches_cache && matches_src
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        PageBand {
            title: "Pins".to_owned(),
            icon: "pin".to_owned(),
            summary: rsx! {
                span { "{filtered_pins.len()} pins · JSON feed at " code { "{PUBLIC_URL}/-/pins" } }
            },
        }
        div { class: "filter-pills",
            div { class: "filter-group",
                button {
                    r#type: "button",
                    class: if cf.is_empty() { "fpill on" } else { "fpill" },
                    onclick: move |_| cache_filter.set(String::new()),
                    "All caches"
                }
                for cname in &cache_names {
                    {
                        let c = cname.clone();
                        let on = cf == *cname;
                        rsx! {
                            button {
                                r#type: "button",
                                class: if on { "fpill on" } else { "fpill" },
                                onclick: move |_| cache_filter.set(c.clone()),
                                "{cname}"
                            }
                        }
                    }
                }
            }
            div { class: "filter-group end",
                for (val, label) in [("", "All sources"), ("api", "CI API"), ("github", "GitHub mirror")] {
                    {
                        let v = val.to_owned();
                        let on = sf == val;
                        rsx! {
                            button {
                                r#type: "button",
                                class: if on { "fpill on" } else { "fpill" },
                                onclick: move |_| source_filter.set(v.clone()),
                                "{label}"
                            }
                        }
                    }
                }
            }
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
                                if cache_names.is_empty() {
                                    input { value: "{pin_cache}", oninput: move |e| pin_cache.set(e.value()) }
                                } else {
                                    select {
                                        value: "{pin_cache}",
                                        onchange: move |e| pin_cache.set(e.value()),
                                        for cn in &cache_names {
                                            option { value: "{cn}", "{cn}" }
                                        }
                                    }
                                }
                                label { "pin name" }
                                input { placeholder: "e.g. eva-x86_64-linux", value: "{pin_name}", oninput: move |e| pin_name.set(e.value()) }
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
                                                let chosen_cache = if !cache_names.is_empty() && !cache_names.contains(&pin_cache()) {
                                                    cache_names[0].clone()
                                                } else {
                                                    pin_cache()
                                                };
                                                let req = PutPinReq {
                                                    cache: chosen_cache,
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
            h3 { "All pins" }
            div {
                if filtered_pins.is_empty() {
                    div { class: "empty", "No pins match this filter." }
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
                            for p in &filtered_pins {
                                {
                                    let (short_name, short_hash) = store_path_parts(&p.store_path);
                                    let caches_list: Vec<String> = if !p.caches.is_empty() {
                                        p.caches.clone()
                                    } else if !p.cache.is_empty() {
                                        vec![p.cache.clone()]
                                    } else {
                                        Vec::new()
                                    };
                                    let is_gh = p.source == "github";
                                    let src_label = if is_gh { "GitHub" } else { "CI" };
                                    let src_tone = if is_gh { StatusTone::None } else { StatusTone::Ok };
                                    let pn = p.name.clone();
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
                                            td {
                                                if caches_list.is_empty() {
                                                    span { class: "mute", "none" }
                                                } else {
                                                    div { class: "chips",
                                                        for cname in &caches_list {
                                                            {
                                                                let target = cname.clone();
                                                                rsx! {
                                                                    a {
                                                                        class: "chip",
                                                                        href: "#",
                                                                        onclick: move |e| {
                                                                            e.prevent_default();
                                                                            on_open_cache_pins.call(target.clone());
                                                                        },
                                                                        "{cname}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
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
                                                            let name = pn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_pin(&client, None, name).await {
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
pub(crate) fn GlobalTokensPage(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tok_cache = use_signal(|| "*".to_owned());
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());
    let mut tok_validity = use_signal(|| "1y".to_owned());

    if !is_admin {
        return rsx! {
            PageBand { title: "Tokens".to_owned(), icon: "key".to_owned() }
            div { class: "flash warn", "{ADMINS_ONLY}" }
        };
    }

    let current = store.read().clone();
    let tok_count = current.tokens.data().map(|t| t.len()).unwrap_or(0);
    let cache_names: Vec<String> = current
        .overview
        .data()
        .map(|ov| ov.caches.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();

    rsx! {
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
                                    select {
                                        value: "{tok_cache}",
                                        onchange: move |e| tok_cache.set(e.value()),
                                        option { value: "*", "All caches (*)" }
                                        for cn in &cache_names {
                                            option { value: "{cn}", "{cn}" }
                                        }
                                    }
                                    label { "subject" }
                                    input { placeholder: "e.g. ci", value: "{tok_sub}", oninput: move |e| tok_sub.set(e.value()) }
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
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let sub = tok_sub().trim().to_owned();
                                                    let req = CreateBankTokenReq {
                                                        cache: tok_cache(),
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
                match &current.tokens {
                    LoadState::Idle | LoadState::Loading => rsx! { p { class: "mute", "Loading tokens…" } },
                    LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                    LoadState::Ready(tokens) => rsx! {
                        if tokens.is_empty() {
                            p { class: "mute", "No tokens minted yet." }
                        } else {
                            table {
                                thead {
                                    tr {
                                        th { "scope" }
                                        th { "subject" }
                                        th { "access" }
                                        th { "validity" }
                                        th { "issued" }
                                        th { "by" }
                                        th { "status" }
                                        th { "" }
                                    }
                                }
                                tbody {
                                    for t in tokens {
                                        {
                                            let tid = t.id.clone();
                                            let c = transport.clone();
                                            let val_text = if t.validity.is_empty() { "—" } else { t.validity.as_str() };
                                            let by_text = if t.created_by.is_empty() { "—" } else { t.created_by.as_str() };
                                            rsx! {
                                                tr {
                                                    td { code { "{t.cache}" } }
                                                    td { b { "{t.sub}" } }
                                                    td { Badge { label: t.access.clone(), tone: if t.access.contains("push") { StatusTone::Ok } else { StatusTone::None } } }
                                                    td { "{val_text}" }
                                                    td { class: "mute", "{fmt_when(Some(&t.created_at))}" }
                                                    td { class: "mute", "{by_text}" }
                                                    td { Badge { label: if t.revoked { "revoked" } else { "active" }, tone: if t.revoked { StatusTone::Fail } else { StatusTone::Ok } } }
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
        section { class: "set",
            h3 { "CI pin API token" }
            div {
                p { class: "mute",
                    "Sent by cast.bresilla.com as "
                    code { "Authorization: Bearer …" }
                    " on "
                    code { "PUT /-/pins/<name>" }
                    "."
                }
                match &current.pin_token {
                    LoadState::Ready(pt) if pt.configured => {
                        if let Some(secret) = &pt.token {
                            rsx! {
                                div { class: "cmd",
                                    CopyButton { text: secret.clone(), title: "Copy CI pin token".to_owned() }
                                    pre { "{secret}" }
                                }
                            }
                        } else {
                            let c = transport.clone();
                            rsx! {
                                div { class: "toolbar",
                                    code { "{pt.masked}" }
                                    button {
                                        r#type: "button",
                                        class: "ghost small",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                if let Err(e) = st.reveal_pin_token(&client).await {
                                                    on_flash.call(Flash::error(e.message));
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Reveal CI pin token"
                                    }
                                }
                            }
                        }
                    }
                    LoadState::Ready(_) => rsx! {
                        p { class: "mute", "CACHE_PIN_TOKEN is not set on this server." }
                    },
                    LoadState::Error(err) => rsx! {
                        div { class: "flash fail", "{err}" }
                    },
                    LoadState::Idle | LoadState::Loading => rsx! {
                        p { class: "mute", "Loading CI pin token status…" }
                    },
                }
            }
        }
    }
}

#[component]
pub(crate) fn MaintenancePage(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    if !is_admin {
        return rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "settings".to_owned() }
            div { class: "flash warn", "{ADMINS_ONLY}" }
        };
    }

    let current = store.read().clone();

    match &current.overview {
        LoadState::Idle | LoadState::Loading => rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "settings".to_owned() }
            div { class: "card mute", "Loading maintenance status…" }
        },
        LoadState::Error(err) => rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "settings".to_owned() }
            div { class: "flash fail", "{err}" }
        },
        LoadState::Ready(ov) => {
            let total_chunks = (ov.storage.valid_chunks + ov.storage.deleted_chunks).max(1);
            let del_ratio = ov.storage.deleted_chunks as f64 / total_chunks as f64;
            let (_, del_tone) = bar_state(del_ratio);
            let unpinned_total: u64 = ov.caches.iter().map(|c| c.unpinned_count).sum();

            let (summary_label, summary_tone) = if ov.storage.gc_running {
                ("GC running", StatusTone::Warn)
            } else if ov.storage.deleted_chunks > 0 {
                ("chunks pending", del_tone)
            } else {
                ("healthy", StatusTone::Ok)
            };
            let gc_dot_tone = if ov.storage.deleted_chunks > 0 {
                StatusTone::Warn
            } else {
                StatusTone::Ok
            };

            let t_gc_all = transport.clone();
            let t_clean = transport.clone();
            let t_gc = transport.clone();

            rsx! {
                PageBand {
                    title: "Maintenance".to_owned(),
                    icon: "settings".to_owned(),
                    summary: rsx! { Badge { label: summary_label, tone: summary_tone } },
                }
                div { class: "kpis",
                    div { class: "kpi",
                        span { class: "label", "Valid chunks" }
                        span { class: "val", "{format_count(ov.storage.valid_chunks)}" }
                        span { class: "sub", "{format_bytes(ov.storage.stored_bytes)} stored" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Pending deletion" }
                        span { class: "val", "{format_count(ov.storage.deleted_chunks)}" }
                        span { class: "sub", UsageBar { ratio: del_ratio } }
                    }
                    div { class: "kpi",
                        span { class: "label", "Unpinned >24h" }
                        span { class: "val", "{format_count(unpinned_total)}" }
                        span { class: "sub", "in pruned caches" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Database disk free" }
                        span { class: "val", "{format_bytes(ov.storage.free_disk_bytes)}" }
                        span { class: "sub", "{ov.storage.gc_last}" }
                    }
                }
                section { class: "set",
                    h3 {
                        StatusDot { tone: gc_dot_tone }
                        "Garbage collection"
                    }
                    div {
                        p { class: "mute",
                            "Nightly cleanup deletes unpinned builds older than 24h from pruned caches ("
                            code { "/bresilla" }
                            ", "
                            code { "/packages" }
                            ") while keeping every pinned closure intact."
                        }
                        div { class: "toolbar",
                            button {
                                r#type: "button",
                                onclick: move |_| {
                                    let c = t_gc_all.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.trigger_gc_all(&c).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Prune unpinned & run GC"
                            }
                            button {
                                r#type: "button",
                                class: "ghost",
                                onclick: move |_| {
                                    let c = t_clean.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.prune_unpinned(&c, None).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Prune unpinned only"
                            }
                            button {
                                r#type: "button",
                                class: "ghost",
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
                                "Free deleted chunks only"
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
        }
    }
}

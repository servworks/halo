//! Global Pins, Global Tokens, Maintenance / Analytics / Health, and SSH Keys views for `bank`.

use super::{ADMINS_ONLY, PUBLIC_URL, fmt_when, store_path_parts};
use crate::protocol::{
    CreateBankSshKeyReq, CreateBankTokenReq, PutPinReq, RevokeJtiReq, RotateBankTokenReq,
};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{bar_state, format_bytes, format_count};
use halo_plugin::{
    kit::{
        Badge, BarSegment, ConfirmButton, CopyButton, EmptyState, Icon, PageBand, SegmentedBar,
        SkeletonRows, StatusDot, UsageBar,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeSet;

fn fmt_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m {}s", secs % 60)
    }
}

#[component]
pub(crate) fn GlobalPinsPage(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    #[props(default = false)] open_create: bool,
    on_open_cache_pins: EventHandler<String>,
    on_open_path: EventHandler<(String, String)>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut cache_filter = use_signal(String::new);
    let mut source_filter = use_signal(String::new);
    let mut query = use_signal(String::new);
    let search = query().trim().to_lowercase();
    let mut pin_cache = use_signal(String::new);
    let mut pin_name = use_signal(String::new);
    let mut pin_path = use_signal(String::new);
    let mut selected_pins = use_signal(BTreeSet::<String>::new);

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
                    matches_cache && matches_src && super::matches_pin(p, &search)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let mut sel_set = selected_pins();
    sel_set.retain(|name| filtered_pins.iter().any(|p| &p.name == name));
    let visible_names: Vec<String> = filtered_pins.iter().map(|p| p.name.clone()).collect();
    let all_selected =
        !visible_names.is_empty() && visible_names.iter().all(|n| sel_set.contains(n));
    let sel_count = sel_set.len();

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
                    onclick: move |_| {selected_pins.write().clear();cache_filter.set(String::new())},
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
                                onclick: move |_| {selected_pins.write().clear();pin_cache.set(c.clone());cache_filter.set(c.clone())},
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
                                onclick: move |_| {selected_pins.write().clear();source_filter.set(v.clone())},
                                "{label}"
                            }
                        }
                    }
                }
            }
        }
        div { class: "toolbar",
            halo_plugin::kit::FilterField{placeholder:"Filter pins by name, path or author…",value:query(),on_filter:move |q|{selected_pins.write().clear();query.set(q)}}
            if is_admin {
                details { class: "reveal", open: open_create,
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
                                        option { value: "", disabled:true, "Choose a cache…" }
                                        for cn in &cache_names {
                                            option { value: "{cn}", selected:pin_cache()==*cn, "{cn}" }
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
                                            disabled: pin_cache().trim().is_empty() || pin_name().trim().is_empty() || pin_path().trim().is_empty(),
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let chosen_cache = pin_cache().trim().to_owned();
                                                if chosen_cache.is_empty() || (!cache_names.is_empty() && !cache_names.contains(&chosen_cache)) {
                                                    on_flash.call(Flash::error("Choose a cache for this pin"));
                                                    return;
                                                }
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
        if is_admin && sel_count > 0 {
            {
                let visible_selection=sel_set.clone();
                    let c_bulk = transport.clone();
                rsx! {
                    div { class: "bulk-bar",
                        span { b { "{sel_count}" } " pin(s) selected" }
                        div { class: "row-actions",
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| selected_pins.write().clear(),
                                "Clear"
                            }
                            ConfirmButton {
                                label: format!("Unpin {sel_count} selected"),
                                on_confirm: move |_| {
                                    let client = c_bulk.clone();
                                    let names: Vec<String> = visible_selection.clone().into_iter().collect();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.bulk_delete_pins(&client, names).await {
                                            Ok(res) => {
                                                selected_pins.write().clear();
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
            h3 { "All pins" }
            div {
                if filtered_pins.is_empty() {
                    EmptyState {
                        icon: "pin",
                        title: "No matching pins",
                        hint: "Select a different cache or source, or pin a store path to keep it available.",
                    }
                } else {
                    table { class: "record-table selectable",
                        thead {
                            tr {
                                if is_admin {
                                    th { class: "checkbox-cell",
                                        label {
                                            input {
                                                r#type: "checkbox",
                                                title: "Select all visible pins",
                                                checked: all_selected,
                                                onchange: move |e| {
                                                    let mut set = selected_pins.write();
                                                    if e.checked() {
                                                        for n in &visible_names {
                                                            set.insert(n.clone());
                                                        }
                                                    } else {
                                                        for n in &visible_names {
                                                            set.remove(n);
                                                        }
                                                    }
                                                },
                                            }
                                            span { "Select all visible pins" }
                                        }
                                    }
                                }
                                th { "Pin" }
                                th { "Target" }
                                th { "Caches" }
                                th { "Source" }
                                th { class: "num", "Closure" }
                                th { "Updated" }
                                th { "By" }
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
                                    let target = caches_list.iter().find(|c| **c == cf).or_else(|| caches_list.first()).cloned();
                                    let can_open = target.is_some();
                                    let path=p.store_path.clone();
                                    let is_gh = p.source == "github";
                                    let src_label = if is_gh { "GitHub" } else { "CI" };
                                    let src_tone = if is_gh { StatusTone::None } else { StatusTone::Ok };
                                    let pn = p.name.clone();
                                    let pn_chk = p.name.clone();
                                    let is_checked = sel_set.contains(&p.name);
                                    let c = transport.clone();
                                    rsx! {
                                        tr { class: if can_open { "open-row" } else { "" },
                                            if is_admin {
                                                td { "data-label": "Select", class: "checkbox-cell",
                                                    input {
                                                        r#type: "checkbox",
                                                        aria_label: "Select {p.name}",
                                                        checked: is_checked,
                                                        onchange: move |e| {
                                                            let mut set = selected_pins.write();
                                                            if e.checked() {
                                                                set.insert(pn_chk.clone());
                                                            } else {
                                                                set.remove(&pn_chk);
                                                            }
                                                        },
                                                    }
                                                }
                                            }
                                            td { "data-label": "Pin", b { "{p.name}" } }
                                            td { "data-label": "Target",
                                                div { class: "path-cell", title: "{p.store_path}",
                                                    if let Some(cn)=target{
                                                        a{class:"pname path-link row-target",href:"#tab=cache:{cn}",onclick:move|e|{
                                                            e.prevent_default();
                                                            on_open_path.call((cn.clone(),path.clone()));
                                                        },"{short_name}"}
                                                    }else{span { class:"pname","{short_name}" }}
                                                    small { "{short_hash}" }
                                                }
                                            }
                                            td { "data-label": "Caches",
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
                                                                        href: "#tab=cache:{cname}:pins",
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
    #[props(default = false)] open_create: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tok_cache = use_signal(|| "*".to_owned());
    let mut tok_sub = use_signal(String::new);
    let mut tok_access = use_signal(|| "pull".to_owned());
    let mut tok_validity = use_signal(|| "1y".to_owned());
    let mut tok_alg = use_signal(String::new);
    let mut ext_jti = use_signal(String::new);
    let mut ext_subject = use_signal(String::new);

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
                    details { class: "reveal", open: open_create,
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
                                    div { class: "validity-picker",
                                        input {
                                            placeholder: "e.g. 12h, 30d, 1y, 5y",
                                            value: "{tok_validity}",
                                            oninput: move |e| tok_validity.set(e.value()),
                                        }
                                        div { class: "chips",
                                            for preset in ["12h", "30d", "1y", "5y"] {
                                                {
                                                    let p = preset.to_owned();
                                                    let on = tok_validity() == preset;
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            class: if on { "fpill on" } else { "fpill" },
                                                            onclick: move |_| tok_validity.set(p.clone()),
                                                            "{preset}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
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
                                                    let alg_val = tok_alg();
                                                    let req = CreateBankTokenReq {
                                                        cache: tok_cache(),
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
                    details { class: "reveal danger",
                        summary {
                            Icon { name: "shield".to_owned(), size: 15 }
                            "Revoke external JTI"
                        }
                        div { class: "panel",
                            div { class: "stack",
                                p { class: "mute", style: "margin: 0;",
                                    "Insert a revocation tombstone via "
                                    code { "POST /api/v1/internal/revocations" }
                                    " for any externally minted JWT (e.g. from gate)."
                                }
                                div { class: "fields",
                                    label { "JTI" }
                                    input {
                                        placeholder: "JWT jti claim",
                                        value: "{ext_jti}",
                                        oninput: move |e| ext_jti.set(e.value()),
                                    }
                                    label { "subject (optional)" }
                                    input {
                                        placeholder: "e.g. alice",
                                        value: "{ext_subject}",
                                        oninput: move |e| ext_subject.set(e.value()),
                                    }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "danger",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let sub_s = ext_subject().trim().to_owned();
                                                    let req = RevokeJtiReq {
                                                        jti: ext_jti().trim().to_owned(),
                                                        subject: (!sub_s.is_empty()).then_some(sub_s),
                                                        expires_at: None,
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.revoke_external_jti(&client, req).await {
                                                            Ok(res) => {
                                                                ext_jti.set(String::new());
                                                                ext_subject.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Record revocation tombstone"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                match &current.tokens {
                    LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
                    LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                    LoadState::Ready(tokens) => rsx! {
                        if tokens.is_empty() {
                            p { class: "mute", "No tokens minted yet." }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "scope" }
                                        th { "subject" }
                                        th { "access" }
                                        th { "validity" }
                                        th { "issued" }
                                        th { "expires" }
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
                                            let acc_tone = if t.access == "admin" {
                                                StatusTone::Warn
                                            } else if t.access.contains("push") {
                                                StatusTone::Ok
                                            } else {
                                                StatusTone::None
                                            };
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Scope", code { "{t.cache}" } }
                                                    td { "data-label": "Subject", b { "{t.sub}" } }
                                                    td { "data-label": "Access", Badge { label: t.access.clone(), tone: acc_tone } }
                                                    td { "data-label": "Validity", "{val_text}" }
                                                    td { "data-label": "Issued", class: "mute", "{fmt_when(Some(&t.created_at))}" }
                                                    td { "data-label": "Expires", class: "mute", "{fmt_when(t.expires_at.as_deref())}" }
                                                    td { "data-label": "By", class: "mute", "{by_text}" }
                                                    td { "data-label": "Status", Badge { label: if t.revoked { "revoked" } else { "active" }, tone: if t.revoked { StatusTone::Fail } else { StatusTone::Ok } } }
                                                    td { "data-label": "", class: "num",
                                                        if !t.id.is_empty() && !t.revoked {
                                                            {
                                                                let c_rot = c.clone();
                                                                let tid_rot = tid.clone();
                                                                rsx! {
                                                                    div { class: "row-actions",
                                                                        ConfirmButton {
                                                                            label: "Rotate".to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c_rot.clone();
                                                                                let id = tid_rot.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.rotate_token(&client, id, RotateBankTokenReq::default()).await {
                                                                                        Ok(_) => on_flash.call(Flash::success("token rotated")),
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                    store.set(st);
                                                                                });
                                                                            }
                                                                        }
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
    section: String,
    on_section: EventHandler<String>,
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    on_open_path: EventHandler<(String, String)>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut cleanup_loaded = use_signal(|| false);
    let is_cleanup = section == "cleanup";
    let t_runs = transport.clone();
    use_effect(move || {
        if is_admin && is_cleanup && !cleanup_loaded() {
            cleanup_loaded.set(true);
            let client = t_runs.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_gc_runs(&client).await;
                st.load_deleted_caches(&client).await;
                let mut live = store.write();
                live.gc_runs = st.gc_runs;
                live.deleted_caches = st.deleted_caches;
            });
        }
    });

    if !is_admin {
        return rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "settings".to_owned() }
            div { class: "flash warn", "{ADMINS_ONLY}" }
        };
    }

    let current = store.read().clone();

    match &current.overview {
        LoadState::Idle | LoadState::Loading => rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "activity".to_owned() }
            SkeletonRows { count: 5 }
        },
        LoadState::Error(err) => rsx! {
            PageBand { title: "Maintenance".to_owned(), icon: "activity".to_owned() }
            div { class: "flash fail", "{err}" }
        },
        LoadState::Ready(ov) => {
            let page = match section.as_str() {
                "health" | "cleanup" => section.as_str(),
                _ => "storage",
            };
            let total_chunks = (ov.storage.valid_chunks + ov.storage.deleted_chunks).max(1);
            let del_ratio = ov.storage.deleted_chunks as f64 / total_chunks as f64;
            let (_, del_tone) = bar_state(del_ratio);
            let unpinned_total: u64 = ov.caches.iter().map(|c| c.unpinned_count).sum();

            let uncomp = ov.analytics.uncompressed_nar_bytes;
            let comp = if ov.analytics.compressed_chunk_bytes > 0 {
                ov.analytics.compressed_chunk_bytes
            } else {
                ov.storage.stored_bytes
            };
            let saved_pct = if uncomp > 0 && comp > 0 && comp < uncomp {
                Some(((1.0 - (comp as f64 / uncomp as f64)) * 100.0).round() as u64)
            } else {
                None
            };

            let readyz_ok = ov.readyz.status.eq_ignore_ascii_case("ready")
                || ov.readyz.status.eq_ignore_ascii_case("ok");
            let (summary_label, summary_tone) = if !readyz_ok {
                ("not ready", StatusTone::Fail)
            } else if ov.storage.gc_running {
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

            let palette_colors = [
                "var(--chart-1)",
                "var(--chart-2)",
                "var(--chart-3)",
                "var(--chart-4)",
                "var(--chart-5)",
                "var(--chart-6)",
            ];
            let cache_segments: Vec<BarSegment> = ov
                .caches
                .iter()
                .enumerate()
                .filter(|(_, c)| c.total_size_bytes > 0)
                .map(|(i, c)| BarSegment {
                    label: c.name.clone(),
                    value: c.total_size_bytes as f64,
                    display: format_bytes(c.total_size_bytes),
                    color: palette_colors[i % palette_colors.len()].to_owned(),
                })
                .collect();

            let type_segments: Vec<BarSegment> = [
                (
                    "Nix NARs",
                    ov.analytics.uncompressed_nar_bytes,
                    "var(--chart-1)",
                ),
                ("Blobs (raw)", ov.analytics.blob_bytes, "var(--chart-5)"),
                ("Artifacts", ov.analytics.artifact_bytes, "var(--chart-2)"),
                ("OCI images", ov.analytics.oci_bytes, "var(--chart-4)"),
                (
                    "Git LFS",
                    ov.analytics.lfs_bytes.max(ov.lfs.total_bytes),
                    "var(--chart-3)",
                ),
            ]
            .into_iter()
            .filter(|(_, v, _)| *v > 0)
            .map(|(lbl, v, col)| BarSegment {
                label: lbl.to_owned(),
                value: v as f64,
                display: format_bytes(v),
                color: col.to_owned(),
            })
            .collect();

            let db_chk = ov
                .readyz
                .checks
                .get("database")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let st_chk = ov
                .readyz
                .checks
                .get("storage")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");

            let t_gc_all = transport.clone();
            let t_clean = transport.clone();
            let t_preview = transport.clone();
            let t_gc_preview = transport.clone();
            let t_gc = transport.clone();

            rsx! {
            PageBand {
                title: "Admin & Maintenance".to_owned(),
                tabs:halo_plugin::kit::BandTab::sections(page,&[("storage","Storage","database"),("health","Service health","activity"),("cleanup","Cleanup","trash")]),
                on_tab:move|id:String|on_section.call(if id=="storage"{"artifacts".into()}else{format!("artifacts:{id}")}),
                icon: "activity".to_owned(),
                summary: rsx! { Badge { label: summary_label, tone: summary_tone } },
            }
            if page == "storage" {
                div { class: "kpis",
                    div { class: "kpi",
                        span { class: "label", "Compression & Dedup" }
                        span { class: "val",
                            if let Some(pct) = saved_pct {
                                "{pct}% saved"
                            } else {
                                "{format_bytes(comp)}"
                            }
                        }
                        span { class: "sub", "{format_bytes(uncomp)} NARs → {format_bytes(comp)} chunks" }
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
                        span { class: "label", "OCI · Artifacts · LFS" }
                        span { class: "val", "{ov.oci_repos.len()} · {ov.artifacts.len()} · {ov.lfs.object_count}" }
                        span { class: "sub", "LFS {format_bytes(ov.lfs.total_bytes)}" }
                    }
                    div { class: "kpi",
                        span { class: "label", "Database disk free" }
                        span { class: "val", "{format_bytes(ov.storage.free_disk_bytes)}" }
                        span { class: "sub", "{ov.storage.gc_last}" }
                    }
                }
                if !cache_segments.is_empty() || !type_segments.is_empty() {
                    section { class: "set",
                        h3 {
                            Icon { name: "disk".to_owned(), size: 15 }
                            "Storage breakdown"
                        }
                        div { class: "split-2",
                            if !cache_segments.is_empty() {
                                div {
                                    p { class: "mute", style: "margin: 0 0 8px;", "By cache (uncompressed NARs)" }
                                    SegmentedBar { segments: cache_segments }
                                }
                            }
                            if !type_segments.is_empty() {
                                div {
                                    p { class: "mute", style: "margin: 0 0 8px;", "By storage subsystem" }
                                    SegmentedBar { segments: type_segments }
                                }
                            }
                        }
                    }
                }
                if !ov.analytics.top_paths.is_empty() {
                    section { class: "set",
                        h3 {
                            "Top 15 largest store paths"
                            span { class: "note", "click any row to inspect closure" }
                        }
                        div {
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
                                    for tp in &ov.analytics.top_paths {
                                        {
                                            let cname = tp.cache.clone();
                                            let sp = tp.store_path.clone();
                                            let shash = &tp.hash[..tp.hash.floor_char_boundary(14)];
                                            rsx! {
                                                tr { class:"open-row",
                                                    td { "data-label": "Cache", span { class: "chip", "{tp.cache}" } }
                                                    td { "data-label": "Store path",
                                                        div { class: "path-cell", title: "{tp.store_path}",
                                                            a {
                                                                href: "#tab=cache:{tp.cache}",
                                                                class: "pname path-link row-target",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    on_open_path.call((cname.clone(), sp.clone()));
                                                                },
                                                                "{tp.name}"
                                                            }
                                                            small { "{shash}" }
                                                        }
                                                    }
                                                    td { "data-label": "System",
                                                        if tp.system.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            span { class: "chip", "{tp.system}" }
                                                        }
                                                    }
                                                    td { "data-label": "NAR size", class: "num", "{format_bytes(tp.nar_size_bytes)}" }
                                                    td { "data-label": "Pushed", class: "mute", "{fmt_when(Some(&tp.created_at))}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !ov.artifacts.is_empty() {
                    section { class: "set",
                        h3 { "Recent Generic Artifacts ({ov.artifacts.len()})" }
                        div {
                            table { class: "record-table",
                                thead { tr { th { "Cache" } th { "Path" } th { "Kind" } th { class: "num", "Size" } th { "Created" } } }
                                tbody {
                                    for a in ov.artifacts.iter().take(25) {
                                        tr {
                                            td { "data-label": "Cache", span { class: "chip", "{a.cache}" } }
                                            td { "data-label": "Path", code { "{a.path}" } }
                                            td { "data-label": "Kind", Badge { label: a.kind.clone(), tone: StatusTone::None } }
                                            td { "data-label": "Size", class: "num", "{format_bytes(a.size_bytes)}" }
                                            td { "data-label": "Created", class: "mute", "{fmt_when(Some(&a.created_at))}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if page == "health" {
                section { class: "set",
                    h3 {
                        StatusDot { tone: if readyz_ok { StatusTone::Ok } else { StatusTone::Fail } }
                        "Service Health & Live Metrics"
                        if !ov.readyz.version.is_empty() {
                            span { class: "note", "bank v{ov.readyz.version}" }
                        }
                    }
                    div {
                        div { class: "health-grid",
                            div { class: "health-item",
                                StatusDot { tone: if readyz_ok { StatusTone::Ok } else { StatusTone::Fail } }
                                span { class: "mute", "/readyz" }
                                b { "{ov.readyz.status}" }
                            }
                            div { class: "health-item",
                                StatusDot { tone: if db_chk == "ok" { StatusTone::Ok } else { StatusTone::Fail } }
                                span { class: "mute", "database" }
                                b { "{db_chk}" }
                            }
                            div { class: "health-item",
                                StatusDot { tone: if st_chk == "ok" { StatusTone::Ok } else { StatusTone::Fail } }
                                span { class: "mute", "storage" }
                                b { "{st_chk}" }
                            }
                            if let Some(m) = &ov.metrics {
                                div { class: "health-item",
                                    Icon { name: "clock".to_owned(), size: 14 }
                                    span { class: "mute", "uptime" }
                                    b { "{fmt_uptime(m.uptime_secs)}" }
                                }
                                div { class: "health-item",
                                    Icon { name: "shield".to_owned(), size: 14 }
                                    span { class: "mute", "revoked tokens" }
                                    b { "{m.revoked_tokens_total}" }
                                }
                                div { class: "health-item",
                                    Icon { name: "database".to_owned(), size: 14 }
                                    span { class: "mute", "blobs / artifacts" }
                                    b { "{m.blobs_total} / {m.artifacts_total}" }
                                }
                            }
                        }
                        if let Some(m) = &ov.metrics {
                            {
                                let http_segs: Vec<BarSegment> = [
                                    ("2xx", m.http_2xx, "var(--ok)"),
                                    ("3xx", m.http_3xx, "var(--accent)"),
                                    ("4xx", m.http_4xx, "var(--warn)"),
                                    ("5xx", m.http_5xx, "var(--bad)"),
                                ]
                                    .into_iter()
                                    .filter(|(_, v, _)| *v > 0)
                                    .map(|(lbl, v, col)| BarSegment {
                                        label: lbl.to_owned(),
                                        value: v as f64,
                                        display: format_count(v),
                                        color: col.to_owned(),
                                    })
                                        .collect();
                                    let total_reqs = m.http_2xx + m.http_3xx + m.http_4xx + m.http_5xx;
                                    rsx! {
                                        div { style: "margin-top: 14px;",
                                            p { class: "mute", style: "margin: 0 0 8px;",
                                                "HTTP requests since start ({format_count(total_reqs)} total): 2xx={m.http_2xx} · 3xx={m.http_3xx} · 4xx={m.http_4xx} · 5xx={m.http_5xx}"
                                            }
                                            if !http_segs.is_empty() {
                                                SegmentedBar { segments: http_segs }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    section { class: "set",
                        h3 {
                            StatusDot { tone: gc_dot_tone }
                            "Garbage collection"
                        }
                        div {
                            p { class: "mute",
                                "Nightly cleanup removes unpinned builds older than 24 hours from caches with pruning enabled. Pinned closures are kept."
                                for cache in ov.caches.iter().filter(|c|c.pruned){
                                    " " code { "/{cache.name}" }
                                }
                            }
                            div { class: "toolbar",
                                button {
                                    r#type: "button",
                                    class: "ghost",
                                    onclick: move |_| {
                                        let c = t_preview.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            if let Err(e) = st.preview_prune(&c, None).await {
                                                on_flash.call(Flash::error(e.message));
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "eye".to_owned(), size: 15 }
                                    "Preview prune (dry-run)"
                                }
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
                                        let c = t_gc_preview.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            if let Err(e) = st.preview_gc(&c).await {
                                                on_flash.call(Flash::error(e.message));
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "eye".to_owned(), size: 15 }
                                    "Preview GC (dry-run)"
                                }
                                button {
                                    r#type: "button",
                                    class: "ghost",
                                    onclick: move |_| {
                                        let c = t_gc.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.trigger_gc(&c).await {
                                                Ok(res) => {
                                                    st.load_gc_runs(&c).await;
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Run GC now"
                                }
                            }
                            if let LoadState::Ready(gp) = &current.gc_preview {
                                div { class: "preview-box", style: "margin-top: 10px;",
                                    div { class: "preview-head",
                                        b { "GC dry-run: {gp.objects_deleted} objects, {gp.blobs_deleted} blobs, {gp.chunks_deleted} chunks" }
                                        Badge { label: format!("{} reclaimable", format_bytes(gp.bytes_reclaimed.max(0) as u64)), tone: if gp.chunks_deleted > 0 || gp.objects_deleted > 0 { StatusTone::Warn } else { StatusTone::Ok } }
                                    }
                                }
                            }
                            match &current.prune_preview {
                                LoadState::Loading => rsx! { SkeletonRows { count: 3 } },
                                LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                                LoadState::Ready(prev) => rsx! {
                                    div { class: "preview-box",
                                        div { class: "preview-head",
                                            b { "Dry-run preview: {prev.count} path(s) would be pruned" }
                                            Badge { label: format!("{} reclaimable (uncompressed)", format_bytes(prev.reclaimable_bytes)), tone: if prev.count > 0 { StatusTone::Warn } else { StatusTone::Ok } }
                                        }
                                        if !prev.sample_paths.is_empty() {
                                            table { class: "record-table",
                                                thead { tr { th { "Cache" } th { "Store path" } th { class: "num", "NAR size" } th { "Created" } } }
                                                tbody {
                                                    for sp in &prev.sample_paths {
                                                        {
                                                            let (sname, shash) = store_path_parts(&sp.store_path);
                                                            rsx! {
                                                                tr {
                                                                    td { "data-label": "Cache", span { class: "chip", "{sp.cache}" } }
                                                                    td { "data-label": "Store path",
                                                                        div { class: "path-cell", title: "{sp.store_path}",
                                                                            span { class: "pname", "{sname}" }
                                                                            small { "{shash}" }
                                                                        }
                                                                    }
                                                                    td { "data-label": "NAR size", class: "num", "{format_bytes(sp.nar_size_bytes)}" }
                                                                    td { "data-label": "Pushed", class: "mute", "{fmt_when(Some(&sp.created_at))}" }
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
                        }
                    }
                    if let LoadState::Ready(runs) = &current.gc_runs
                        && !runs.is_empty()
                    {
                        section { class: "set",
                            h3 {
                                "GC run history"
                                span { class: "note", "{runs.len()} recent run(s)" }
                            }
                            div {
                                table { class: "record-table",
                                    thead {
                                        tr {
                                            th { "Started" }
                                            th { "Mode" }
                                            th { "Status" }
                                            th { class: "num", "Objects" }
                                            th { class: "num", "Blobs" }
                                            th { class: "num", "Chunks" }
                                            th { class: "num", "Reclaimed" }
                                        }
                                    }
                                    tbody {
                                        for r in runs {
                                            tr {
                                                td { "data-label": "Started", class: "mute", "{fmt_when(Some(&r.started_at))}" }
                                                td { "data-label": "Mode", Badge { label: if r.dry_run { "dry-run" } else { "execute" }, tone: StatusTone::None } }
                                                td { "data-label": "Status",
                                                    Badge {
                                                        label: r.status.clone(),
                                                        tone: if r.status == "ok" { StatusTone::Ok } else { StatusTone::Fail },
                                                    }
                                                }
                                                td { "data-label": "Objects", class: "num", "{r.objects_deleted}" }
                                                td { "data-label": "Blobs", class: "num", "{r.blobs_deleted}" }
                                                td { "data-label": "Chunks", class: "num", "{r.chunks_deleted}" }
                                                td { "data-label": "Reclaimed", class: "num", "{format_bytes(r.bytes_reclaimed.max(0) as u64)}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let LoadState::Ready(del_caches) = &current.deleted_caches
                        && !del_caches.is_empty()
                    {
                        section { class: "set",
                            h3 {
                                "Soft-deleted caches"
                                span { class: "note", "{del_caches.len()} recoverable before GC purge" }
                            }
                            div {
                                table { class: "record-table",
                                    thead {
                                        tr {
                                            th { "Cache" }
                                            th { "Deleted at" }
                                            th { class: "num", "Paths" }
                                            th { "" }
                                        }
                                    }
                                    tbody {
                                        for dc in del_caches {
                                            {
                                                let cname = dc.name.clone();
                                                let c_rest = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td { "data-label": "Cache", b { "{dc.name}" } }
                                                        td { "data-label": "Deleted at", class: "mute", "{fmt_when(dc.deleted_at.as_deref())}" }
                                                        td { "data-label": "Paths", class: "num", "{dc.path_count}" }
                                                        td { "data-label": "", class: "num",
                                                            button {
                                                                r#type: "button",
                                                                class: "small",
                                                                onclick: move |_| {
                                                                    let client = c_rest.clone();
                                                                    let name = cname.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.restore_cache(&client, name).await {
                                                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Restore"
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

#[component]
pub(crate) fn BankSshKeysPage(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut loaded = use_signal(|| false);
    let mut key_name = use_signal(String::new);
    let mut key_pub = use_signal(String::new);
    let mut key_admin = use_signal(|| false);

    let t_load = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = t_load.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_ssh_keys(&client).await;
                store.write().ssh_keys = st.ssh_keys;
            });
        }
    });

    let current = store.read().clone();

    rsx! {
        PageBand {
            title: "SSH Keys".to_owned(),
            icon: "shield".to_owned(),
            summary: rsx! {
                span {
                    if is_admin {
                        "All registered SSH public keys across subjects (subject=all)"
                    } else {
                        "Your SSH public keys authorized for bank CLI"
                    }
                }
            },
        }
        if is_admin {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Register SSH key"
                    }
                    div { class: "panel",
                        div { class: "stack",
                            div { class: "fields",
                                label { "name" }
                                input { placeholder: "laptop-ed25519", value: "{key_name}", oninput: move |e| key_name.set(e.value()) }
                                label { "public key" }
                                input { placeholder: "ssh-ed25519 AAAA…", value: "{key_pub}", oninput: move |e| key_pub.set(e.value()) }
                                label { "privileges" }
                                label { style: "display:inline-flex;align-items:center;gap:8px;",
                                    input {
                                        r#type: "checkbox",
                                        checked: key_admin(),
                                        onchange: move |e| key_admin.set(e.checked()),
                                    }
                                    span { "Grant admin privileges to SSH login tokens minted by this key" }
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
                                                let req = CreateBankSshKeyReq {
                                                    name: key_name().trim().to_owned(),
                                                    public_key: key_pub().trim().to_owned(),
                                                    admin: Some(key_admin()),
                                                };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.add_ssh_key(&client, req).await {
                                                        Ok(_) => {
                                                            key_name.set(String::new());
                                                            key_pub.set(String::new());
                                                            key_admin.set(false);
                                                            on_flash.call(Flash::success("SSH key registered"));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Add SSH Key"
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
            h3 {
                "Authorized SSH keys"
                if let Some(list) = current.ssh_keys.data() {
                    span { class: "note", "{list.len()} key(s)" }
                }
            }
            div {
                match &current.ssh_keys {
                    LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
                    LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                    LoadState::Ready(keys) => rsx! {
                        if keys.is_empty() {
                            EmptyState {
                                icon: "shield".to_owned(),
                                title: "No SSH keys registered".to_owned(),
                                hint: "Register an SSH public key to log in with `bank login --ssh`.".to_owned(),
                            }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "Name" }
                                        th { "Subject" }
                                        th { "Role" }
                                        th { "Fingerprint" }
                                        th { "Added" }
                                        if is_admin { th { "" } }
                                    }
                                }
                                tbody {
                                    for k in keys {
                                        {
                                            let kid = k.id.clone();
                                            let c = transport.clone();
                                            let subj = if k.subject.is_empty() { "—" } else { k.subject.as_str() };
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Name", b { "{k.name}" } }
                                                    td { "data-label": "Subject", span { class: "chip", "{subj}" } }
                                                    td { "data-label": "Role",
                                                        Badge {
                                                            label: if k.admin { "admin" } else { "user" },
                                                            tone: if k.admin { StatusTone::Warn } else { StatusTone::None },
                                                        }
                                                    }
                                                    td { "data-label": "Fingerprint",
                                                        span { class: "hash-pill",
                                                            code { "{k.fingerprint}" }
                                                            CopyButton { text: k.fingerprint.clone(), title: "Copy fingerprint".to_owned() }
                                                        }
                                                    }
                                                    td { "data-label": "Added", class: "mute", "{fmt_when(Some(&k.created_at))}" }
                                                    if is_admin {
                                                        td { "data-label": "", class: "num",
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c.clone();
                                                                    let id = kid.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_ssh_key(&client, id).await {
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
    }
}

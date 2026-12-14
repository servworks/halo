//! Bucket settings page: versioning, anonymous access, quota, encryption/lock, lifecycle ILM, CORS, events, and delete bucket.

use crate::protocol::{LifecyclePutReq, LifecycleRule, UpdateBucketReq};
use crate::state::{BucketTab, LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, parse_quota_bytes};
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn BucketSettingsView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut ver_choice = use_signal(|| "Disabled".to_owned());
    let mut anon_choice = use_signal(|| "none".to_owned());
    let mut quota_input = use_signal(String::new);
    let mut lc_prefix = use_signal(String::new);
    let mut lc_days = use_signal(|| "30".to_owned());
    let mut force_delete = use_signal(|| false);
    let mut synced_cfg = use_signal(String::new);

    let current = store.read().clone();
    let cfg_sig = current
        .bucket_config
        .data()
        .map(|c| format!("{}:{}:{}", c.name, c.versioning, c.anonymous))
        .unwrap_or_default();

    use_effect(use_reactive((&cfg_sig,), move |(sig,)| {
        if !sig.is_empty() && sig != synced_cfg() {
            synced_cfg.set(sig);
            if let Some(cfg) = store.read().bucket_config.data() {
                ver_choice.set(if cfg.versioning.eq_ignore_ascii_case("enabled") {
                    "Enabled".to_owned()
                } else {
                    "Suspended".to_owned()
                });
                let anon = if cfg.anonymous.is_empty() {
                    if cfg.public_read { "download" } else { "none" }
                } else {
                    cfg.anonymous.as_str()
                };
                anon_choice.set(anon.to_owned());
            }
        }
    }));

    let tabs = vec![
        BandTab {
            id: "objects".to_owned(),
            label: "Objects".to_owned(),
            icon: "folder".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: false,
        },
        BandTab {
            id: "settings".to_owned(),
            label: "Settings".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: true,
        },
    ];

    let summary_el = current.bucket_config.data().map(|cfg| {
        rsx! {
            Badge { label: format!("{} objects", cfg.objects), tone: StatusTone::None }
            Badge { label: format_bytes(cfg.used_bytes), tone: StatusTone::None }
        }
    });

    let c_crumb = transport.clone();
    let b_crumb = bucket.clone();
    let c_tab = transport.clone();
    let b_tab = bucket.clone();

    rsx! {
        PageBand {
            title: bucket.clone(),
            icon: "settings".to_owned(),
            crumbs: vec![
                ("root".to_owned(), "Buckets".to_owned()),
                ("objects".to_owned(), bucket.clone()),
            ],
            summary: summary_el,
            tabs,
            on_crumb: Some(EventHandler::new(move |target: String| {
                if target == "root" {
                    let mut w = store.write();
                    w.active_bucket = None;
                    w.active_object = None;
                    w.active_bucket_tab = BucketTab::Objects;
                } else {
                    store.write().active_bucket_tab = BucketTab::Objects;
                    let client = c_crumb.clone();
                    let bn = b_crumb.clone();
                    let p = store.read().active_prefix.clone();
                    let v = store.read().show_versions;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, None, false).await;
                        store.set(st);
                    });
                }
            })),
            on_tab: Some(EventHandler::new(move |tab_id: String| {
                if tab_id == "objects" {
                    store.write().active_bucket_tab = BucketTab::Objects;
                    let client = c_tab.clone();
                    let bn = b_tab.clone();
                    let p = store.read().active_prefix.clone();
                    let v = store.read().show_versions;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, None, false).await;
                        store.set(st);
                    });
                }
            })),
        }

        match &current.bucket_config {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty mute", "Loading bucket settings…" } },
            LoadState::Ready(cfg) => {
                let ver_tone = if cfg.versioning.eq_ignore_ascii_case("enabled") {
                    StatusTone::Ok
                } else {
                    StatusTone::None
                };
                let enc_tone = if cfg.encryption != "Not configured" && cfg.encryption != "none" && !cfg.encryption.is_empty() {
                    StatusTone::Ok
                } else {
                    StatusTone::None
                };
                let b_ver = bucket.clone();
                let c_ver = transport.clone();
                let b_anon = bucket.clone();
                let c_anon = transport.clone();
                let b_quota = bucket.clone();
                let c_quota = transport.clone();
                let b_lc_add = bucket.clone();
                let c_lc_add = transport.clone();
                let existing_rules_add = cfg.lifecycle_rules.clone();
                let b_del = bucket.clone();
                let c_del = transport.clone();

                rsx! {
                    section { class: "set",
                        h3 { "Versioning" }
                        div {
                            div { class: "fields",
                                label { "current state" }
                                div { Badge { label: cfg.versioning.clone(), tone: ver_tone } }
                                label { "action" }
                                select {
                                    value: "{ver_choice}",
                                    onchange: move |e| ver_choice.set(e.value()),
                                    option { value: "Enabled", "Enabled" }
                                    option { value: "Suspended", "Suspended" }
                                }
                                span {}
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let client = c_ver.clone();
                                        let bn = b_ver.clone();
                                        let req = UpdateBucketReq {
                                            versioning: Some(ver_choice()),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.update_bucket(&client, bn, req).await {
                                                Ok(_) => {
                                                    synced_cfg.set(String::new());
                                                    on_flash.call(Flash::success("versioning updated"));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save versioning"
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 { "Anonymous access" }
                        div {
                            div { class: "fields",
                                label { "policy" }
                                select {
                                    value: "{anon_choice}",
                                    onchange: move |e| anon_choice.set(e.value()),
                                    option { value: "none", "none" }
                                    option { value: "download", "download" }
                                    option { value: "upload", "upload" }
                                    option { value: "public", "public" }
                                }
                                span {}
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let client = c_anon.clone();
                                        let bn = b_anon.clone();
                                        let pol = anon_choice();
                                        let req = UpdateBucketReq {
                                            anonymous: Some(pol.clone()),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.update_bucket(&client, bn, req).await {
                                                Ok(_) => {
                                                    synced_cfg.set(String::new());
                                                    on_flash.call(Flash::success(format!("anonymous policy set to {pol}")));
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

                    section { class: "set",
                        h3 { "Bucket quota" }
                        div {
                            div { class: "fields",
                                label { "current limit" }
                                div {
                                    if let Some(q) = cfg.quota_bytes {
                                        "{format_bytes(q)}"
                                    } else {
                                        span { class: "mute", "unlimited" }
                                    }
                                }
                                label { "size (blank clears)" }
                                input {
                                    placeholder: "e.g. 50GiB",
                                    value: "{quota_input}",
                                    oninput: move |e| quota_input.set(e.value()),
                                }
                                span {}
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let raw = quota_input().trim().to_owned();
                                        let parsed = if raw.is_empty() {
                                            None
                                        } else {
                                            match parse_quota_bytes(&raw) {
                                                Ok(b) => Some(b),
                                                Err(msg) => {
                                                    on_flash.call(Flash::error(msg));
                                                    return;
                                                }
                                            }
                                        };
                                        let client = c_quota.clone();
                                        let bn = b_quota.clone();
                                        let req = UpdateBucketReq {
                                            quota_bytes: Some(parsed),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.update_bucket(&client, bn, req).await {
                                                Ok(_) => {
                                                    quota_input.set(String::new());
                                                    let msg = if raw.is_empty() {
                                                        "quota cleared".to_owned()
                                                    } else {
                                                        format!("quota set to {raw}")
                                                    };
                                                    on_flash.call(Flash::success(msg));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Set quota"
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 { "Encryption & Object Lock" }
                        div {
                            dl { class: "kv",
                                dt { "Default encryption" }
                                dd { Badge { label: cfg.encryption.clone(), tone: enc_tone } }
                                dt { "Object lock (WORM)" }
                                dd {
                                    Badge {
                                        label: if cfg.object_lock_enabled { "Enabled" } else { "Disabled" },
                                        tone: if cfg.object_lock_enabled { StatusTone::Ok } else { StatusTone::None }
                                    }
                                }
                                dt { "Default retention" }
                                dd {
                                    if let Some(ret) = &cfg.default_retention {
                                        code { "{ret}" }
                                    } else {
                                        span { class: "mute", "none" }
                                    }
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 { "Lifecycle (ILM) Rules" }
                        div {
                            details { class: "reveal",
                                summary {
                                    Icon { name: "plus".to_owned(), size: 16 }
                                    "Add expiration rule"
                                }
                                div { class: "panel",
                                    div { class: "fields",
                                        label { "prefix (optional)" }
                                        input {
                                            placeholder: "e.g. tmp/ or logs/",
                                            value: "{lc_prefix}",
                                            oninput: move |e| lc_prefix.set(e.value()),
                                        }
                                        label { "expire after days" }
                                        input {
                                            r#type: "number",
                                            min: "1",
                                            max: "36500",
                                            placeholder: "30",
                                            value: "{lc_days}",
                                            oninput: move |e| lc_days.set(e.value()),
                                        }
                                        span {}
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| {
                                                let Ok(days) = lc_days().trim().parse::<u32>() else {
                                                    on_flash.call(Flash::error("expiry days must be a valid integer"));
                                                    return;
                                                };
                                                if days == 0 || days > 36500 {
                                                    on_flash.call(Flash::error("expiry days must be 1..36500"));
                                                    return;
                                                }
                                                let mut next_rules = existing_rules_add.clone();
                                                let next_idx = next_rules.len() + 1;
                                                next_rules.push(LifecycleRule {
                                                    id: format!("rule-{next_idx}-{days}d"),
                                                    prefix: lc_prefix().trim().to_owned(),
                                                    status: "Enabled".to_owned(),
                                                    expiry_days: Some(days),
                                                    ..Default::default()
                                                });
                                                let client = c_lc_add.clone();
                                                let bn = b_lc_add.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.save_lifecycle(&client, bn, LifecyclePutReq { rules: next_rules }).await {
                                                        Ok(_) => {
                                                            lc_prefix.set(String::new());
                                                            lc_days.set("30".to_owned());
                                                            on_flash.call(Flash::success(format!("added lifecycle rule ({days}d)")));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Add lifecycle rule"
                                        }
                                    }
                                }
                            }

                            if cfg.lifecycle_rules.is_empty() {
                                div { class: "empty", "no lifecycle rules configured" }
                            } else {
                                table {
                                    thead {
                                        tr {
                                            th { "id" }
                                            th { "prefix" }
                                            th { "expiration" }
                                            th { "status" }
                                            th { class: "num", "" }
                                        }
                                    }
                                    tbody {
                                        for (idx, r) in cfg.lifecycle_rules.iter().enumerate() {
                                            {
                                                let rule_id = r.id.clone();
                                                let all_rules = cfg.lifecycle_rules.clone();
                                                let c_rm = transport.clone();
                                                let b_rm = bucket.clone();
                                                let st_tone = if r.status.eq_ignore_ascii_case("enabled") {
                                                    StatusTone::Ok
                                                } else {
                                                    StatusTone::None
                                                };
                                                let display_id = if r.id.is_empty() { "—" } else { r.id.as_str() };
                                                rsx! {
                                                    tr {
                                                        td { code { "{display_id}" } }
                                                        td {
                                                            if r.prefix.is_empty() {
                                                                span { class: "mute", "* (all objects)" }
                                                            } else {
                                                                code { "{r.prefix}" }
                                                            }
                                                        }
                                                        td {
                                                            if let Some(d) = r.expiry_days {
                                                                "{d} days"
                                                            } else if let Some(date) = &r.expiry_date {
                                                                "{date}"
                                                            } else {
                                                                "—"
                                                            }
                                                        }
                                                        td { Badge { label: r.status.clone(), tone: st_tone } }
                                                        td { class: "num",
                                                            span { class: "actions",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "danger small",
                                                                    onclick: move |_| {
                                                                        let remaining: Vec<LifecycleRule> = all_rules
                                                                            .iter()
                                                                            .enumerate()
                                                                            .filter(|(i, _)| *i != idx)
                                                                            .map(|(_, item)| item.clone())
                                                                            .collect();
                                                                        let client = c_rm.clone();
                                                                        let bn = b_rm.clone();
                                                                        let rid = rule_id.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.save_lifecycle(&client, bn, LifecyclePutReq { rules: remaining }).await {
                                                                                Ok(_) => on_flash.call(Flash::success(format!("removed lifecycle rule {rid}"))),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Remove"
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
                        h3 { "CORS Rules" }
                        div {
                            if cfg.cors_rules.is_empty() {
                                div { class: "empty", "no CORS rules configured" }
                            } else {
                                table {
                                    thead { tr { th { "origins" } th { "methods" } th { "headers" } th { "max age" } } }
                                    tbody {
                                        for r in &cfg.cors_rules {
                                            {
                                                let origins = if r.origins.is_empty() { "*".to_owned() } else { r.origins.join(", ") };
                                                let methods = if r.methods.is_empty() { "—".to_owned() } else { r.methods.join(", ") };
                                                let headers = if r.headers.is_empty() { "—".to_owned() } else { r.headers.join(", ") };
                                                let max_age = r.max_age_seconds.map(|s| format!("{s}s")).unwrap_or_else(|| "—".to_owned());
                                                rsx! {
                                                    tr {
                                                        td { "{origins}" }
                                                        td { "{methods}" }
                                                        td { "{headers}" }
                                                        td { "{max_age}" }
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
                        h3 { "Event Notifications" }
                        div {
                            if cfg.event_rules.is_empty() {
                                div { class: "empty", "no notification rules configured" }
                            } else {
                                table {
                                    thead { tr { th { "target ARN" } th { "events" } th { "filter" } } }
                                    tbody {
                                        for r in &cfg.event_rules {
                                            tr {
                                                td { code { "{r.arn}" } }
                                                td { "{r.events.join(\", \")}" }
                                                td {
                                                    if !r.prefix.is_empty() || !r.suffix.is_empty() {
                                                        code { "{r.prefix}*{r.suffix}" }
                                                    } else {
                                                        span { class: "mute", "all" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    section { class: "set danger",
                        h3 { "Delete bucket" }
                        div {
                            p { class: "mute", "Remove this bucket from Silo. Check force delete to empty remaining objects first." }
                            div { class: "fields",
                                label { "force" }
                                label { class: "check",
                                    input {
                                        r#type: "checkbox",
                                        checked: force_delete(),
                                        onchange: move |_| force_delete.set(!force_delete()),
                                    }
                                    "delete objects inside bucket"
                                }
                                span {}
                                ConfirmButton {
                                    label: "Delete bucket".to_owned(),
                                    on_confirm: move |_| {
                                        let client = c_del.clone();
                                        let bn = b_del.clone();
                                        let force = force_delete();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.delete_bucket(&client, bn, force).await {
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

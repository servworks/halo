//! Bucket settings page: versioning, public-read toggle, quota, default AES256 encryption, bucket policy JSON + policyStatus, bucket tags, full lifecycle ILM rule builder, CORS CRUD, and delete bucket.

use crate::protocol::{
    BucketPolicyPutReq, BucketTagsPutReq, CorsPutReq, CorsRule, LifecyclePutReq, LifecycleRule,
    UpdateBucketReq,
};
use crate::state::{BucketTab, LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, parse_quota_bytes};
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, Icon, PageBand, SkeletonRows, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

fn split_csv_list(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[component]
pub fn BucketSettingsView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut ver_choice = use_signal(|| "Disabled".to_owned());
    let mut public_read_choice = use_signal(|| false);
    let mut quota_input = use_signal(String::new);

    // Policy editor state.
    let mut policy_text = use_signal(String::new);

    // Bucket tags editor state.
    let mut btag_rows = use_signal(Vec::<(String, String)>::new);

    // Full Lifecycle (ILM) builder state.
    let mut lc_edit_idx = use_signal(|| Option::<usize>::None);
    let mut lc_id = use_signal(String::new);
    let mut lc_prefix = use_signal(String::new);
    let mut lc_status = use_signal(|| "Enabled".to_owned());
    let mut lc_expiry_days = use_signal(String::new);
    let mut lc_noncurrent_days = use_signal(String::new);
    let mut lc_abort_mpu_days = use_signal(String::new);
    let mut lc_size_gt = use_signal(String::new);
    let mut lc_size_lt = use_signal(String::new);

    // CORS builder state.
    let mut cors_edit_idx = use_signal(|| Option::<usize>::None);
    let mut cors_origins = use_signal(|| "*".to_owned());
    let mut cors_get = use_signal(|| true);
    let mut cors_put = use_signal(|| false);
    let mut cors_post = use_signal(|| false);
    let mut cors_delete = use_signal(|| false);
    let mut cors_head = use_signal(|| true);
    let mut cors_headers = use_signal(|| "*".to_owned());
    let mut cors_expose = use_signal(|| "ETag".to_owned());
    let mut cors_max_age = use_signal(|| "3600".to_owned());

    let mut force_delete = use_signal(|| false);
    let mut synced_cfg = use_signal(String::new);

    let current = store.read().clone();
    let cfg_sig = current
        .bucket_config
        .data()
        .map(|c| {
            format!(
                "{}:{}:{}:{}:{}:{}",
                c.name,
                c.versioning,
                c.public_read,
                c.encryption,
                c.policy.as_deref().unwrap_or("").len(),
                c.tags.len(),
            )
        })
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
                public_read_choice.set(cfg.public_read);
                let pretty_pol = cfg
                    .policy
                    .as_deref()
                    .map(|p| {
                        serde_json::from_str::<serde_json::Value>(p)
                            .and_then(|v| serde_json::to_string_pretty(&v))
                            .unwrap_or_else(|_| p.to_owned())
                    })
                    .unwrap_or_default();
                policy_text.set(pretty_pol);
                btag_rows.set(
                    cfg.tags
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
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
            id: "uploads".to_owned(),
            label: "Uploads".to_owned(),
            icon: "push".to_owned(),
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
                    let r = store.read().recursive_search;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, r, None, false).await;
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
                    let r = store.read().recursive_search;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, r, None, false).await;
                        store.set(st);
                    });
                } else if tab_id == "uploads" {
                    store.write().active_bucket_tab = BucketTab::Uploads;
                    let client = c_tab.clone();
                    let bn = b_tab.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_multipart_uploads(&client, bn).await;
                        store.set(st);
                    });
                }
            })),
        }

        match &current.bucket_config {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 6 } },
            LoadState::Ready(cfg) => {
                let ver_tone = if cfg.versioning.eq_ignore_ascii_case("enabled") {
                    StatusTone::Ok
                } else {
                    StatusTone::None
                };
                let enc_enabled = cfg.encryption != "Not configured"
                    && cfg.encryption != "none"
                    && !cfg.encryption.is_empty();
                let enc_tone = if enc_enabled {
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
                let b_enc = bucket.clone();
                let c_enc = transport.clone();
                let b_pol_save = bucket.clone();
                let c_pol_save = transport.clone();
                let b_pol_del = bucket.clone();
                let c_pol_del = transport.clone();
                let b_tags = bucket.clone();
                let c_tags = transport.clone();
                let b_lc_save = bucket.clone();
                let c_lc_save = transport.clone();
                let existing_lc = cfg.lifecycle_rules.clone();
                let b_cors_save = bucket.clone();
                let c_cors_save = transport.clone();
                let existing_cors = cfg.cors_rules.clone();
                let b_del = bucket.clone();
                let c_del = transport.clone();

                let btag_rows_now = btag_rows();
                let policy_placeholder = r#"{"Version":"2012-10-17","Statement":[]}"#;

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
                        h3 { "Anonymous Access" }
                        div {
                            div { class: "fields",
                                label { "access mode" }
                                div { class: "seg",
                                    button {
                                        r#type: "button",
                                        class: if !public_read_choice() { "on" } else { "" },
                                        onclick: move |_| public_read_choice.set(false),
                                        "Private"
                                    }
                                    button {
                                        r#type: "button",
                                        class: if public_read_choice() { "on" } else { "" },
                                        onclick: move |_| public_read_choice.set(true),
                                        "Public Read"
                                    }
                                }
                                span {}
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let client = c_anon.clone();
                                        let bn = b_anon.clone();
                                        let pr = public_read_choice();
                                        let req = UpdateBucketReq {
                                            public_read: Some(pr),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.update_bucket(&client, bn, req).await {
                                                Ok(_) => {
                                                    synced_cfg.set(String::new());
                                                    let lbl = if pr { "Public Read" } else { "Private" };
                                                    on_flash.call(Flash::success(format!("bucket access set to {lbl}")));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save access"
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 { "Bucket Quota" }
                        div {
                            div { class: "fields",
                                label { "usage / limit" }
                                div {
                                    if let Some(q) = cfg.quota_bytes.filter(|&v| v > 0) {
                                        UsageBar { ratio: cfg.used_bytes as f64 / q as f64 }
                                        span { class: "mute", " ({format_bytes(cfg.used_bytes)} / {format_bytes(q)})" }
                                    } else {
                                        span { "{format_bytes(cfg.used_bytes)} " }
                                        span { class: "mute", "(unlimited)" }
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
                        h3 { "Default Encryption" }
                        div {
                            div { class: "fields",
                                label { "current status" }
                                div { Badge { label: cfg.encryption.clone(), tone: enc_tone } }
                                label { "AES256 SSE-S3" }
                                div { class: "row",
                                    button {
                                        r#type: "button",
                                        class: if enc_enabled { "ghost small" } else { "small" },
                                        onclick: move |_| {
                                            let client = c_enc.clone();
                                            let bn = b_enc.clone();
                                            let next = !enc_enabled;
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.save_bucket_encryption(&client, bn, next).await {
                                                    Ok(res) => {
                                                        synced_cfg.set(String::new());
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        if enc_enabled { "Disable default encryption" } else { "Enable AES256 encryption" }
                                    }
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 {
                            "Bucket Policy "
                            Badge {
                                label: if cfg.policy_is_public { "Public" } else { "Private" },
                                tone: if cfg.policy_is_public { StatusTone::Warn } else { StatusTone::None },
                            }
                        }
                        div {
                            p { class: "mute", style: "margin-top: 0;",
                                "S3 JSON bucket policy (`?policy`). Status badge reflects live S3 `?policyStatus`."
                            }
                            textarea {
                                class: "policy-json",
                                rows: "10",
                                placeholder: "{policy_placeholder}",
                                value: "{policy_text}",
                                oninput: move |e| policy_text.set(e.value()),
                            }
                            div { class: "row", style: "margin-top: 10px;",
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let raw = policy_text().trim().to_owned();
                                        if !raw.is_empty()
                                            && let Err(e) = serde_json::from_str::<serde_json::Value>(&raw)
                                        {
                                            on_flash.call(Flash::error(format!("invalid JSON: {e}")));
                                            return;
                                        }
                                        let client = c_pol_save.clone();
                                        let bn = b_pol_save.clone();
                                        let req = BucketPolicyPutReq {
                                            policy: (!raw.is_empty()).then_some(raw),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.save_bucket_policy(&client, bn, req).await {
                                                Ok(res) => {
                                                    synced_cfg.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save policy"
                                }
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: move |_| {
                                        let raw = policy_text();
                                        match serde_json::from_str::<serde_json::Value>(&raw)
                                            .and_then(|v| serde_json::to_string_pretty(&v))
                                        {
                                            Ok(pretty) => policy_text.set(pretty),
                                            Err(e) => on_flash.call(Flash::error(format!("invalid JSON: {e}"))),
                                        }
                                    },
                                    "Format JSON"
                                }
                                if cfg.policy.is_some() {
                                    ConfirmButton {
                                        label: "Delete policy".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c_pol_del.clone();
                                            let bn = b_pol_del.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st
                                                    .save_bucket_policy(&client, bn, BucketPolicyPutReq { policy: None })
                                                    .await
                                                {
                                                    Ok(res) => {
                                                        synced_cfg.set(String::new());
                                                        policy_text.set(String::new());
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

                    section { class: "set",
                        h3 { "Bucket Tags" }
                        div {
                            if btag_rows_now.is_empty() {
                                div { class: "mute", style: "font-size: var(--site-font-small); margin-bottom: 8px;", "No bucket tags configured." }
                            }
                            for (idx, (tk, tv)) in btag_rows_now.into_iter().enumerate() {
                                div { class: "tag-row",
                                    input {
                                        placeholder: "key",
                                        value: "{tk}",
                                        oninput: move |e| {
                                            if let Some(row) = btag_rows.write().get_mut(idx) {
                                                row.0 = e.value();
                                            }
                                        },
                                    }
                                    input {
                                        placeholder: "value",
                                        value: "{tv}",
                                        oninput: move |e| {
                                            if let Some(row) = btag_rows.write().get_mut(idx) {
                                                row.1 = e.value();
                                            }
                                        },
                                    }
                                    button {
                                        r#type: "button",
                                        class: "danger small",
                                        onclick: move |_| {
                                            let mut w = btag_rows.write();
                                            if idx < w.len() {
                                                w.remove(idx);
                                            }
                                        },
                                        "×"
                                    }
                                }
                            }
                            div { class: "row", style: "margin-top: 8px;",
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: move |_| btag_rows.write().push((String::new(), String::new())),
                                    "+ Add tag"
                                }
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: move |_| {
                                        let mut tags = BTreeMap::new();
                                        for (k, v) in btag_rows() {
                                            let kt = k.trim();
                                            if !kt.is_empty() {
                                                tags.insert(kt.to_owned(), v.trim().to_owned());
                                            }
                                        }
                                        let client = c_tags.clone();
                                        let bn = b_tags.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.save_bucket_tags(&client, bn, BucketTagsPutReq { tags }).await {
                                                Ok(res) => {
                                                    synced_cfg.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save tags"
                                }
                            }
                        }
                    }

                    section { class: "set",
                        h3 { "Lifecycle (ILM) Rules" }
                        div {
                            details { class: "reveal", open: lc_edit_idx().is_some(),
                                summary {
                                    Icon { name: "plus".to_owned(), size: 16 }
                                    if lc_edit_idx().is_some() { "Edit lifecycle rule" } else { "Add lifecycle rule" }
                                }
                                div { class: "panel",
                                    div { class: "fields",
                                        label { "rule ID" }
                                        input {
                                            placeholder: "optional, e.g. expire-tmp",
                                            value: "{lc_id}",
                                            oninput: move |e| lc_id.set(e.value()),
                                        }
                                        label { "prefix (optional)" }
                                        input {
                                            placeholder: "e.g. tmp/ or logs/ (blank = all)",
                                            value: "{lc_prefix}",
                                            oninput: move |e| lc_prefix.set(e.value()),
                                        }
                                        label { "status" }
                                        select {
                                            value: "{lc_status}",
                                            onchange: move |e| lc_status.set(e.value()),
                                            option { value: "Enabled", "Enabled" }
                                            option { value: "Disabled", "Disabled" }
                                        }
                                        label { "expire objects (days)" }
                                        input {
                                            r#type: "number",
                                            min: "1",
                                            max: "36500",
                                            placeholder: "optional, e.g. 30",
                                            value: "{lc_expiry_days}",
                                            oninput: move |e| lc_expiry_days.set(e.value()),
                                        }
                                        label { "expire noncurrent versions (days)" }
                                        input {
                                            r#type: "number",
                                            min: "1",
                                            max: "36500",
                                            placeholder: "optional, e.g. 14",
                                            value: "{lc_noncurrent_days}",
                                            oninput: move |e| lc_noncurrent_days.set(e.value()),
                                        }
                                        label { "abort incomplete multipart (days)" }
                                        input {
                                            r#type: "number",
                                            min: "1",
                                            max: "36500",
                                            placeholder: "optional, e.g. 7",
                                            value: "{lc_abort_mpu_days}",
                                            oninput: move |e| lc_abort_mpu_days.set(e.value()),
                                        }
                                        label { "min object size (bytes)" }
                                        input {
                                            r#type: "number",
                                            min: "0",
                                            placeholder: "optional (ObjectSizeGreaterThan)",
                                            value: "{lc_size_gt}",
                                            oninput: move |e| lc_size_gt.set(e.value()),
                                        }
                                        label { "max object size (bytes)" }
                                        input {
                                            r#type: "number",
                                            min: "1",
                                            placeholder: "optional (ObjectSizeLessThan)",
                                            value: "{lc_size_lt}",
                                            oninput: move |e| lc_size_lt.set(e.value()),
                                        }
                                        span {}
                                        div { class: "row",
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let parse_opt_u32 = |s: &str, name: &str| -> Result<Option<u32>, String> {
                                                        let t = s.trim();
                                                        if t.is_empty() {
                                                            return Ok(None);
                                                        }
                                                        let v = t.parse::<u32>().map_err(|_| format!("{name} must be an integer"))?;
                                                        if v == 0 || v > 36_500 {
                                                            return Err(format!("{name} must be 1..36500"));
                                                        }
                                                        Ok(Some(v))
                                                    };
                                                    let parse_opt_u64 = |s: &str, name: &str| -> Result<Option<u64>, String> {
                                                        let t = s.trim();
                                                        if t.is_empty() {
                                                            return Ok(None);
                                                        }
                                                        t.parse::<u64>().map(Some).map_err(|_| format!("{name} must be a byte integer"))
                                                    };
                                                    let expiry_days = match parse_opt_u32(&lc_expiry_days(), "expiry days") {
                                                        Ok(v) => v,
                                                        Err(m) => { on_flash.call(Flash::error(m)); return; }
                                                    };
                                                    let noncurrent_expiry_days = match parse_opt_u32(&lc_noncurrent_days(), "noncurrent days") {
                                                        Ok(v) => v,
                                                        Err(m) => { on_flash.call(Flash::error(m)); return; }
                                                    };
                                                    let abort_incomplete_multipart_days = match parse_opt_u32(&lc_abort_mpu_days(), "abort multipart days") {
                                                        Ok(v) => v,
                                                        Err(m) => { on_flash.call(Flash::error(m)); return; }
                                                    };
                                                    let object_size_greater_than = match parse_opt_u64(&lc_size_gt(), "min size") {
                                                        Ok(v) => v,
                                                        Err(m) => { on_flash.call(Flash::error(m)); return; }
                                                    };
                                                    let object_size_less_than = match parse_opt_u64(&lc_size_lt(), "max size") {
                                                        Ok(v) => v,
                                                        Err(m) => { on_flash.call(Flash::error(m)); return; }
                                                    };
                                                    if expiry_days.is_none()
                                                        && noncurrent_expiry_days.is_none()
                                                        && abort_incomplete_multipart_days.is_none()
                                                    {
                                                        on_flash.call(Flash::error("set at least one action (expiry, noncurrent, or abort multipart days)"));
                                                        return;
                                                    }
                                                    let mut next_rules = existing_lc.clone();
                                                    let next_idx = next_rules.len() + 1;
                                                    let id = if lc_id().trim().is_empty() {
                                                        format!("rule-{next_idx}")
                                                    } else {
                                                        lc_id().trim().to_owned()
                                                    };
                                                    let rule = LifecycleRule {
                                                        id,
                                                        prefix: lc_prefix().trim().to_owned(),
                                                        status: lc_status(),
                                                        expiry_days,
                                                        expiry_date: None,
                                                        noncurrent_expiry_days,
                                                        abort_incomplete_multipart_days,
                                                        object_size_greater_than,
                                                        object_size_less_than,
                                                        filter_tags: BTreeMap::new(),
                                                        storage_class: None,
                                                    };
                                                    if let Some(edit_i) = lc_edit_idx()
                                                        && edit_i < next_rules.len()
                                                    {
                                                        next_rules[edit_i] = rule;
                                                    } else {
                                                        next_rules.push(rule);
                                                    }
                                                    let client = c_lc_save.clone();
                                                    let bn = b_lc_save.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.save_lifecycle(&client, bn, LifecyclePutReq { rules: next_rules }).await {
                                                            Ok(res) => {
                                                                lc_edit_idx.set(None);
                                                                lc_id.set(String::new());
                                                                lc_prefix.set(String::new());
                                                                lc_status.set("Enabled".to_owned());
                                                                lc_expiry_days.set(String::new());
                                                                lc_noncurrent_days.set(String::new());
                                                                lc_abort_mpu_days.set(String::new());
                                                                lc_size_gt.set(String::new());
                                                                lc_size_lt.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                if lc_edit_idx().is_some() { "Update rule" } else { "Add rule" }
                                            }
                                            if lc_edit_idx().is_some() {
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        lc_edit_idx.set(None);
                                                        lc_id.set(String::new());
                                                        lc_prefix.set(String::new());
                                                        lc_status.set("Enabled".to_owned());
                                                        lc_expiry_days.set(String::new());
                                                        lc_noncurrent_days.set(String::new());
                                                        lc_abort_mpu_days.set(String::new());
                                                        lc_size_gt.set(String::new());
                                                        lc_size_lt.set(String::new());
                                                    },
                                                    "Cancel"
                                                }
                                            }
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
                                            th { "filter" }
                                            th { "actions" }
                                            th { "status" }
                                            th { class: "num", "" }
                                        }
                                    }
                                    tbody {
                                        for (idx, r) in cfg.lifecycle_rules.iter().enumerate() {
                                            {
                                                let rule_clone = r.clone();
                                                let rule_id = r.id.clone();
                                                let all_rules_toggle = cfg.lifecycle_rules.clone();
                                                let all_rules_rm = cfg.lifecycle_rules.clone();
                                                let c_toggle = transport.clone();
                                                let b_toggle = bucket.clone();
                                                let c_rm = transport.clone();
                                                let b_rm = bucket.clone();
                                                let enabled = r.status.eq_ignore_ascii_case("enabled");
                                                let st_tone = if enabled { StatusTone::Ok } else { StatusTone::None };
                                                let display_id = if r.id.is_empty() { "—" } else { r.id.as_str() };
                                                let mut act_parts: Vec<String> = Vec::new();
                                                if let Some(d) = r.expiry_days {
                                                    act_parts.push(format!("expire {d}d"));
                                                } else if let Some(ref dt) = r.expiry_date {
                                                    act_parts.push(format!("expire {dt}"));
                                                }
                                                if let Some(nc) = r.noncurrent_expiry_days {
                                                    act_parts.push(format!("noncurrent {nc}d"));
                                                }
                                                if let Some(mpu) = r.abort_incomplete_multipart_days {
                                                    act_parts.push(format!("abort MPU {mpu}d"));
                                                }
                                                let act_str = if act_parts.is_empty() { "—".to_owned() } else { act_parts.join(" · ") };

                                                let mut size_notes: Vec<String> = Vec::new();
                                                if let Some(gt) = r.object_size_greater_than {
                                                    size_notes.push(format!(">{}", format_bytes(gt)));
                                                }
                                                if let Some(lt) = r.object_size_less_than {
                                                    size_notes.push(format!("<{}", format_bytes(lt)));
                                                }
                                                let size_note = size_notes.join(" ");

                                                rsx! {
                                                    tr {
                                                        td { code { "{display_id}" } }
                                                        td {
                                                            if r.prefix.is_empty() {
                                                                span { class: "mute", "*" }
                                                            } else {
                                                                code { "{r.prefix}" }
                                                            }
                                                            if !size_note.is_empty() {
                                                                " "
                                                                span { class: "chip", "{size_note}" }
                                                            }
                                                        }
                                                        td { "{act_str}" }
                                                        td { Badge { label: r.status.clone(), tone: st_tone } }
                                                        td { class: "num",
                                                            span { class: "actions",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        lc_edit_idx.set(Some(idx));
                                                                        lc_id.set(rule_clone.id.clone());
                                                                        lc_prefix.set(rule_clone.prefix.clone());
                                                                        lc_status.set(if rule_clone.status.is_empty() { "Enabled".to_owned() } else { rule_clone.status.clone() });
                                                                        lc_expiry_days.set(rule_clone.expiry_days.map(|v| v.to_string()).unwrap_or_default());
                                                                        lc_noncurrent_days.set(rule_clone.noncurrent_expiry_days.map(|v| v.to_string()).unwrap_or_default());
                                                                        lc_abort_mpu_days.set(rule_clone.abort_incomplete_multipart_days.map(|v| v.to_string()).unwrap_or_default());
                                                                        lc_size_gt.set(rule_clone.object_size_greater_than.map(|v| v.to_string()).unwrap_or_default());
                                                                        lc_size_lt.set(rule_clone.object_size_less_than.map(|v| v.to_string()).unwrap_or_default());
                                                                    },
                                                                    "Edit"
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let mut updated = all_rules_toggle.clone();
                                                                        if let Some(item) = updated.get_mut(idx) {
                                                                            item.status = if enabled { "Disabled".to_owned() } else { "Enabled".to_owned() };
                                                                        }
                                                                        let client = c_toggle.clone();
                                                                        let bn = b_toggle.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.save_lifecycle(&client, bn, LifecyclePutReq { rules: updated }).await {
                                                                                Ok(_) => on_flash.call(Flash::success("toggled lifecycle rule")),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    if enabled { "Disable" } else { "Enable" }
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "danger small",
                                                                    onclick: move |_| {
                                                                        let remaining: Vec<LifecycleRule> = all_rules_rm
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
                            details { class: "reveal", open: cors_edit_idx().is_some(),
                                summary {
                                    Icon { name: "plus".to_owned(), size: 16 }
                                    if cors_edit_idx().is_some() { "Edit CORS rule" } else { "Add CORS rule" }
                                }
                                div { class: "panel",
                                    div { class: "fields",
                                        label { "allowed origins" }
                                        input {
                                            placeholder: "comma-separated, e.g. https://app.example.com, *",
                                            value: "{cors_origins}",
                                            oninput: move |e| cors_origins.set(e.value()),
                                        }
                                        label { "allowed methods" }
                                        div { class: "inline-chips",
                                            label { class: "check", input { r#type: "checkbox", checked: cors_get(), onchange: move |_| cors_get.set(!cors_get()) } "GET" }
                                            label { class: "check", input { r#type: "checkbox", checked: cors_put(), onchange: move |_| cors_put.set(!cors_put()) } "PUT" }
                                            label { class: "check", input { r#type: "checkbox", checked: cors_post(), onchange: move |_| cors_post.set(!cors_post()) } "POST" }
                                            label { class: "check", input { r#type: "checkbox", checked: cors_delete(), onchange: move |_| cors_delete.set(!cors_delete()) } "DELETE" }
                                            label { class: "check", input { r#type: "checkbox", checked: cors_head(), onchange: move |_| cors_head.set(!cors_head()) } "HEAD" }
                                        }
                                        label { "allowed headers" }
                                        input {
                                            placeholder: "comma-separated, e.g. *",
                                            value: "{cors_headers}",
                                            oninput: move |e| cors_headers.set(e.value()),
                                        }
                                        label { "expose headers" }
                                        input {
                                            placeholder: "comma-separated, e.g. ETag, x-amz-version-id",
                                            value: "{cors_expose}",
                                            oninput: move |e| cors_expose.set(e.value()),
                                        }
                                        label { "max age (seconds)" }
                                        input {
                                            r#type: "number",
                                            min: "0",
                                            placeholder: "e.g. 3600",
                                            value: "{cors_max_age}",
                                            oninput: move |e| cors_max_age.set(e.value()),
                                        }
                                        span {}
                                        div { class: "row",
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let origins = split_csv_list(&cors_origins());
                                                    if origins.is_empty() {
                                                        on_flash.call(Flash::error("at least one allowed origin is required"));
                                                        return;
                                                    }
                                                    let mut methods = Vec::new();
                                                    if cors_get() { methods.push("GET".to_owned()); }
                                                    if cors_put() { methods.push("PUT".to_owned()); }
                                                    if cors_post() { methods.push("POST".to_owned()); }
                                                    if cors_delete() { methods.push("DELETE".to_owned()); }
                                                    if cors_head() { methods.push("HEAD".to_owned()); }
                                                    if methods.is_empty() {
                                                        on_flash.call(Flash::error("select at least one HTTP method"));
                                                        return;
                                                    }
                                                    let max_age_seconds = if cors_max_age().trim().is_empty() {
                                                        None
                                                    } else {
                                                        match cors_max_age().trim().parse::<u64>() {
                                                            Ok(v) => Some(v),
                                                            Err(_) => {
                                                                on_flash.call(Flash::error("max age must be a non-negative integer"));
                                                                return;
                                                            }
                                                        }
                                                    };
                                                    let rule = CorsRule {
                                                        origins,
                                                        methods,
                                                        headers: split_csv_list(&cors_headers()),
                                                        expose_headers: split_csv_list(&cors_expose()),
                                                        max_age_seconds,
                                                    };
                                                    let mut next_rules = existing_cors.clone();
                                                    if let Some(ei) = cors_edit_idx()
                                                        && ei < next_rules.len()
                                                    {
                                                        next_rules[ei] = rule;
                                                    } else {
                                                        next_rules.push(rule);
                                                    }
                                                    let client = c_cors_save.clone();
                                                    let bn = b_cors_save.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.save_cors(&client, bn, CorsPutReq { rules: next_rules }).await {
                                                            Ok(res) => {
                                                                cors_edit_idx.set(None);
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                if cors_edit_idx().is_some() { "Update CORS rule" } else { "Add CORS rule" }
                                            }
                                            if cors_edit_idx().is_some() {
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| cors_edit_idx.set(None),
                                                    "Cancel"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if cfg.cors_rules.is_empty() {
                                div { class: "empty", "no CORS rules configured" }
                            } else {
                                table {
                                    thead { tr { th { "origins" } th { "methods" } th { "headers" } th { "expose" } th { "max age" } th { class: "num", "" } } }
                                    tbody {
                                        for (idx, r) in cfg.cors_rules.iter().enumerate() {
                                            {
                                                let rule_edit = r.clone();
                                                let all_cors_rm = cfg.cors_rules.clone();
                                                let c_rm = transport.clone();
                                                let b_rm = bucket.clone();
                                                let origins = if r.origins.is_empty() { "*".to_owned() } else { r.origins.join(", ") };
                                                let methods = if r.methods.is_empty() { "—".to_owned() } else { r.methods.join(", ") };
                                                let headers = if r.headers.is_empty() { "—".to_owned() } else { r.headers.join(", ") };
                                                let expose = if r.expose_headers.is_empty() { "—".to_owned() } else { r.expose_headers.join(", ") };
                                                let max_age = r.max_age_seconds.map(|s| format!("{s}s")).unwrap_or_else(|| "—".to_owned());
                                                rsx! {
                                                    tr {
                                                        td { code { "{origins}" } }
                                                        td { "{methods}" }
                                                        td { "{headers}" }
                                                        td { "{expose}" }
                                                        td { "{max_age}" }
                                                        td { class: "num",
                                                            span { class: "actions",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        cors_edit_idx.set(Some(idx));
                                                                        cors_origins.set(rule_edit.origins.join(", "));
                                                                        cors_get.set(rule_edit.methods.iter().any(|m| m.eq_ignore_ascii_case("GET")));
                                                                        cors_put.set(rule_edit.methods.iter().any(|m| m.eq_ignore_ascii_case("PUT")));
                                                                        cors_post.set(rule_edit.methods.iter().any(|m| m.eq_ignore_ascii_case("POST")));
                                                                        cors_delete.set(rule_edit.methods.iter().any(|m| m.eq_ignore_ascii_case("DELETE")));
                                                                        cors_head.set(rule_edit.methods.iter().any(|m| m.eq_ignore_ascii_case("HEAD")));
                                                                        cors_headers.set(rule_edit.headers.join(", "));
                                                                        cors_expose.set(rule_edit.expose_headers.join(", "));
                                                                        cors_max_age.set(rule_edit.max_age_seconds.map(|v| v.to_string()).unwrap_or_default());
                                                                    },
                                                                    "Edit"
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "danger small",
                                                                    onclick: move |_| {
                                                                        let remaining: Vec<CorsRule> = all_cors_rm
                                                                            .iter()
                                                                            .enumerate()
                                                                            .filter(|(i, _)| *i != idx)
                                                                            .map(|(_, item)| item.clone())
                                                                            .collect();
                                                                        let client = c_rm.clone();
                                                                        let bn = b_rm.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.save_cors(&client, bn, CorsPutReq { rules: remaining }).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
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

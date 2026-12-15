//! Access keys and ephemeral STS credentials management page with scoped `SiloAccess` policy builder.

use crate::protocol::{
    CreateAccessKeyReq, SiloAccess, SiloBucketPermissions, SiloPrefixPermissions, StsCredentialsReq,
};
use crate::state::{LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::parse_iso_to_epoch;
use halo_plugin::{
    kit::{
        Badge, ConfirmButton, CopyButton, EmptyState, Icon, PageBand, RelativeTime, SkeletonRows,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[derive(Clone, Default, PartialEq, Eq)]
struct BucketRuleRow {
    pattern: String,
    read: bool,
    write: bool,
    delete: bool,
    admin: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct PrefixRuleRow {
    pattern: String,
    read: bool,
    write: bool,
    delete: bool,
}

fn build_silo_access(
    scoped: bool,
    create_bucket: bool,
    bucket_rows: &[BucketRuleRow],
    prefix_rows: &[PrefixRuleRow],
) -> Result<Option<SiloAccess>, String> {
    if !scoped {
        return Ok(None);
    }
    let mut buckets = BTreeMap::new();
    for r in bucket_rows {
        let pat = r.pattern.trim();
        if pat.is_empty() {
            continue;
        }
        if pat.contains('/') {
            return Err(format!("bucket rule '{pat}' must not contain '/'"));
        }
        if !(r.read || r.write || r.delete || r.admin) {
            return Err(format!("bucket rule '{pat}' needs at least one permission"));
        }
        buckets.insert(
            pat.to_owned(),
            SiloBucketPermissions {
                read: r.read,
                write: r.write,
                delete: r.delete,
                admin: r.admin,
            },
        );
    }
    let mut prefixes = BTreeMap::new();
    for r in prefix_rows {
        let pat = r.pattern.trim();
        if pat.is_empty() {
            continue;
        }
        let Some((b, k)) = pat.split_once('/') else {
            return Err(format!(
                "prefix rule '{pat}' must be formatted as <bucket>/<prefix*>"
            ));
        };
        if b.is_empty() || k.is_empty() {
            return Err(format!(
                "prefix rule '{pat}' needs both bucket and prefix segments"
            ));
        }
        if !(r.read || r.write || r.delete) {
            return Err(format!("prefix rule '{pat}' needs at least one permission"));
        }
        prefixes.insert(
            pat.to_owned(),
            SiloPrefixPermissions {
                read: r.read,
                write: r.write,
                delete: r.delete,
            },
        );
    }
    let access = SiloAccess {
        create_bucket,
        buckets,
        prefixes,
    };
    if access.is_empty() {
        return Err(
            "scoped policy requires create_bucket or at least one bucket/prefix rule".to_owned(),
        );
    }
    Ok(Some(access))
}

#[component]
fn ScopePolicyBuilder(
    mut scoped: Signal<bool>,
    mut create_bucket: Signal<bool>,
    mut bucket_rows: Signal<Vec<BucketRuleRow>>,
    mut prefix_rows: Signal<Vec<PrefixRuleRow>>,
) -> Element {
    let b_rows = bucket_rows();
    let p_rows = prefix_rows();

    rsx! {
        label { "access scope" }
        div { class: "seg",
            button {
                r#type: "button",
                class: if !scoped() { "on" } else { "" },
                onclick: move |_| scoped.set(false),
                "Full access"
            }
            button {
                r#type: "button",
                class: if scoped() { "on" } else { "" },
                onclick: move |_| scoped.set(true),
                "Scoped policy"
            }
        }
        if scoped() {
            label { "bucket creation" }
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: create_bucket(),
                    onchange: move |_| create_bucket.set(!create_bucket()),
                }
                "allow creating new buckets (create_bucket)"
            }

            label { "bucket rules" }
            div { class: "scope-list",
                for (idx, row) in b_rows.into_iter().enumerate() {
                    div { class: "scope-row",
                        input {
                            placeholder: "bucket glob (e.g. backups-*)",
                            value: "{row.pattern}",
                            oninput: move |e| {
                                if let Some(r) = bucket_rows.write().get_mut(idx) {
                                    r.pattern = e.value();
                                }
                            },
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.read,
                                onchange: move |_| {
                                    if let Some(r) = bucket_rows.write().get_mut(idx) {
                                        r.read = !r.read;
                                    }
                                },
                            }
                            "read"
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.write,
                                onchange: move |_| {
                                    if let Some(r) = bucket_rows.write().get_mut(idx) {
                                        r.write = !r.write;
                                    }
                                },
                            }
                            "write"
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.delete,
                                onchange: move |_| {
                                    if let Some(r) = bucket_rows.write().get_mut(idx) {
                                        r.delete = !r.delete;
                                    }
                                },
                            }
                            "delete"
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.admin,
                                onchange: move |_| {
                                    if let Some(r) = bucket_rows.write().get_mut(idx) {
                                        r.admin = !r.admin;
                                    }
                                },
                            }
                            "admin"
                        }
                        button {
                            r#type: "button",
                            class: "danger small",
                            onclick: move |_| {
                                let mut w = bucket_rows.write();
                                if idx < w.len() {
                                    w.remove(idx);
                                }
                            },
                            "×"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        bucket_rows.write().push(BucketRuleRow {
                            read: true,
                            ..Default::default()
                        });
                    },
                    "+ Add bucket rule"
                }
            }

            label { "prefix rules" }
            div { class: "scope-list",
                for (idx, row) in p_rows.into_iter().enumerate() {
                    div { class: "scope-row",
                        input {
                            placeholder: "bucket/prefix* (e.g. media/uploads/*)",
                            value: "{row.pattern}",
                            oninput: move |e| {
                                if let Some(r) = prefix_rows.write().get_mut(idx) {
                                    r.pattern = e.value();
                                }
                            },
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.read,
                                onchange: move |_| {
                                    if let Some(r) = prefix_rows.write().get_mut(idx) {
                                        r.read = !r.read;
                                    }
                                },
                            }
                            "read"
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.write,
                                onchange: move |_| {
                                    if let Some(r) = prefix_rows.write().get_mut(idx) {
                                        r.write = !r.write;
                                    }
                                },
                            }
                            "write"
                        }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: row.delete,
                                onchange: move |_| {
                                    if let Some(r) = prefix_rows.write().get_mut(idx) {
                                        r.delete = !r.delete;
                                    }
                                },
                            }
                            "delete"
                        }
                        button {
                            r#type: "button",
                            class: "danger small",
                            onclick: move |_| {
                                let mut w = prefix_rows.write();
                                if idx < w.len() {
                                    w.remove(idx);
                                }
                            },
                            "×"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        prefix_rows.write().push(PrefixRuleRow {
                            read: true,
                            ..Default::default()
                        });
                    },
                    "+ Add prefix rule"
                }
            }
        }
    }
}

#[component]
pub fn KeysView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    #[props(default)] initial_drawer: Option<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    // Long-lived access key creation state.
    let mut key_name = use_signal(String::new);
    let mut key_ttl = use_signal(|| "90d".to_owned());
    let key_scoped = use_signal(|| false);
    let key_create_bucket = use_signal(|| false);
    let key_bucket_rows = use_signal(Vec::<BucketRuleRow>::new);
    let key_prefix_rows = use_signal(Vec::<PrefixRuleRow>::new);
    let mut creating = use_signal(|| false);

    // Ephemeral STS credential minting state.
    let mut sts_ttl = use_signal(|| "3600".to_owned());
    let sts_scoped = use_signal(|| false);
    let sts_create_bucket = use_signal(|| false);
    let sts_bucket_rows = use_signal(Vec::<BucketRuleRow>::new);
    let sts_prefix_rows = use_signal(Vec::<PrefixRuleRow>::new);
    let mut minting = use_signal(|| false);
    let mut sts_format = use_signal(|| "env");

    let open_key_drawer = initial_drawer.as_deref() == Some("new-key");
    let open_sts_drawer = initial_drawer.as_deref() == Some("mint-sts");

    let current = store.read().clone();
    let visible = current.visible_keys();

    rsx! {
        PageBand {
            title: "Access Keys".to_owned(),
            icon: "key".to_owned(),
            summary: Some(rsx! {
                Badge { label: format!("{} keys", visible.len()), tone: StatusTone::None }
            }),
        }

        if let Some(created) = &current.last_created_key {
            div { class: "cred-banner",
                div { class: "top",
                    h4 { "Access key created — save the secret key now (shown once)" }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| store.write().last_created_key = None,
                        "dismiss"
                    }
                }
                div { class: "cred-row",
                    span { "Access key:" }
                    code { "{created.access_key_id}" }
                    CopyButton { text: created.access_key_id.clone(), title: "Copy access key".to_owned() }
                }
                div { class: "cred-row",
                    span { "Secret key:" }
                    code { "{created.secret_access_key}" }
                    CopyButton { text: created.secret_access_key.clone(), title: "Copy secret key".to_owned() }
                }
                if let Some(exp) = &created.expires_at {
                    div { class: "cred-row mute", "Expires: {exp}" }
                }
            }
        }

        if let Some(sts) = &current.last_sts_creds {
            {
                let env_snippet = format!(
                    "export AWS_ACCESS_KEY_ID=\"{}\"\nexport AWS_SECRET_ACCESS_KEY=\"{}\"\nexport AWS_SESSION_TOKEN=\"{}\"\nexport AWS_DEFAULT_REGION=\"{}\"\nexport AWS_ENDPOINT_URL=\"{}\"",
                    sts.access_key_id, sts.secret_access_key, sts.session_token, sts.region, sts.endpoint
                );
                let profile_snippet = format!(
                    "[silo-sts]\naws_access_key_id = {}\naws_secret_access_key = {}\naws_session_token = {}\nregion = {}\nendpoint_url = {}",
                    sts.access_key_id, sts.secret_access_key, sts.session_token, sts.region, sts.endpoint
                );
                let json_snippet = serde_json::to_string_pretty(&serde_json::json!({
                    "access_key_id": sts.access_key_id,
                    "secret_access_key": sts.secret_access_key,
                    "session_token": sts.session_token,
                    "expires_at": sts.expires_at,
                    "region": sts.region,
                    "endpoint": sts.endpoint,
                }))
                .unwrap_or_default();
                let active_snippet = match sts_format() {
                    "profile" => profile_snippet,
                    "json" => json_snippet,
                    _ => env_snippet,
                };
                rsx! {
                    div { class: "cred-banner",
                        div { class: "top",
                            h4 { "Ephemeral STS session credentials minted" }
                            span { class: "inline-chips",
                                Badge { label: "temporary", tone: StatusTone::Warn }
                                RelativeTime { ts: Some(sts.expires_at), title: format!("expires at {}", sts.expires_at) }
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: move |_| store.write().last_sts_creds = None,
                                    "dismiss"
                                }
                            }
                        }
                        div { class: "cli-head", style: "margin-top: 8px;",
                            div { class: "seg",
                                button {
                                    r#type: "button",
                                    class: if sts_format() == "env" { "on" } else { "" },
                                    onclick: move |_| sts_format.set("env"),
                                    "env"
                                }
                                button {
                                    r#type: "button",
                                    class: if sts_format() == "profile" { "on" } else { "" },
                                    onclick: move |_| sts_format.set("profile"),
                                    "aws-profile"
                                }
                                button {
                                    r#type: "button",
                                    class: if sts_format() == "json" { "on" } else { "" },
                                    onclick: move |_| sts_format.set("json"),
                                    "JSON"
                                }
                            }
                            CopyButton { text: active_snippet.clone(), title: "Copy STS credentials".to_owned() }
                        }
                        pre { class: "cli-code", "{active_snippet}" }
                    }
                }
            }
        }

        details { class: "reveal", open: open_key_drawer,
            summary {
                Icon { name: "plus".to_owned(), size: 16 }
                "Create access key"
            }
            div { class: "panel",
                div { class: "fields",
                    label { "key name" }
                    input {
                        placeholder: "e.g. restic-backup",
                        value: "{key_name}",
                        oninput: move |e| key_name.set(e.value()),
                    }
                    label { "TTL" }
                    select {
                        value: "{key_ttl}",
                        onchange: move |e| key_ttl.set(e.value()),
                        option { value: "1d", "1 day" }
                        option { value: "7d", "7 days" }
                        option { value: "30d", "30 days" }
                        option { value: "90d", "90 days" }
                        option { value: "1y", "1 year" }
                        option { value: "never", "Never expires" }
                    }
                    ScopePolicyBuilder {
                        scoped: key_scoped,
                        create_bucket: key_create_bucket,
                        bucket_rows: key_bucket_rows,
                        prefix_rows: key_prefix_rows,
                    }
                    span {}
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "small",
                                disabled: creating(),
                                onclick: move |_| {
                                    let name = key_name().trim().to_owned();
                                    if name.is_empty() {
                                        on_flash.call(Flash::error("key name is required"));
                                        return;
                                    }
                                    let access = match build_silo_access(
                                        key_scoped(),
                                        key_create_bucket(),
                                        &key_bucket_rows(),
                                        &key_prefix_rows(),
                                    ) {
                                        Ok(a) => a,
                                        Err(msg) => {
                                            on_flash.call(Flash::error(msg));
                                            return;
                                        }
                                    };
                                    let ttl_seconds = match key_ttl().as_str() {
                                        "1d" => Some(86_400),
                                        "7d" => Some(7 * 86_400),
                                        "30d" => Some(30 * 86_400),
                                        "90d" => Some(90 * 86_400),
                                        "1y" => Some(365 * 86_400),
                                        _ => None,
                                    };
                                    creating.set(true);
                                    let client = c.clone();
                                    let req = CreateAccessKeyReq {
                                        name,
                                        ttl_seconds,
                                        access,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_key(&client, req).await {
                                            Ok(created) => {
                                                key_name.set(String::new());
                                                on_flash.call(Flash::success(format!("created access key {}", created.access_key_id)));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                        creating.set(false);
                                    });
                                },
                                if creating() { "Creating…" } else { "Create access key" }
                            }
                        }
                    }
                }
            }
        }

        details { class: "reveal ghost", open: open_sts_drawer,
            summary {
                Icon { name: "key".to_owned(), size: 16 }
                "Mint ephemeral STS credentials"
            }
            div { class: "panel",
                div { class: "fields",
                    label { "session TTL (60..43200s)" }
                    select {
                        value: "{sts_ttl}",
                        onchange: move |e| sts_ttl.set(e.value()),
                        option { value: "300", "5 minutes" }
                        option { value: "900", "15 minutes" }
                        option { value: "3600", "1 hour" }
                        option { value: "14400", "4 hours" }
                        option { value: "43200", "12 hours (max)" }
                    }
                    ScopePolicyBuilder {
                        scoped: sts_scoped,
                        create_bucket: sts_create_bucket,
                        bucket_rows: sts_bucket_rows,
                        prefix_rows: sts_prefix_rows,
                    }
                    span {}
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "small",
                                disabled: minting(),
                                onclick: move |_| {
                                    let ttl = sts_ttl().trim().parse::<u64>().unwrap_or(3600).clamp(60, 43_200);
                                    let access = match build_silo_access(
                                        sts_scoped(),
                                        sts_create_bucket(),
                                        &sts_bucket_rows(),
                                        &sts_prefix_rows(),
                                    ) {
                                        Ok(a) => a,
                                        Err(msg) => {
                                            on_flash.call(Flash::error(msg));
                                            return;
                                        }
                                    };
                                    minting.set(true);
                                    let client = c.clone();
                                    let req = StsCredentialsReq {
                                        ttl_seconds: Some(ttl),
                                        access,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.mint_sts_credentials(&client, req).await {
                                            Ok(_) => on_flash.call(Flash::success("minted temporary STS credentials")),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                        minting.set(false);
                                    });
                                },
                                if minting() { "Minting…" } else { "Mint STS credentials" }
                            }
                        }
                    }
                }
            }
        }

        div { class: "tb",
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: current.show_revoked_keys,
                    onchange: move |_| {
                        let mut w = store.write();
                        w.show_revoked_keys = !w.show_revoked_keys;
                    }
                }
                "Show revoked keys"
            }
        }

        section { class: "set",
            h3 { "Service & Access Keys" }
            div {
                match &current.keys {
                    LoadState::Error(e) => rsx! { div { class: "warn-note", "access keys: {e}" } },
                    LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
                    LoadState::Ready(_) => rsx! {
                        if visible.is_empty() {
                            EmptyState {
                                icon: "key".to_owned(),
                                title: "No access keys".to_owned(),
                                hint: "Create a long-lived access key or mint ephemeral STS credentials above.".to_owned(),
                            }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "access key" }
                                        th { "owner" }
                                        th { "name" }
                                        th { "status" }
                                        th { "created" }
                                        th { "last used" }
                                        th { "expires" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for k in visible {
                                        {
                                            let ak = k.access_key_id.clone();
                                            let c = transport.clone();
                                            let display_name = if k.name.is_empty() { "—" } else { k.name.as_str() };
                                            let (status_label, status_tone) = if k.revoked {
                                                ("revoked", StatusTone::Fail)
                                            } else {
                                                ("active", StatusTone::Ok)
                                            };
                                            let owner = if k.owner_sub.is_empty() { "—" } else { k.owner_sub.as_str() };
                                            let created_ts = k.created_at.as_deref().and_then(parse_iso_to_epoch);
                                            let used_ts = k.last_used_at.as_deref().and_then(parse_iso_to_epoch);
                                            let expires_ts = k.expires_at.as_deref().and_then(parse_iso_to_epoch);
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Access key",
                                                        code { "{k.access_key_id}" }
                                                        " "
                                                        CopyButton { text: k.access_key_id.clone(), title: "Copy access key ID".to_owned() }
                                                    }
                                                    td { "data-label": "Owner", "{owner}" }
                                                    td { "data-label": "Name", "{display_name}" }
                                                    td { "data-label": "Status", Badge { label: status_label, tone: status_tone } }
                                                    td { "data-label": "Created", class: "mute",
                                                        if created_ts.is_some() {
                                                            RelativeTime { ts: created_ts, title: k.created_at.clone().unwrap_or_default() }
                                                        } else {
                                                            "{k.created_at.as_deref().unwrap_or(\"—\")}"
                                                        }
                                                    }
                                                    td { "data-label": "Last used", class: "mute",
                                                        if used_ts.is_some() {
                                                            RelativeTime { ts: used_ts, title: k.last_used_at.clone().unwrap_or_default() }
                                                        } else {
                                                            "never"
                                                        }
                                                    }
                                                    td { "data-label": "Expires", class: "mute",
                                                        if expires_ts.is_some() {
                                                            RelativeTime { ts: expires_ts, title: k.expires_at.clone().unwrap_or_default() }
                                                        } else {
                                                            "{k.expires_at.as_deref().unwrap_or(\"never\")}"
                                                        }
                                                    }
                                                    td { "data-label": "", class: "num",
                                                        span { class: "actions",
                                                            if !k.revoked {
                                                                ConfirmButton {
                                                                    label: "Revoke".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c.clone();
                                                                        let id = ak.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.revoke_key(&client, id).await {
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
                    },
                }
            }
        }
    }
}

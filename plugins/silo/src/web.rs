//! Dioxus web plugin and views for the `silo` (S3 object storage) app.

use crate::protocol::{CreateAccessKeyReq, CreateBucketReq, PresignReq};
use crate::state::{LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel, StatGrid},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

pub struct SiloWebPlugin;

impl HaloWebPlugin for SiloWebPlugin {
    fn id(&self) -> &'static str {
        "silo"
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
            SiloView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

#[component]
pub fn SiloView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(SiloStore::default);
    let mut loaded = use_signal(|| false);
    let mut new_bucket = use_signal(String::new);
    let mut new_public = use_signal(|| false);
    let mut key_name = use_signal(String::new);
    let mut key_scopes = use_signal(|| "s3:read:*".to_owned());

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                st.load_keys(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "silo" }
                div { class: "summary", "S3-compatible object storage · scoped STS share links · lifecycle & keys" }
            }
        }

        if active_tab == "ssh" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else if active_tab == "keys" {
            section { class: "set",
                h3 { "Create Scoped S3 Access Key" }
                div { class: "body",
                    div { class: "fields",
                        label { "Name" }
                        input { placeholder: "ci-artifacts", value: "{key_name}", oninput: move |e| key_name.set(e.value()) }
                        label { "Scopes (comma-separated)" }
                        input { value: "{key_scopes}", oninput: move |e| key_scopes.set(e.value()) }
                    }
                    div { class: "tb", style: "margin-top: 10px;",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let scopes: Vec<String> = key_scopes()
                                            .split(',')
                                            .map(|s| s.trim().to_owned())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        let req = CreateAccessKeyReq { name: key_name(), scopes, ttl_seconds: None };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_key(&client, req).await {
                                                Ok(_) => {
                                                    key_name.set(String::new());
                                                    on_flash.call(Flash::success("S3 access key minted"));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create Key"
                                }
                            }
                        }
                        label { class: "row",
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
                    if let Some(created) = &current.last_created_key {
                        div { class: "flash ok",
                            div {
                                b { "Save secret now: " }
                                code { "{created.access_key_id}" }
                                " / "
                                code { "{created.secret_access_key}" }
                            }
                        }
                    }
                }
            }
            section { class: "set",
                h3 { "S3 Access Keys" }
                div { class: "body scroll",
                    table {
                        thead { tr { th { "Access Key" } th { "Name" } th { "Status" } th { "Created" } th { "Last Used" } th { "" } } }
                        tbody {
                            for k in current.visible_keys() {
                                {
                                    let ak = k.access_key_id.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        tr {
                                            td { code { "{k.access_key_id}" } }
                                            td { "{k.name}" }
                                            td {
                                                Badge {
                                                    label: if k.revoked { "revoked" } else { "active" },
                                                    tone: if k.revoked { StatusTone::Fail } else { StatusTone::Ok }
                                                }
                                            }
                                            td { class: "mute", "{k.created_at.as_deref().unwrap_or(\"-\")}" }
                                            td { class: "mute", "{k.last_used_at.as_deref().unwrap_or(\"never\")}" }
                                            td { class: "num",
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
        } else if active_tab == "cluster" {
            if let Some(ov) = current.overview.data() {
                StatGrid {
                    items: vec![
                        ("Status".into(), ov.cluster.readyz.status.clone()),
                        ("Version".into(), ov.cluster.readyz.version.clone()),
                        ("Buckets".into(), ov.cluster.bucket_count.to_string()),
                        ("Total Used".into(), format_bytes(ov.cluster.total_used_bytes)),
                    ]
                }
                pre { "{serde_json::to_string_pretty(&ov.cluster.readyz.checks).unwrap_or_default()}" }
            }
        } else {
            section { class: "set",
                h3 { "Buckets" }
                div { class: "body",
                    div { class: "tb",
                        input {
                            placeholder: "Filter buckets...",
                            value: "{current.bucket_filter}",
                            oninput: move |e| store.write().bucket_filter = e.value(),
                        }
                        div { class: "spacer" }
                        input {
                            placeholder: "new-bucket-name",
                            value: "{new_bucket}",
                            oninput: move |e| new_bucket.set(e.value()),
                        }
                        label { class: "row",
                            input { r#type: "checkbox", checked: new_public(), onchange: move |_| new_public.set(!new_public()) }
                            "public read"
                        }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = CreateBucketReq { name: new_bucket(), public_read: new_public(), quota_bytes: None };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_bucket(&client, req).await {
                                                Ok(res) => {
                                                    new_bucket.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create Bucket"
                                }
                            }
                        }
                    }
                    table {
                        thead { tr { th { "Bucket" } th { "Visibility" } th { "Quota" } th { "Used" } th { "" } } }
                        tbody {
                            for b in current.filtered_buckets() {
                                {
                                    let bname = b.name.clone();
                                    let bdel = b.name.clone();
                                    let c_open = transport.clone();
                                    let c_del = transport.clone();
                                    rsx! {
                                        tr {
                                            td {
                                                button {
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let client = c_open.clone();
                                                        let bn = bname.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.open_bucket(&client, bn, String::new()).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{b.name}"
                                                }
                                            }
                                            td { Badge { label: if b.public_read { "public" } else { "private" }, tone: if b.public_read { StatusTone::Warn } else { StatusTone::Ok } } }
                                            td { class: "num", "{b.quota_bytes.map(format_bytes).unwrap_or_else(|| \"unlimited\".into())}" }
                                            td { class: "num", "{b.size_bytes.map(format_bytes).unwrap_or_else(|| \"-\".into())}" }
                                            td { class: "num",
                                                ConfirmButton {
                                                    label: "Delete".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c_del.clone();
                                                        let bn = bdel.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.delete_bucket(&client, bn).await {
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

            if let Some(active_bucket) = &current.active_bucket {
                section { class: "set",
                    h3 {
                        span { "Objects in {active_bucket}/{current.active_prefix}" }
                        if !current.selected_keys.is_empty() {
                            {
                                let c = transport.clone();
                                rsx! {
                                    ConfirmButton {
                                        label: format!("Delete {} selected", current.selected_keys.len()),
                                        on_confirm: move |_| {
                                            let client = c.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.delete_selected(&client).await {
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
                    div { class: "body scroll",
                        if let Some(link) = &current.share_link {
                            div { class: "flash ok",
                                span { "Share URL ({link.ttl_seconds}s): " code { "{link.url}" } }
                            }
                        }
                        match &current.objects {
                            LoadState::Ready(list) => rsx! {
                                if list.entries.is_empty() {
                                    div { class: "empty", "Empty prefix." }
                                } else {
                                    table {
                                        thead { tr { th { "" } th { "Name" } th { "Size" } th { "Modified" } th { "" } } }
                                        tbody {
                                            for entry in &list.entries {
                                                {
                                                    let key_dir = entry.key.clone();
                                                    let key_share = entry.key.clone();
                                                    let key_sel = entry.key.clone();
                                                    let bkt_dir = active_bucket.clone();
                                                    let bkt_share = active_bucket.clone();
                                                    let c_dir = transport.clone();
                                                    let c_share = transport.clone();
                                                    let checked = current.selected_keys.contains(&entry.key);
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                if !entry.is_dir {
                                                                    input {
                                                                        r#type: "checkbox",
                                                                        checked,
                                                                        onchange: move |_| {
                                                                            let mut w = store.write();
                                                                            if w.selected_keys.contains(&key_sel) {
                                                                                w.selected_keys.remove(&key_sel);
                                                                            } else {
                                                                                w.selected_keys.insert(key_sel.clone());
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            td {
                                                                if entry.is_dir {
                                                                    button {
                                                                        class: "ghost small",
                                                                        onclick: move |_| {
                                                                            let client = c_dir.clone();
                                                                            let bn = bkt_dir.clone();
                                                                            let p = key_dir.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                st.open_bucket(&client, bn, p).await;
                                                                                store.set(st);
                                                                            });
                                                                        },
                                                                        "{entry.name}"
                                                                    }
                                                                } else {
                                                                    code { "{entry.name}" }
                                                                }
                                                            }
                                                            td { class: "num", "{format_bytes(entry.size_bytes)}" }
                                                            td { class: "mute", "{entry.last_modified.as_deref().unwrap_or(\"-\")}" }
                                                            td { class: "num",
                                                                if !entry.is_dir {
                                                                    button {
                                                                        class: "ghost small",
                                                                        onclick: move |_| {
                                                                            let client = c_share.clone();
                                                                            let req = PresignReq {
                                                                                bucket: bkt_share.clone(),
                                                                                key: key_share.clone(),
                                                                                method: "GET".to_owned(),
                                                                                ttl_seconds: 3600,
                                                                            };
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.presign(&client, req).await {
                                                                                    Ok(_) => on_flash.call(Flash::success("Scoped share link created")),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.set(st);
                                                                            });
                                                                        },
                                                                        "Share (1h)"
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
                            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                            _ => rsx! { div { class: "mute", "Loading objects..." } },
                        }
                    }
                }
            }
        }
    }
}

//! Dioxus web plugin and views for the `silo` (S3 object storage) app.

use crate::protocol::{CreateAccessKeyReq, CreateBucketReq, PresignReq};
use crate::state::{LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand, SshKeysPanel, StatusDot},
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

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("keys".to_owned(), "Access Keys".to_owned()),
                ("ssh".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            vec![("ssh".to_owned(), "SSH Keys".to_owned())]
        }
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
    let buckets = current.filtered_buckets();
    let total_buckets = current
        .overview
        .data()
        .map(|o| o.buckets.len())
        .unwrap_or(0);
    let total_objects: u64 = current
        .overview
        .data()
        .map(|o| o.buckets.iter().filter_map(|b| b.objects).sum())
        .unwrap_or(0);
    let total_bytes: u64 = current
        .overview
        .data()
        .map(|o| o.buckets.iter().filter_map(|b| b.size_bytes).sum())
        .unwrap_or(0);

    rsx! {
        if active_tab == "ssh" {
            PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else if active_tab == "keys" {
            PageBand {
                title: "Access Keys".to_owned(),
                icon: "key".to_owned(),
                summary: Some(rsx! {
                    Badge { label: format!("{} keys", current.visible_keys().len()), tone: StatusTone::None }
                }),
            }

            if let Some(created) = &current.last_created_key {
                div { class: "cred-banner",
                    h4 { "New S3 Access Key — save secret now" }
                    div { class: "cred-row",
                        span { class: "mute", "Access Key:" }
                        code { "{created.access_key_id}" }
                        CopyButton { text: created.access_key_id.clone(), title: "Copy access key".to_owned() }
                    }
                    div { class: "cred-row",
                        span { class: "mute", "Secret Key:" }
                        code { "{created.secret_access_key}" }
                        CopyButton { text: created.secret_access_key.clone(), title: "Copy secret key".to_owned() }
                    }
                }
            }

            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 16 }
                    "Create access key"
                }
                div { class: "panel",
                    div { class: "fields",
                        label { "name" }
                        input { placeholder: "ci-artifacts", value: "{key_name}", oninput: move |e| key_name.set(e.value()) }
                        label { "scopes" }
                        input { value: "{key_scopes}", oninput: move |e| key_scopes.set(e.value()) }
                        span {}
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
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
                                    "Create key"
                                }
                            }
                        }
                    }
                }
            }

            div { class: "tb",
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

            section { class: "set",
                h3 { "S3 access keys" }
                div {
                    table {
                        thead { tr { th { "access key" } th { "name" } th { "status" } th { "created" } th { "last used" } th { "" } } }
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
                                            td { class: "mute", "{k.created_at.as_deref().unwrap_or(\"—\")}" }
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
            PageBand { title: "Cluster".to_owned(), icon: "server".to_owned() }
            if let Some(ov) = current.overview.data() {
                div { class: "grid",
                    div { class: "tile",
                        h3 {
                            StatusDot { tone: if ov.cluster.readyz.status == "ready" || ov.cluster.readyz.status == "ok" { StatusTone::Ok } else { StatusTone::Warn } }
                            "Silo node"
                        }
                        dl {
                            dt { "status" } dd { "{ov.cluster.readyz.status}" }
                            dt { "version" } dd { "{ov.cluster.readyz.version}" }
                            dt { "buckets" } dd { "{ov.cluster.bucket_count}" }
                            dt { "used" } dd { "{format_bytes(ov.cluster.total_used_bytes)}" }
                        }
                    }
                }
                section { class: "set",
                    h3 { "Health checks" }
                    div {
                        pre { "{serde_json::to_string_pretty(&ov.cluster.readyz.checks).unwrap_or_default()}" }
                    }
                }
            }
        } else if let Some(active_bucket) = current.active_bucket.clone() {
            PageBand {
                title: active_bucket.clone(),
                icon: "box".to_owned(),
                crumbs: vec![("buckets".to_owned(), "Buckets".to_owned())],
                small: if current.active_prefix.is_empty() { None } else { Some(format!("/{}", current.active_prefix)) },
                on_crumb: Some(EventHandler::new(move |_| {
                    store.write().active_bucket = None;
                })),
            }

            if let Some(link) = &current.share_link {
                div { class: "cred-banner",
                    h4 { "Presigned share link ({link.ttl_seconds}s)" }
                    div { class: "share-box",
                        pre { "{link.url}" }
                        CopyButton { text: link.url.clone(), title: "Copy link".to_owned() }
                    }
                }
            }

            div { class: "tb",
                if !current.active_prefix.is_empty() {
                    {
                        let bkt = active_bucket.clone();
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let bn = bkt.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        st.open_bucket(&client, bn, String::new()).await;
                                        store.set(st);
                                    });
                                },
                                "Root /"
                            }
                        }
                    }
                }
                div { class: "spacer" }
                {
                    let bdel = active_bucket.clone();
                    let c_del = transport.clone();
                    rsx! {
                        ConfirmButton {
                            label: "Delete bucket".to_owned(),
                            on_confirm: move |_| {
                                let client = c_del.clone();
                                let bn = bdel.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_bucket(&client, bn).await {
                                        Ok(res) => {
                                            st.active_bucket = None;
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

            section { class: "set",
                h3 { "Objects" }
                div {
                    match &current.objects {
                        LoadState::Ready(list) => rsx! {
                            if list.entries.is_empty() {
                                div { class: "empty", "Empty prefix." }
                            } else {
                                table {
                                    thead { tr { th { "" } th { "name" } th { class: "num", "size" } th { "modified" } th { "" } } }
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
                                                                a {
                                                                    href: "#",
                                                                    onclick: move |e| {
                                                                        e.prevent_default();
                                                                        let client = c_dir.clone();
                                                                        let bn = bkt_dir.clone();
                                                                        let p = key_dir.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            st.open_bucket(&client, bn, p).await;
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    code { "{entry.name}" }
                                                                }
                                                            } else {
                                                                code { "{entry.name}" }
                                                            }
                                                        }
                                                        td { class: "num", "{format_bytes(entry.size_bytes)}" }
                                                        td { class: "mute", "{entry.last_modified.as_deref().unwrap_or(\"—\")}" }
                                                        td { class: "num",
                                                            if !entry.is_dir {
                                                                button {
                                                                    r#type: "button",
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
                        _ => rsx! { div { class: "empty mute", "Loading objects…" } },
                    }
                }
            }
        } else {
            PageBand {
                title: "Buckets".to_owned(),
                icon: "box".to_owned(),
                summary: Some(rsx! {
                    Badge { label: format!("{total_buckets} buckets"), tone: StatusTone::None }
                    Badge { label: format!("{total_objects} objects"), tone: StatusTone::None }
                    Badge { label: format_bytes(total_bytes), tone: StatusTone::None }
                }),
            }

            div { class: "endpoint-strip",
                span { "S3 API:" }
                code { "https://silo.bresilla.com" }
                CopyButton { text: "https://silo.bresilla.com".to_owned(), title: "Copy S3 endpoint".to_owned() }
            }

            div { class: "tb",
                div { class: "joined",
                    input {
                        placeholder: "Filter buckets…",
                        value: "{current.bucket_filter}",
                        oninput: move |e| store.write().bucket_filter = e.value(),
                    }
                    button { r#type: "button", class: "ghost", "Filter" }
                }
            }

            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 16 }
                    "Create bucket"
                }
                div { class: "panel",
                    div { class: "fields",
                        label { "bucket name" }
                        input {
                            placeholder: "lowercase, numbers, hyphens",
                            value: "{new_bucket}",
                            oninput: move |e| new_bucket.set(e.value()),
                        }
                        label { "access" }
                        label { class: "row",
                            input { r#type: "checkbox", checked: new_public(), onchange: move |_| new_public.set(!new_public()) }
                            "public read"
                        }
                        span {}
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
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
                                    "Create bucket"
                                }
                            }
                        }
                    }
                }
            }

            if buckets.is_empty() {
                div { class: "card empty", "No buckets found." }
            } else {
                div { class: "grid",
                    for b in buckets {
                        {
                            let bname = b.name.clone();
                            let c_open = transport.clone();
                            let ver_label = b.versioning.as_deref().unwrap_or("Disabled");
                            let ver_tone = if ver_label.eq_ignore_ascii_case("enabled") {
                                StatusTone::Ok
                            } else {
                                StatusTone::None
                            };
                            let access_label = if b.public_read { "download" } else { "none" };
                            let access_tone = if b.public_read {
                                StatusTone::Warn
                            } else {
                                StatusTone::None
                            };
                            rsx! {
                                a {
                                    class: "tile",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        let client = c_open.clone();
                                        let bn = bname.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.open_bucket(&client, bn, String::new()).await;
                                            store.set(st);
                                        });
                                    },
                                    h3 {
                                        StatusDot { tone: StatusTone::Ok }
                                        "{b.name}"
                                    }
                                    dl {
                                        dt { "objects" } dd { "{b.objects.map(|n| n.to_string()).unwrap_or_else(|| \"0\".into())}" }
                                        dt { "size" } dd { "{b.size_bytes.map(format_bytes).unwrap_or_else(|| \"0 B\".into())}" }
                                        dt { "access" } dd { Badge { label: access_label, tone: access_tone } }
                                        dt { "versioning" } dd { Badge { label: ver_label.to_owned(), tone: ver_tone } }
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

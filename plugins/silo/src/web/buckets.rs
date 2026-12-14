//! Buckets overview page with KPI summary, S3 endpoint strip, filter, create drawer, and bucket tiles.

use crate::protocol::CreateBucketReq;
use crate::state::{LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, CopyButton, Icon, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn BucketsOverviewView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut new_bucket = use_signal(String::new);
    let mut new_versioning = use_signal(|| false);
    let mut new_object_lock = use_signal(|| false);
    let mut creating = use_signal(|| false);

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
    let endpoint_url = current
        .overview
        .data()
        .map(|o| o.public_s3_url.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("https://silo.bresilla.com")
        .to_owned();

    rsx! {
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
            code { "{endpoint_url}" }
            CopyButton { text: endpoint_url.clone(), title: "Copy S3 endpoint".to_owned() }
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

        if is_admin {
            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 16 }
                    "Create bucket"
                }
                div { class: "panel",
                    div { class: "fields",
                        label { r#for: "bucket-name", "bucket name" }
                        input {
                            id: "bucket-name",
                            placeholder: "lowercase, numbers, hyphens",
                            value: "{new_bucket}",
                            oninput: move |e| new_bucket.set(e.value()),
                        }
                        label { "versioning" }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: new_versioning(),
                                onchange: move |_| new_versioning.set(!new_versioning()),
                            }
                            "enable versioning"
                        }
                        label { "object lock" }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: new_object_lock(),
                                onchange: move |_| {
                                    let next = !new_object_lock();
                                    new_object_lock.set(next);
                                    if next {
                                        new_versioning.set(true);
                                    }
                                },
                            }
                            "enable WORM object lock (implies versioning)"
                        }
                        span {}
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    disabled: creating(),
                                    onclick: move |_| {
                                        let name = new_bucket().trim().to_owned();
                                        if name.is_empty() {
                                            on_flash.call(Flash::error("bucket name required"));
                                            return;
                                        }
                                        creating.set(true);
                                        let client = c.clone();
                                        let req = CreateBucketReq {
                                            name: name.clone(),
                                            public_read: false,
                                            quota_bytes: None,
                                            versioning: new_versioning(),
                                            object_lock: new_object_lock(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_bucket(&client, req).await {
                                                Ok(res) => {
                                                    new_bucket.set(String::new());
                                                    new_versioning.set(false);
                                                    new_object_lock.set(false);
                                                    st.open_bucket(&client, name, String::new()).await;
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                            creating.set(false);
                                        });
                                    },
                                    if creating() { "Creating…" } else { "Create bucket" }
                                }
                            }
                        }
                    }
                }
            }
        }

        match &current.overview {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty mute", "Loading buckets…" } },
            LoadState::Ready(_) => rsx! {
                if total_buckets == 0 {
                    div { class: "card empty",
                        "No buckets yet. Create one above or connect an S3 client to "
                        code { "{endpoint_url}" }
                        "."
                    }
                } else if buckets.is_empty() {
                    div { class: "card empty", "No buckets match that filter." }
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
                                let access_label = b
                                    .anonymous
                                    .as_deref()
                                    .unwrap_or(if b.public_read { "download" } else { "none" });
                                let access_tone = if access_label == "none" {
                                    StatusTone::None
                                } else {
                                    StatusTone::Warn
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
                                                st.open_bucket_with_options(&client, bn, String::new(), false, None, false).await;
                                                store.set(st);
                                            });
                                        },
                                        h3 {
                                            StatusDot { tone: StatusTone::Ok }
                                            "{b.name}"
                                        }
                                        dl {
                                            dt { "objects" }
                                            dd {
                                                if let Some(n) = b.objects {
                                                    "{n}"
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            dt { "size" }
                                            dd {
                                                if let Some(sz) = b.size_bytes {
                                                    "{format_bytes(sz)}"
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            dt { "access" }
                                            dd { Badge { label: access_label.to_owned(), tone: access_tone } }
                                            dt { "versioning" }
                                            dd { Badge { label: ver_label.to_owned(), tone: ver_tone } }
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

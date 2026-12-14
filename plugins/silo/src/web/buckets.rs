//! Buckets overview page with KPI summary, storage breakdown bar, sorting, CLI snippets, create drawer, and quota tiles.

use crate::protocol::CreateBucketReq;
use crate::state::{LoadState, SiloStore};
use crate::web::snippets::CliSnippetsPopover;
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_count, parse_quota_bytes};
use halo_plugin::{
    kit::{
        Badge, BarSegment, CopyButton, EmptyState, Icon, PageBand, SegmentedBar, SkeletonTiles,
        StatusDot, UsageBar,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

const SEGMENT_COLORS: &[&str] = &[
    "var(--accent)",
    "var(--ok)",
    "var(--warn)",
    "#8b5cf6",
    "#ec4899",
    "#06b6d4",
    "var(--mute)",
];

#[component]
pub fn BucketsOverviewView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    is_admin: bool,
    #[props(default = false)] auto_open_create: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut new_bucket = use_signal(String::new);
    let mut new_versioning = use_signal(|| false);
    let mut new_public_read = use_signal(|| false);
    let mut new_quota = use_signal(String::new);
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
    let endpoint_url = current.endpoint_url();

    // Build proportional storage breakdown segments (top 6 buckets + Other).
    let storage_segments: Vec<BarSegment> = if let Some(ov) = current.overview.data() {
        let mut by_size: Vec<(&str, u64)> = ov
            .buckets
            .iter()
            .filter_map(|b| {
                b.size_bytes
                    .filter(|&s| s > 0)
                    .map(|s| (b.name.as_str(), s))
            })
            .collect();
        by_size.sort_by_key(|a| std::cmp::Reverse(a.1));
        let mut segs: Vec<BarSegment> = by_size
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, (name, sz))| BarSegment {
                label: (*name).to_owned(),
                value: *sz as f64,
                display: format_bytes(*sz),
                color: SEGMENT_COLORS[i % (SEGMENT_COLORS.len() - 1)].to_owned(),
            })
            .collect();
        let other_sum: u64 = by_size.iter().skip(6).map(|(_, sz)| *sz).sum();
        if other_sum > 0 {
            segs.push(BarSegment {
                label: "Other".to_owned(),
                value: other_sum as f64,
                display: format_bytes(other_sum),
                color: SEGMENT_COLORS[SEGMENT_COLORS.len() - 1].to_owned(),
            });
        }
        segs
    } else {
        Vec::new()
    };

    let sort_col = current.bucket_sort_col.clone();
    let sort_desc = current.bucket_sort_desc;

    rsx! {
        PageBand {
            title: "Buckets".to_owned(),
            icon: "box".to_owned(),
            summary: Some(rsx! {
                Badge { label: format!("{total_buckets} buckets"), tone: StatusTone::None }
                Badge { label: format!("{} objects", format_count(total_objects)), tone: StatusTone::None }
                Badge { label: format_bytes(total_bytes), tone: StatusTone::None }
            }),
        }

        div { class: "endpoint-strip",
            span { "S3 API:" }
            code { "{endpoint_url}" }
            CopyButton { text: endpoint_url.clone(), title: "Copy S3 endpoint".to_owned() }
            CliSnippetsPopover { endpoint: endpoint_url.clone() }
        }

        if !storage_segments.is_empty() {
            div { class: "card storage-breakdown",
                div { class: "mute", style: "font-size: var(--site-font-tiny); margin-bottom: 6px; text-transform: uppercase; letter-spacing: 0.05em;",
                    "Storage share across buckets"
                }
                SegmentedBar { segments: storage_segments, show_legend: true }
            }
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
            div { class: "seg",
                for (col, label) in [("name", "Name"), ("size", "Size"), ("objects", "Objects")] {
                    {
                        let active = sort_col == col;
                        let ind = if active { if sort_desc { " ▼" } else { " ▲" } } else { "" };
                        rsx! {
                            button {
                                r#type: "button",
                                class: if active { "on" } else { "" },
                                onclick: move |_| store.write().toggle_bucket_sort(col),
                                "{label}{ind}"
                            }
                        }
                    }
                }
            }
        }

        if is_admin {
            details { class: "reveal", open: auto_open_create,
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
                        label { r#for: "bucket-quota", "quota (optional)" }
                        input {
                            id: "bucket-quota",
                            placeholder: "e.g. 50GiB (blank = unlimited)",
                            value: "{new_quota}",
                            oninput: move |e| new_quota.set(e.value()),
                        }
                        label { "access" }
                        label { class: "check",
                            input {
                                r#type: "checkbox",
                                checked: new_public_read(),
                                onchange: move |_| new_public_read.set(!new_public_read()),
                            }
                            "allow anonymous public read"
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
                                        let quota_raw = new_quota().trim().to_owned();
                                        let quota_bytes = if quota_raw.is_empty() {
                                            None
                                        } else {
                                            match parse_quota_bytes(&quota_raw) {
                                                Ok(b) => Some(b),
                                                Err(msg) => {
                                                    on_flash.call(Flash::error(msg));
                                                    return;
                                                }
                                            }
                                        };
                                        creating.set(true);
                                        let client = c.clone();
                                        let req = CreateBucketReq {
                                            name: name.clone(),
                                            public_read: new_public_read(),
                                            quota_bytes,
                                            versioning: new_versioning(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_bucket(&client, req).await {
                                                Ok(res) => {
                                                    new_bucket.set(String::new());
                                                    new_versioning.set(false);
                                                    new_public_read.set(false);
                                                    new_quota.set(String::new());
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
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonTiles { count: 4 } },
            LoadState::Ready(_) => rsx! {
                if total_buckets == 0 {
                    EmptyState {
                        icon: "box".to_owned(),
                        title: "No buckets yet".to_owned(),
                        hint: format!("Create one above or connect an S3 client to {endpoint_url}."),
                    }
                } else if buckets.is_empty() {
                    EmptyState {
                        icon: "search".to_owned(),
                        title: "No matching buckets".to_owned(),
                        hint: "Adjust the filter query above.".to_owned(),
                    }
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
                                let (access_label, access_tone) = if b.public_read {
                                    ("Public Read", StatusTone::Warn)
                                } else {
                                    ("Private", StatusTone::None)
                                };
                                let quota_ratio = b.quota_bytes.filter(|&q| q > 0).map(|q| {
                                    let used = b.size_bytes.unwrap_or(0);
                                    (used as f64 / q as f64, q)
                                });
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
                                                st.open_bucket_with_options(&client, bn, String::new(), false, false, None, false).await;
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
                                                    "{format_count(n)}"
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
                                            dd { Badge { label: access_label, tone: access_tone } }
                                            dt { "versioning" }
                                            dd { Badge { label: ver_label.to_owned(), tone: ver_tone } }
                                            if let Some((ratio, q)) = quota_ratio {
                                                dt { "quota" }
                                                dd {
                                                    UsageBar { ratio }
                                                    span { class: "mute", " / {format_bytes(q)}" }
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

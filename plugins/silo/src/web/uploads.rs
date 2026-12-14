//! Bucket multipart uploads inspector & abort workspace (`Uploads` sub-tab).

use crate::state::{BucketTab, LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, parse_iso_to_epoch};
use halo_plugin::{
    kit::{
        Badge, BandTab, ConfirmButton, CopyButton, EmptyState, Icon, PageBand, RelativeTime,
        SkeletonRows,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeSet;

#[component]
pub fn BucketUploadsView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    is_admin: bool,
    can_write: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut expanded_ids = use_signal(BTreeSet::<String>::new);
    let current = store.read().clone();

    let upload_count = current
        .multipart_uploads
        .data()
        .map(|u| u.len().to_string());

    let mut tabs = vec![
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
            count: upload_count.clone(),
            tone: StatusTone::None,
            active: true,
        },
    ];
    if is_admin {
        tabs.push(BandTab {
            id: "settings".to_owned(),
            label: "Settings".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: false,
        });
    }

    let c_crumb = transport.clone();
    let b_crumb = bucket.clone();
    let c_tab = transport.clone();
    let b_tab = bucket.clone();
    let c_refresh = transport.clone();
    let b_refresh = bucket.clone();

    rsx! {
        PageBand {
            title: bucket.clone(),
            icon: "push".to_owned(),
            crumbs: vec![
                ("root".to_owned(), "Buckets".to_owned()),
                ("objects".to_owned(), bucket.clone()),
            ],
            summary: Some(rsx! {
                if let Some(cnt) = upload_count {
                    Badge { label: format!("{cnt} active uploads"), tone: StatusTone::None }
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        let client = c_refresh.clone();
                        let bn = b_refresh.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.load_multipart_uploads(&client, bn).await;
                            store.set(st);
                        });
                    },
                    Icon { name: "refresh".to_owned(), size: 14 }
                    "Refresh"
                }
            }),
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
                } else if tab_id == "settings" && is_admin {
                    store.write().active_bucket_tab = BucketTab::Settings;
                    let client = c_tab.clone();
                    let bn = b_tab.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_bucket_config(&client, bn).await;
                        store.set(st);
                    });
                }
            })),
        }

        section { class: "set",
            h3 { "In-Progress Multipart Uploads" }
            div {
                match &current.multipart_uploads {
                    LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                    LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
                    LoadState::Ready(uploads) => rsx! {
                        if uploads.is_empty() {
                            EmptyState {
                                icon: "push".to_owned(),
                                title: "No incomplete multipart uploads".to_owned(),
                                hint: "Stalled multipart uploads consume bucket quota and can be inspected or aborted here.".to_owned(),
                            }
                        } else {
                            table {
                                thead {
                                    tr {
                                        th { "key" }
                                        th { "upload id" }
                                        th { "initiated" }
                                        th { "storage class" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for up in uploads {
                                        {
                                            let uid_toggle = up.upload_id.clone();
                                            let uid_abort = up.upload_id.clone();
                                            let key_toggle = up.key.clone();
                                            let key_abort = up.key.clone();
                                            let b_toggle = bucket.clone();
                                            let b_abort = bucket.clone();
                                            let c_toggle = transport.clone();
                                            let c_abort = transport.clone();
                                            let is_open = expanded_ids().contains(&up.upload_id);
                                            let short_id: String = up.upload_id.chars().take(16).collect();
                                            let init_ts = up.initiated.as_deref().and_then(parse_iso_to_epoch);
                                            let parts_state = current.multipart_parts.get(&up.upload_id).cloned();

                                            rsx! {
                                                tr {
                                                    td { code { "{up.key}" } }
                                                    td {
                                                        code { title: "{up.upload_id}", "{short_id}…" }
                                                        " "
                                                        CopyButton { text: up.upload_id.clone(), title: "Copy upload ID".to_owned() }
                                                    }
                                                    td { class: "mute",
                                                        if init_ts.is_some() {
                                                            RelativeTime { ts: init_ts, title: up.initiated.clone().unwrap_or_default() }
                                                        } else {
                                                            "{up.initiated.as_deref().unwrap_or(\"—\")}"
                                                        }
                                                    }
                                                    td { class: "mute", "{up.storage_class.as_deref().unwrap_or(\"STANDARD\")}" }
                                                    td { class: "num",
                                                        span { class: "actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    let mut exp = expanded_ids.write();
                                                                    if exp.contains(&uid_toggle) {
                                                                        exp.remove(&uid_toggle);
                                                                    } else {
                                                                        exp.insert(uid_toggle.clone());
                                                                        drop(exp);
                                                                        let client = c_toggle.clone();
                                                                        let bn = b_toggle.clone();
                                                                        let k = key_toggle.clone();
                                                                        let uid = uid_toggle.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            st.load_multipart_parts(&client, bn, k, uid).await;
                                                                            store.set(st);
                                                                        });
                                                                    }
                                                                },
                                                                if is_open { "Hide parts" } else { "Parts" }
                                                            }
                                                            if can_write {
                                                                ConfirmButton {
                                                                    label: "Abort".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c_abort.clone();
                                                                        let bn = b_abort.clone();
                                                                        let k = key_abort.clone();
                                                                        let uid = uid_abort.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.abort_multipart_upload(&client, bn, k, uid).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(err) => on_flash.call(Flash::error(err.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                if is_open {
                                                    tr { class: "parts-row",
                                                        td { colspan: "5",
                                                            match parts_state {
                                                                Some(LoadState::Error(e)) => rsx! { div { class: "warn-note", "parts: {e}" } },
                                                                Some(LoadState::Ready(parts)) => rsx! {
                                                                    if parts.is_empty() {
                                                                        div { class: "mute", style: "font-size: var(--site-font-small);", "No uploaded parts yet." }
                                                                    } else {
                                                                        {
                                                                            let total_sz: u64 = parts.iter().map(|p| p.size_bytes).sum();
                                                                            rsx! {
                                                                                div { class: "parts-summary mute",
                                                                                    "{parts.len()} part(s) · {format_bytes(total_sz)} total"
                                                                                }
                                                                                table { class: "parts-table",
                                                                                    thead { tr { th { "part #" } th { class: "num", "size" } th { "etag" } th { "modified" } } }
                                                                                    tbody {
                                                                                        for p in parts {
                                                                                            tr {
                                                                                                td { "#{p.part_number}" }
                                                                                                td { class: "num", "{format_bytes(p.size_bytes)}" }
                                                                                                td { code { "{p.etag.as_deref().unwrap_or(\"—\")}" } }
                                                                                                td { class: "mute", "{p.last_modified.as_deref().unwrap_or(\"—\")}" }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                },
                                                                _ => rsx! { div { class: "mute", "Loading parts…" } },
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

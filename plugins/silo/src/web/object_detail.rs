//! Object detail view: metadata, inline image/text preview, presigned URL generator, tags editor, copy/move, and delete.

use crate::protocol::{CopyObjectReq, ObjectTagsReq, PresignReq};
use crate::state::{
    LoadState, SiloStore, is_previewable_image, object_download_url, object_raw_url,
};
use crate::web::box_card;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{ConfirmButton, CopyButton, PageBand},
    web::BrowserTransport,
};
use halo_protocol::Flash;
use std::collections::BTreeMap;

#[component]
pub fn ObjectDetailView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    object_key: String,
    is_admin: bool,
    can_write: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let key = object_key;
    let mut share_expire = use_signal(|| "1h".to_owned());
    let mut share_mode = use_signal(|| "GET".to_owned());
    let mut dest_bucket = use_signal(|| bucket.clone());
    let mut dest_key = use_signal(|| key.clone());
    let mut move_object = use_signal(|| false);
    let mut tag_rows = use_signal(Vec::<(String, String)>::new);
    let mut synced_key = use_signal(String::new);

    let current = store.read().clone();
    let version_id = current.active_object_version.clone();

    // Sync local form state when navigating to a different object or after loading tags.
    let stat_key_sig = current
        .object_stat
        .data()
        .map(|s| format!("{}:{}:{}", s.bucket, s.key, s.tags.len()))
        .unwrap_or_default();
    use_effect(use_reactive((&stat_key_sig,), move |(sig,)| {
        if !sig.is_empty() && sig != synced_key() {
            synced_key.set(sig);
            if let Some(stat) = store.read().object_stat.data() {
                dest_bucket.set(stat.bucket.clone());
                dest_key.set(stat.key.clone());
                move_object.set(false);
                tag_rows.set(
                    stat.tags
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
            }
        }
    }));

    let file_title = key.rsplit('/').next().unwrap_or(&key).to_owned();
    let dl_href = object_download_url(&bucket, &key, version_id.as_deref());
    let raw_href = object_raw_url(&bucket, &key, version_id.as_deref());

    let mut crumbs: Vec<(String, String)> = vec![
        ("root".to_owned(), "Buckets".to_owned()),
        ("prefix:".to_owned(), bucket.clone()),
    ];
    let segs: Vec<&str> = key.split('/').collect();
    if segs.len() > 1 {
        let mut acc = String::new();
        for seg in &segs[..segs.len() - 1] {
            acc.push_str(seg);
            acc.push('/');
            crumbs.push((format!("prefix:{acc}"), (*seg).to_owned()));
        }
    }

    let c_crumb = transport.clone();
    let b_crumb = bucket.clone();
    let c_del = transport.clone();
    let b_del = bucket.clone();
    let k_del = key.clone();
    let v_del = version_id.clone();

    rsx! {
        PageBand {
            title: file_title,
            icon: "box".to_owned(),
            crumbs,
            small: Some(key.clone()),
            summary: Some(rsx! {
                a { class: "btn primary small", href: "{dl_href}", "Download" }
                if can_write {
                    ConfirmButton {
                        label: "Delete".to_owned(),
                        on_confirm: move |_| {
                            let client = c_del.clone();
                            let bn = b_del.clone();
                            let k = k_del.clone();
                            let v = v_del.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.delete_object(&client, bn, k, false, v).await {
                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                                store.set(st);
                            });
                        }
                    }
                }
            }),
            on_crumb: Some(EventHandler::new(move |target: String| {
                if target == "root" {
                    let mut w = store.write();
                    w.active_bucket = None;
                    w.active_object = None;
                    w.active_object_version = None;
                    w.active_prefix.clear();
                } else if let Some(pref) = target.strip_prefix("prefix:") {
                    let client = c_crumb.clone();
                    let bn = b_crumb.clone();
                    let p = pref.to_owned();
                    let v = store.read().show_versions;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, None, false).await;
                        store.set(st);
                    });
                }
            })),
        }

        match &current.object_stat {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty mute", "Loading object metadata…" } },
            LoadState::Ready(stat) => {
                let is_img = is_previewable_image(&stat.content_type, &stat.key);
                let preview_text = current.object_preview_text.clone();
                let share_link = current.share_link.clone();
                let stat_bucket = stat.bucket.clone();
                let stat_key = stat.key.clone();
                let stat_ver = stat.version_id.clone();

                let info_box = box_card("Metadata", "overview", rsx! {
                    dl { class: "kv",
                        dt { "Bucket" } dd { code { "{stat.bucket}" } }
                        dt { "Key" } dd { code { "{stat.key}" } }
                        dt { "Size" } dd { "{format_bytes(stat.size_bytes)}" }
                        dt { "Content-Type" } dd { code { "{stat.content_type}" } }
                        dt { "ETag" } dd { code { "{stat.etag.as_deref().unwrap_or(\"—\")}" } }
                        dt { "Version" } dd { code { "{stat.version_id.as_deref().unwrap_or(\"—\")}" } }
                        if let Some(sc) = &stat.storage_class {
                            dt { "Storage Class" } dd { code { "{sc}" } }
                        }
                        dt { "Modified" } dd { "{stat.last_modified.as_deref().unwrap_or(\"—\")}" }
                        for (mk, mv) in &stat.metadata {
                            dt { "meta:{mk}" } dd { code { "{mv}" } }
                        }
                    }
                });

                let preview_box = if is_img {
                    Some(box_card("Preview", "code", rsx! {
                        div { class: "preview-box",
                            img { src: "{raw_href}", alt: "{stat.key}" }
                        }
                    }))
                } else {
                    preview_text.map(|txt| {
                        box_card("Preview", "code", rsx! {
                            div { class: "preview-box",
                                pre { "{txt}" }
                            }
                        })
                    })
                };

                let c_share = transport.clone();
                let sb_share = stat_bucket.clone();
                let sk_share = stat_key.clone();
                let share_box = if is_admin {
                    Some(box_card("Presigned URL", "key", rsx! {
                        div { class: "fields",
                            label { r#for: "share-exp", "expires in" }
                            select {
                                id: "share-exp",
                                value: "{share_expire}",
                                onchange: move |e| share_expire.set(e.value()),
                                option { value: "1h", "1 hour" }
                                option { value: "1d", "1 day" }
                                option { value: "7d", "7 days" }
                            }
                            label { "mode" }
                            select {
                                value: "{share_mode}",
                                onchange: move |e| share_mode.set(e.value()),
                                option { value: "GET", "Download (GET)" }
                                option { value: "PUT", "Upload (PUT)" }
                            }
                            span {}
                            button {
                                r#type: "button",
                                class: "small",
                                onclick: move |_| {
                                    let ttl_seconds = match share_expire().as_str() {
                                        "1d" => 86_400,
                                        "7d" => 7 * 86_400,
                                        _ => 3600,
                                    };
                                    let req = PresignReq {
                                        bucket: sb_share.clone(),
                                        key: sk_share.clone(),
                                        method: share_mode(),
                                        ttl_seconds,
                                    };
                                    let client = c_share.clone();
                                    let exp_label = share_expire();
                                    let mode_label = if share_mode() == "PUT" { "upload" } else { "download" };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.presign(&client, req).await {
                                            Ok(_) => on_flash.call(Flash::success(format!("{mode_label} link valid for {exp_label}"))),
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Generate link"
                            }
                        }
                        if let Some(link) = share_link {
                            div { class: "share-box", style: "margin-top: 12px;",
                                span { class: "chip", "{link.method}" }
                                pre { "{link.url}" }
                                CopyButton { text: link.url.clone(), title: "Copy presigned URL".to_owned() }
                            }
                        }
                    }))
                } else {
                    None
                };

                let c_tags = transport.clone();
                let sb_tags = stat_bucket.clone();
                let sk_tags = stat_key.clone();
                let sv_tags = stat_ver.clone();
                let tags_box = if can_write {
                    let rows_now = tag_rows();
                    Some(box_card("Tags", "pin", rsx! {
                        if rows_now.is_empty() {
                            div { class: "mute", style: "font-size: var(--site-font-small); margin-bottom: 8px;", "No tags set." }
                        }
                        for (idx, (tk, tv)) in rows_now.into_iter().enumerate() {
                            div { class: "tag-row",
                                input {
                                    placeholder: "key",
                                    value: "{tk}",
                                    oninput: move |e| {
                                        if let Some(row) = tag_rows.write().get_mut(idx) {
                                            row.0 = e.value();
                                        }
                                    },
                                }
                                input {
                                    placeholder: "value",
                                    value: "{tv}",
                                    oninput: move |e| {
                                        if let Some(row) = tag_rows.write().get_mut(idx) {
                                            row.1 = e.value();
                                        }
                                    },
                                }
                                button {
                                    r#type: "button",
                                    class: "danger small",
                                    onclick: move |_| {
                                        let mut w = tag_rows.write();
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
                                onclick: move |_| {
                                    tag_rows.write().push((String::new(), String::new()));
                                },
                                "+ Add tag"
                            }
                            button {
                                r#type: "button",
                                class: "small",
                                onclick: move |_| {
                                    let mut map = BTreeMap::new();
                                    for (k, v) in tag_rows() {
                                        let kt = k.trim();
                                        if !kt.is_empty() {
                                            map.insert(kt.to_owned(), v.trim().to_owned());
                                        }
                                    }
                                    let req = ObjectTagsReq {
                                        key: sk_tags.clone(),
                                        version_id: sv_tags.clone(),
                                        tags: map,
                                    };
                                    let client = c_tags.clone();
                                    let bn = sb_tags.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.set_object_tags(&client, bn, req).await {
                                            Ok(res) => {
                                                synced_key.set(String::new());
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Save tags"
                            }
                        }
                    }))
                } else {
                    None
                };

                let c_copy = transport.clone();
                let sb_copy = stat_bucket.clone();
                let sk_copy = stat_key.clone();
                let copy_box = if can_write {
                    Some(box_card("Copy or move", "copy", rsx! {
                        div { class: "fields",
                            label { "destination bucket" }
                            input {
                                value: "{dest_bucket}",
                                oninput: move |e| dest_bucket.set(e.value()),
                            }
                            label { "destination key" }
                            input {
                                value: "{dest_key}",
                                oninput: move |e| dest_key.set(e.value()),
                            }
                            label { "move" }
                            label { class: "check",
                                input {
                                    r#type: "checkbox",
                                    checked: move_object(),
                                    onchange: move |_| move_object.set(!move_object()),
                                }
                                "remove original after copy"
                            }
                            span {}
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    let req = CopyObjectReq {
                                        key: sk_copy.clone(),
                                        dest_bucket: dest_bucket(),
                                        dest_key: dest_key(),
                                        move_object: move_object(),
                                    };
                                    let client = c_copy.clone();
                                    let bn = sb_copy.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.copy_object(&client, bn, req).await {
                                            Ok(res) => {
                                                synced_key.set(String::new());
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Copy / Move"
                            }
                        }
                    }))
                } else {
                    None
                };

                rsx! {
                    div { class: "cols",
                        div {
                            {info_box}
                            if let Some(pb) = preview_box {
                                div { style: "margin-top: 16px;", {pb} }
                            }
                        }
                        div { class: "side",
                            if let Some(sb) = share_box { {sb} }
                            if let Some(tb) = tags_box { {tb} }
                            if let Some(cb) = copy_box { {cb} }
                        }
                    }
                }
            }
        }
    }
}

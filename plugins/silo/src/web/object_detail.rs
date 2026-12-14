//! Object detail view: metadata & HTTP headers editor, rich previews (JSON, code, CSV/TSV, audio, video, PDF, hex head), scoped presigned URLs (GET/PUT/HEAD/DELETE), version restore, tags, copy/move, and CLI snippets.

use crate::protocol::{CopyObjectReq, ObjectMetadataReq, ObjectTagsReq, PresignReq};
use crate::state::{
    LoadState, MAX_CSV_PREVIEW_ROWS, PreviewKind, SiloStore, classify_preview, format_hex_dump,
    object_download_url, object_raw_url, parse_delimited_table, pretty_print_json,
};
use crate::web::box_card;
use crate::web::snippets::CliSnippetsPopover;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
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
    let mut edit_content_type = use_signal(String::new);
    let mut edit_cache_control = use_signal(String::new);
    let mut edit_content_disposition = use_signal(String::new);
    let mut edit_content_encoding = use_signal(String::new);
    let mut edit_meta_rows = use_signal(Vec::<(String, String)>::new);
    let mut json_pretty = use_signal(|| true);
    let mut csv_table_mode = use_signal(|| true);
    let mut hex_dump = use_signal(|| Option::<String>::None);
    let mut hex_loaded_for = use_signal(String::new);
    let mut synced_key = use_signal(String::new);

    let current = store.read().clone();
    let version_id = current.active_object_version.clone();
    let endpoint_url = current.endpoint_url();

    // Sync local form state when navigating to a different object or reloading metadata/tags.
    let stat_key_sig = current
        .object_stat
        .data()
        .map(|s| {
            format!(
                "{}:{}:{}:{}:{}",
                s.bucket,
                s.key,
                s.version_id.as_deref().unwrap_or(""),
                s.tags.len(),
                s.metadata.len()
            )
        })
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
                edit_content_type.set(stat.content_type.clone());
                edit_cache_control.set(stat.cache_control.clone().unwrap_or_default());
                edit_content_disposition.set(stat.content_disposition.clone().unwrap_or_default());
                edit_content_encoding.set(stat.content_encoding.clone().unwrap_or_default());
                edit_meta_rows.set(
                    stat.metadata
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
            }
        }
    }));

    let raw_href = object_raw_url(&bucket, &key, version_id.as_deref());
    let dl_href = object_download_url(&bucket, &key, version_id.as_deref());

    // Fetch first 4 KiB via Range request for binary hex + ASCII preview.
    let binary_target = current
        .object_stat
        .data()
        .filter(|s| {
            classify_preview(&s.content_type, &s.key) == PreviewKind::Binary && s.size_bytes > 0
        })
        .map(|_| raw_href.clone())
        .unwrap_or_default();
    use_effect(use_reactive((&binary_target,), move |(url,)| {
        if url.is_empty() {
            hex_dump.set(None);
            hex_loaded_for.set(String::new());
            return;
        }
        if url == hex_loaded_for() {
            return;
        }
        hex_loaded_for.set(url.clone());
        hex_dump.set(None);
        spawn(async move {
            let url_json = serde_json::to_string(&url).unwrap_or_else(|_| "\"\"".to_owned());
            let script = format!(
                r#"
                const r = await fetch({url_json}, {{ headers: {{ 'Range': 'bytes=0-4095' }} }});
                if (!r.ok) return null;
                const buf = new Uint8Array(await r.arrayBuffer());
                return Array.from(buf.slice(0, 4096));
                "#
            );
            if let Ok(val) = dioxus::document::eval(&script).await
                && let Some(arr) = val.as_array()
            {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u8))
                    .collect();
                if !bytes.is_empty() {
                    hex_dump.set(Some(format_hex_dump(&bytes)));
                }
            }
        });
    }));

    let file_title = key.rsplit('/').next().unwrap_or(&key).to_owned();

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
    let c_restore = transport.clone();
    let b_restore = bucket.clone();
    let k_restore = key.clone();
    let v_restore = version_id.clone();

    rsx! {
        PageBand {
            title: file_title,
            icon: "box".to_owned(),
            crumbs,
            small: Some(key.clone()),
            summary: Some(rsx! {
                CliSnippetsPopover {
                    endpoint: endpoint_url,
                    bucket: Some(bucket.clone()),
                    object_key: Some(key.clone()),
                }
                a { class: "btn primary small", href: "{dl_href}", "Download" }
                if can_write && v_restore.as_deref().is_some_and(|v| !v.is_empty()) {
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| {
                            let client = c_restore.clone();
                            let bn = b_restore.clone();
                            let k = k_restore.clone();
                            let vid = v_restore.clone().unwrap_or_default();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.restore_object_version(&client, bn, k, vid, false).await {
                                    Ok(res) => on_flash.call(Flash::success(res.message)),
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                                store.set(st);
                            });
                        },
                        "Restore this version"
                    }
                }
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
                    let r = store.read().recursive_search;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, r, None, false).await;
                        store.set(st);
                    });
                }
            })),
        }

        match &current.object_stat {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty mute", "Loading object metadata…" } },
            LoadState::Ready(stat) => {
                let kind = classify_preview(&stat.content_type, &stat.key);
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
                        if let Some(cc) = &stat.cache_control {
                            dt { "Cache-Control" } dd { code { "{cc}" } }
                        }
                        if let Some(cd) = &stat.content_disposition {
                            dt { "Content-Disposition" } dd { code { "{cd}" } }
                        }
                        if let Some(ce) = &stat.content_encoding {
                            dt { "Content-Encoding" } dd { code { "{ce}" } }
                        }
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

                let preview_box = match kind {
                    PreviewKind::Image => Some(box_card("Preview", "code", rsx! {
                        div { class: "preview-box",
                            img { src: "{raw_href}", alt: "{stat.key}" }
                        }
                    })),
                    PreviewKind::Audio => Some(box_card("Audio Preview", "code", rsx! {
                        div { class: "preview-box",
                            audio {
                                controls: true,
                                preload: "metadata",
                                src: "{raw_href}",
                                style: "width: 100%;",
                            }
                        }
                    })),
                    PreviewKind::Video => Some(box_card("Video Preview", "code", rsx! {
                        div { class: "preview-box",
                            video {
                                controls: true,
                                preload: "metadata",
                                src: "{raw_href}",
                                style: "max-width: 100%; max-height: 480px; display: block; margin: 0 auto;",
                            }
                        }
                    })),
                    PreviewKind::Pdf => Some(box_card("PDF Document", "code", rsx! {
                        div { class: "preview-box",
                            p { class: "mute", style: "margin-top: 0;",
                                "PDFs open in a dedicated browser tab to respect strict framing headers."
                            }
                            a {
                                class: "btn primary small",
                                href: "{raw_href}",
                                target: "_blank",
                                rel: "noopener noreferrer",
                                "Open PDF in new tab"
                            }
                        }
                    })),
                    PreviewKind::Json => preview_text.map(|txt| {
                        let formatted = pretty_print_json(&txt);
                        let shown_txt = if json_pretty() {
                            formatted.clone().unwrap_or_else(|| txt.clone())
                        } else {
                            txt.clone()
                        };
                        box_card("JSON Preview", "code", rsx! {
                            div { class: "preview-head",
                                div { class: "seg",
                                    button {
                                        r#type: "button",
                                        class: if json_pretty() { "on" } else { "" },
                                        onclick: move |_| json_pretty.set(true),
                                        "Pretty"
                                    }
                                    button {
                                        r#type: "button",
                                        class: if !json_pretty() { "on" } else { "" },
                                        onclick: move |_| json_pretty.set(false),
                                        "Raw"
                                    }
                                }
                                CopyButton { text: shown_txt.clone(), title: "Copy content".to_owned() }
                            }
                            div { class: "preview-box",
                                pre { "{shown_txt}" }
                            }
                        })
                    }),
                    PreviewKind::Csv { delimiter } => preview_text.map(|txt| {
                        let rows = parse_delimited_table(&txt, delimiter, MAX_CSV_PREVIEW_ROWS + 1);
                        let (header_row, body_rows) = rows
                            .split_first()
                            .map(|(h, b)| (h.clone(), b.to_vec()))
                            .unwrap_or_default();
                        box_card("Table Preview", "code", rsx! {
                            div { class: "preview-head",
                                div { class: "seg",
                                    button {
                                        r#type: "button",
                                        class: if csv_table_mode() { "on" } else { "" },
                                        onclick: move |_| csv_table_mode.set(true),
                                        "Table (first 50 rows)"
                                    }
                                    button {
                                        r#type: "button",
                                        class: if !csv_table_mode() { "on" } else { "" },
                                        onclick: move |_| csv_table_mode.set(false),
                                        "Raw"
                                    }
                                }
                                CopyButton { text: txt.clone(), title: "Copy content".to_owned() }
                            }
                            div { class: "preview-box",
                                if csv_table_mode() && !header_row.is_empty() {
                                    div { class: "csv-wrap",
                                        table { class: "csv-table",
                                            thead {
                                                tr {
                                                    for h in header_row {
                                                        th { "{h}" }
                                                    }
                                                }
                                            }
                                            tbody {
                                                for row in body_rows {
                                                    tr {
                                                        for cell in row {
                                                            td { "{cell}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    pre { "{txt}" }
                                }
                            }
                        })
                    }),
                    PreviewKind::Code => preview_text.map(|txt| {
                        let lines: Vec<String> = txt.lines().map(str::to_owned).collect();
                        box_card("Code Preview", "code", rsx! {
                            div { class: "preview-head",
                                Badge { label: format!("{} lines", lines.len()), tone: StatusTone::None }
                                CopyButton { text: txt.clone(), title: "Copy content".to_owned() }
                            }
                            div { class: "preview-box code-viewer",
                                table { class: "code-lines",
                                    tbody {
                                        for (i, line) in lines.into_iter().enumerate() {
                                            tr {
                                                td { class: "ln", "{i + 1}" }
                                                td { class: "lc", pre { "{line}" } }
                                            }
                                        }
                                    }
                                }
                            }
                        })
                    }),
                    PreviewKind::Text => preview_text.map(|txt| {
                        box_card("Text Preview", "code", rsx! {
                            div { class: "preview-head",
                                span {}
                                CopyButton { text: txt.clone(), title: "Copy content".to_owned() }
                            }
                            div { class: "preview-box",
                                pre { "{txt}" }
                            }
                        })
                    }),
                    PreviewKind::Binary => {
                        if stat.size_bytes == 0 {
                            None
                        } else {
                            Some(box_card("Binary Head Preview (first 4 KiB)", "code", rsx! {
                                div { class: "preview-box",
                                    if let Some(dump) = hex_dump() {
                                        div { class: "preview-head",
                                            Badge { label: "Range: bytes=0-4095".to_owned(), tone: StatusTone::None }
                                            CopyButton { text: dump.clone(), title: "Copy hex dump".to_owned() }
                                        }
                                        pre { class: "hex-dump", "{dump}" }
                                    } else {
                                        div { class: "mute", "Loading hex head preview…" }
                                    }
                                }
                            }))
                        }
                    }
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
                            label { "method" }
                            select {
                                value: "{share_mode}",
                                onchange: move |e| share_mode.set(e.value()),
                                option { value: "GET", "Download (GET)" }
                                option { value: "HEAD", "Metadata (HEAD)" }
                                option { value: "PUT", "Upload (PUT)" }
                                option { value: "DELETE", "Delete (DELETE)" }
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
                                    let method_now = share_mode();
                                    let req = PresignReq {
                                        bucket: sb_share.clone(),
                                        key: sk_share.clone(),
                                        method: method_now.clone(),
                                        ttl_seconds,
                                    };
                                    let client = c_share.clone();
                                    let exp_label = share_expire();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.presign(&client, req).await {
                                            Ok(_) => on_flash.call(Flash::success(format!("{method_now} link valid for {exp_label}"))),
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

                let c_meta = transport.clone();
                let sb_meta = stat_bucket.clone();
                let sk_meta = stat_key.clone();
                let sv_meta = stat_ver.clone();
                let meta_editor_box = if can_write {
                    let meta_rows_now = edit_meta_rows();
                    Some(box_card("Edit HTTP Headers & Metadata", "settings", rsx! {
                        div { class: "fields",
                            label { "Content-Type" }
                            input {
                                value: "{edit_content_type}",
                                oninput: move |e| edit_content_type.set(e.value()),
                            }
                            label { "Cache-Control" }
                            input {
                                placeholder: "e.g. public, max-age=3600",
                                value: "{edit_cache_control}",
                                oninput: move |e| edit_cache_control.set(e.value()),
                            }
                            label { "Content-Disposition" }
                            input {
                                placeholder: "e.g. inline or attachment; filename=\"a.bin\"",
                                value: "{edit_content_disposition}",
                                oninput: move |e| edit_content_disposition.set(e.value()),
                            }
                            label { "Content-Encoding" }
                            input {
                                placeholder: "e.g. gzip",
                                value: "{edit_content_encoding}",
                                oninput: move |e| edit_content_encoding.set(e.value()),
                            }
                        }
                        div { class: "mute", style: "font-size: var(--site-font-tiny); margin: 10px 0 6px;", "Custom metadata (x-amz-meta-*)" }
                        for (idx, (mk, mv)) in meta_rows_now.into_iter().enumerate() {
                            div { class: "tag-row",
                                input {
                                    placeholder: "meta key (lowercase)",
                                    value: "{mk}",
                                    oninput: move |e| {
                                        if let Some(row) = edit_meta_rows.write().get_mut(idx) {
                                            row.0 = e.value();
                                        }
                                    },
                                }
                                input {
                                    placeholder: "value",
                                    value: "{mv}",
                                    oninput: move |e| {
                                        if let Some(row) = edit_meta_rows.write().get_mut(idx) {
                                            row.1 = e.value();
                                        }
                                    },
                                }
                                button {
                                    r#type: "button",
                                    class: "danger small",
                                    onclick: move |_| {
                                        let mut w = edit_meta_rows.write();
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
                                    edit_meta_rows.write().push((String::new(), String::new()));
                                },
                                "+ Add meta"
                            }
                            button {
                                r#type: "button",
                                class: "small",
                                onclick: move |_| {
                                    let mut map = BTreeMap::new();
                                    for (k, v) in edit_meta_rows() {
                                        let kt = k.trim().to_ascii_lowercase();
                                        if !kt.is_empty() {
                                            map.insert(kt, v.trim().to_owned());
                                        }
                                    }
                                    let req = ObjectMetadataReq {
                                        key: sk_meta.clone(),
                                        version_id: sv_meta.clone(),
                                        content_type: edit_content_type().trim().to_owned(),
                                        cache_control: Some(edit_cache_control().trim().to_owned()).filter(|s| !s.is_empty()),
                                        content_disposition: Some(edit_content_disposition().trim().to_owned()).filter(|s| !s.is_empty()),
                                        content_encoding: Some(edit_content_encoding().trim().to_owned()).filter(|s| !s.is_empty()),
                                        metadata: map,
                                    };
                                    let client = c_meta.clone();
                                    let bn = sb_meta.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.update_object_metadata(&client, bn, req).await {
                                            Ok(res) => {
                                                synced_key.set(String::new());
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Save metadata"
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
                let sv_copy = stat_ver.clone();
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
                                        version_id: sv_copy.clone(),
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
                            if let Some(mb) = meta_editor_box { {mb} }
                            if let Some(tb) = tags_box { {tb} }
                            if let Some(cb) = copy_box { {cb} }
                        }
                    }
                }
            }
        }
    }
}

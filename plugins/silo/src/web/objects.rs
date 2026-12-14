//! Bucket object browser: breadcrumbs, Latest/Versions, recursive search, sorting, bulk select-all, drag-and-drop multi-file upload queue, and CLI snippets.

use crate::state::{BucketTab, LoadState, SiloStore, object_download_url};
use crate::web::snippets::CliSnippetsPopover;
use dioxus::html::HasFileData;
use dioxus::prelude::*;
use halo_core::format::{format_bytes, parse_iso_to_epoch};
use halo_plugin::{
    kit::{
        Badge, BandTab, ConfirmButton, EmptyState, Icon, PageBand, RelativeTime, SkeletonRows,
        SortTh,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[derive(Clone, PartialEq, Eq)]
struct QueuedUpload {
    name: String,
    size: usize,
    bytes: Vec<u8>,
    status: String,
}

#[component]
pub fn BucketObjectsView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    is_admin: bool,
    can_write: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut upload_queue = use_signal(Vec::<QueuedUpload>::new);
    let mut upload_key_override = use_signal(String::new);
    let mut upload_content_type = use_signal(String::new);
    let mut upload_cache_control = use_signal(String::new);
    let mut drag_active = use_signal(|| false);
    let mut uploading = use_signal(|| false);
    let mut folder_name = use_signal(String::new);
    let mut creating_folder = use_signal(|| false);
    let mut loading_more = use_signal(|| false);

    let current = store.read().clone();
    let prefix = current.active_prefix.clone();
    let versions = current.show_versions;
    let recursive = current.recursive_search;
    let endpoint_url = current.endpoint_url();
    let total_entries = current.objects.data().map(|l| l.entries.len()).unwrap_or(0);
    let shown = current.filtered_objects();

    let selectable_keys: Vec<String> = shown
        .iter()
        .filter(|e| !e.is_dir && !e.is_delete_marker)
        .map(|e| e.key.clone())
        .collect();
    let all_selected = !selectable_keys.is_empty()
        && selectable_keys
            .iter()
            .all(|k| current.selected_keys.contains(k));

    // Multi-segment clickable breadcrumbs: Buckets / bucket / seg1 / seg2 ...
    let mut crumbs: Vec<(String, String)> = vec![("root".to_owned(), "Buckets".to_owned())];
    let title = if prefix.is_empty() {
        bucket.clone()
    } else {
        crumbs.push(("prefix:".to_owned(), bucket.clone()));
        let segs: Vec<&str> = prefix
            .trim_end_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let mut acc = String::new();
        for seg in segs.iter().take(segs.len().saturating_sub(1)) {
            acc.push_str(seg);
            acc.push('/');
            crumbs.push((format!("prefix:{acc}"), (*seg).to_owned()));
        }
        segs.last()
            .map(|s| (*s).to_owned())
            .unwrap_or_else(|| bucket.clone())
    };

    let mut tabs = vec![
        BandTab {
            id: "objects".to_owned(),
            label: "Objects".to_owned(),
            icon: "folder".to_owned(),
            count: Some(total_entries.to_string()),
            tone: StatusTone::None,
            active: true,
        },
        BandTab {
            id: "uploads".to_owned(),
            label: "Uploads".to_owned(),
            icon: "push".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: false,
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
    let c_latest = transport.clone();
    let b_latest = bucket.clone();
    let p_latest = prefix.clone();
    let c_ver = transport.clone();
    let b_ver = bucket.clone();
    let p_ver = prefix.clone();
    let c_rec = transport.clone();
    let b_rec = bucket.clone();
    let p_rec = prefix.clone();

    let sort_col = current.object_sort_col.clone();
    let sort_desc = current.object_sort_desc;
    let prefix_display = if prefix.is_empty() {
        "/".to_owned()
    } else {
        prefix.clone()
    };

    rsx! {
        PageBand {
            title,
            icon: "box".to_owned(),
            crumbs,
            small: if prefix.is_empty() { None } else { Some(format!("/{prefix}")) },
            summary: Some(rsx! {
                Badge { label: format!("{} entries", shown.len()), tone: StatusTone::None }
                CliSnippetsPopover {
                    endpoint: endpoint_url,
                    bucket: Some(bucket.clone()),
                    prefix: Some(prefix.clone()),
                }
            }),
            tabs,
            on_crumb: Some(EventHandler::new(move |target: String| {
                if target == "root" {
                    let mut w = store.write();
                    w.active_bucket = None;
                    w.active_object = None;
                    w.active_prefix.clear();
                    w.show_versions = false;
                    w.recursive_search = false;
                } else if let Some(new_prefix) = target.strip_prefix("prefix:") {
                    let client = c_crumb.clone();
                    let bn = b_crumb.clone();
                    let p = new_prefix.to_owned();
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
                if tab_id == "settings" && is_admin {
                    store.write().active_bucket_tab = BucketTab::Settings;
                    let client = c_tab.clone();
                    let bn = b_tab.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_bucket_config(&client, bn).await;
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
                } else if tab_id == "objects" {
                    store.write().active_bucket_tab = BucketTab::Objects;
                }
            })),
        }

        div { class: "tb",
            div { class: "joined",
                input {
                    placeholder: "Filter objects…",
                    value: "{current.object_filter}",
                    oninput: move |e| store.write().object_filter = e.value(),
                }
                button { r#type: "button", class: "ghost", "Filter" }
            }
            div { class: "seg",
                button {
                    r#type: "button",
                    class: if !versions { "on" } else { "" },
                    onclick: move |_| {
                        if versions {
                            let client = c_latest.clone();
                            let bn = b_latest.clone();
                            let p = p_latest.clone();
                            let r = store.read().recursive_search;
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.open_bucket_with_options(&client, bn, p, false, r, None, false).await;
                                store.set(st);
                            });
                        }
                    },
                    "Latest"
                }
                button {
                    r#type: "button",
                    class: if versions { "on" } else { "" },
                    onclick: move |_| {
                        if !versions {
                            let client = c_ver.clone();
                            let bn = b_ver.clone();
                            let p = p_ver.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.open_bucket_with_options(&client, bn, p, true, false, None, false).await;
                                store.set(st);
                            });
                        }
                    },
                    "Versions"
                }
            }
            if !versions {
                label { class: "check",
                    input {
                        r#type: "checkbox",
                        checked: recursive,
                        onchange: move |_| {
                            let next_rec = !recursive;
                            let client = c_rec.clone();
                            let bn = b_rec.clone();
                            let p = p_rec.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.open_bucket_with_options(&client, bn, p, false, next_rec, None, false).await;
                                store.set(st);
                            });
                        },
                    }
                    "Search all prefixes (recursive)"
                }
            }
            if can_write && !current.selected_keys.is_empty() {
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

        if can_write {
            div {
                class: if drag_active() { "drop-zone active" } else { "drop-zone" },
                ondragover: move |evt| {
                    evt.prevent_default();
                    if !drag_active() {
                        drag_active.set(true);
                    }
                },
                ondragleave: move |_| drag_active.set(false),
                ondrop: move |evt| {
                    evt.prevent_default();
                    drag_active.set(false);
                    let files = evt.files();
                    for file in files {
                        let fname = file.name();
                        spawn(async move {
                            match file.read_bytes().await {
                                Ok(bytes) => {
                                    let vec = bytes.to_vec();
                                    upload_queue.write().push(QueuedUpload {
                                        name: fname,
                                        size: vec.len(),
                                        bytes: vec,
                                        status: "queued".to_owned(),
                                    });
                                }
                                Err(e) => on_flash.call(Flash::error(format!("failed to read {fname}: {e}"))),
                            }
                        });
                    }
                },
                div { class: "drop-head",
                    Icon { name: "push".to_owned(), size: 16 }
                    span { "Drop files here to queue uploads under " code { "{prefix_display}" } }
                    label { class: "btn ghost small", r#for: "obj-file-multi",
                        "Choose files"
                    }
                    input {
                        id: "obj-file-multi",
                        r#type: "file",
                        multiple: true,
                        style: "display: none;",
                        onchange: move |evt| {
                            let files = evt.files();
                            for file in files {
                                let fname = file.name();
                                spawn(async move {
                                    match file.read_bytes().await {
                                        Ok(bytes) => {
                                            let vec = bytes.to_vec();
                                            upload_queue.write().push(QueuedUpload {
                                                name: fname,
                                                size: vec.len(),
                                                bytes: vec,
                                                status: "queued".to_owned(),
                                            });
                                        }
                                        Err(e) => on_flash.call(Flash::error(format!("failed to read {fname}: {e}"))),
                                    }
                                });
                            }
                        },
                    }
                }

                if !upload_queue().is_empty() {
                    div { class: "upload-queue",
                        div { class: "fields", style: "margin-bottom: 10px;",
                            if upload_queue().len() == 1 {
                                label { "key override" }
                                input {
                                    placeholder: format!("optional path under {}", if prefix.is_empty() { "/" } else { &prefix }),
                                    value: "{upload_key_override}",
                                    oninput: move |e| upload_key_override.set(e.value()),
                                }
                            }
                            label { "Content-Type (optional)" }
                            input {
                                placeholder: "auto-detect if blank, e.g. application/json",
                                value: "{upload_content_type}",
                                oninput: move |e| upload_content_type.set(e.value()),
                            }
                            label { "Cache-Control (optional)" }
                            input {
                                placeholder: "e.g. public, max-age=3600",
                                value: "{upload_cache_control}",
                                oninput: move |e| upload_cache_control.set(e.value()),
                            }
                        }

                        div { class: "queue-list",
                            for (idx, item) in upload_queue().into_iter().enumerate() {
                                {
                                    let st_tone = if item.status == "done" {
                                        StatusTone::Ok
                                    } else if item.status.starts_with("error") {
                                        StatusTone::Fail
                                    } else if item.status == "uploading…" {
                                        StatusTone::Warn
                                    } else {
                                        StatusTone::None
                                    };
                                    rsx! {
                                        div { class: "queue-row",
                                            code { "{item.name}" }
                                            span { class: "mute", "{format_bytes(item.size as u64)}" }
                                            Badge { label: item.status.clone(), tone: st_tone }
                                            if !uploading() {
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let mut q = upload_queue.write();
                                                        if idx < q.len() {
                                                            q.remove(idx);
                                                        }
                                                    },
                                                    "×"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "row", style: "margin-top: 10px;",
                            {
                                let c = transport.clone();
                                let bn = bucket.clone();
                                let p = prefix.clone();
                                let count = upload_queue().len();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "small",
                                        disabled: uploading(),
                                        onclick: move |_| {
                                            let items = upload_queue();
                                            if items.is_empty() {
                                                return;
                                            }
                                            uploading.set(true);
                                            let client = c.clone();
                                            let b = bn.clone();
                                            let pref = p.clone();
                                            let key_ov = if items.len() == 1 {
                                                upload_key_override().trim().to_owned()
                                            } else {
                                                String::new()
                                            };
                                            let ct = Some(upload_content_type().trim().to_owned()).filter(|s| !s.is_empty());
                                            let cc = Some(upload_cache_control().trim().to_owned()).filter(|s| !s.is_empty());
                                            spawn(async move {
                                                let mut ok_count = 0usize;
                                                let mut err_count = 0usize;
                                                let mut st = store.read().clone();
                                                for (i, item) in items.into_iter().enumerate() {
                                                    if item.status == "done" {
                                                        continue;
                                                    }
                                                    if let Some(slot) = upload_queue.write().get_mut(i) {
                                                        slot.status = "uploading…".to_owned();
                                                    }
                                                    match st
                                                        .upload_object_with_headers(
                                                            &client,
                                                            b.clone(),
                                                            pref.clone(),
                                                            key_ov.clone(),
                                                            item.name.clone(),
                                                            item.bytes,
                                                            ct.clone(),
                                                            cc.clone(),
                                                            false,
                                                        )
                                                        .await
                                                    {
                                                        Ok(_) => {
                                                            ok_count += 1;
                                                            if let Some(slot) = upload_queue.write().get_mut(i) {
                                                                slot.status = "done".to_owned();
                                                            }
                                                        }
                                                        Err(e) => {
                                                            err_count += 1;
                                                            if let Some(slot) = upload_queue.write().get_mut(i) {
                                                                slot.status = format!("error: {}", e.message);
                                                            }
                                                        }
                                                    }
                                                }
                                                let cur_pref = st.active_prefix.clone();
                                                let cur_ver = st.show_versions;
                                                let cur_rec = st.recursive_search;
                                                st.open_bucket_with_options(&client, b, cur_pref, cur_ver, cur_rec, None, false).await;
                                                store.set(st);
                                                if err_count == 0 {
                                                    upload_queue.set(Vec::new());
                                                    upload_key_override.set(String::new());
                                                    on_flash.call(Flash::success(format!("uploaded {ok_count} file(s)")));
                                                } else {
                                                    on_flash.call(Flash::error(format!("uploaded {ok_count}, failed {err_count}")));
                                                }
                                                uploading.set(false);
                                            });
                                        },
                                        if uploading() { "Uploading…" } else { "Upload {count} file(s)" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "ghost small",
                                        disabled: uploading(),
                                        onclick: move |_| {
                                            upload_queue.set(Vec::new());
                                            upload_key_override.set(String::new());
                                        },
                                        "Clear queue"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            details { class: "reveal ghost",
                summary {
                    Icon { name: "folder".to_owned(), size: 16 }
                    "New folder"
                }
                div { class: "panel",
                    div { class: "fields",
                        label { r#for: "folder-name", "folder name" }
                        input {
                            id: "folder-name",
                            placeholder: "e.g. releases",
                            value: "{folder_name}",
                            oninput: move |e| folder_name.set(e.value()),
                        }
                        span {}
                        {
                            let c = transport.clone();
                            let bn = bucket.clone();
                            let p = prefix.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    disabled: creating_folder(),
                                    onclick: move |_| {
                                        let fname = folder_name().trim().to_owned();
                                        if fname.is_empty() {
                                            on_flash.call(Flash::error("folder name required"));
                                            return;
                                        }
                                        creating_folder.set(true);
                                        let client = c.clone();
                                        let b = bn.clone();
                                        let pref = p.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_folder(&client, b, pref, fname).await {
                                                Ok(res) => {
                                                    folder_name.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                            creating_folder.set(false);
                                        });
                                    },
                                    if creating_folder() { "Creating…" } else { "Create folder" }
                                }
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
                        if shown.is_empty() {
                            EmptyState {
                                icon: "folder".to_owned(),
                                title: if list.entries.is_empty() { "Empty prefix".to_owned() } else { "No matching objects".to_owned() },
                                hint: if list.entries.is_empty() {
                                    "Drop files above or create a folder to get started.".to_owned()
                                } else {
                                    "Adjust your filter or enable recursive search.".to_owned()
                                },
                            }
                        } else {
                            table {
                                thead {
                                    tr {
                                        if can_write && !versions {
                                            th {
                                                {
                                                    let sel_all_keys = selectable_keys.clone();
                                                    rsx! {
                                                        input {
                                                            r#type: "checkbox",
                                                            title: "Select all visible objects",
                                                            checked: all_selected,
                                                            onchange: move |_| {
                                                                let mut w = store.write();
                                                                if all_selected {
                                                                    for k in &sel_all_keys {
                                                                        w.selected_keys.remove(k);
                                                                    }
                                                                } else {
                                                                    for k in &sel_all_keys {
                                                                        w.selected_keys.insert(k.clone());
                                                                    }
                                                                }
                                                            },
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        SortTh {
                                            label: "name".to_owned(),
                                            column: "name".to_owned(),
                                            active_col: sort_col.clone(),
                                            descending: sort_desc,
                                            on_sort: move |c: String| store.write().toggle_object_sort(&c),
                                        }
                                        SortTh {
                                            label: "size".to_owned(),
                                            column: "size".to_owned(),
                                            active_col: sort_col.clone(),
                                            descending: sort_desc,
                                            numeric: true,
                                            on_sort: move |c: String| store.write().toggle_object_sort(&c),
                                        }
                                        SortTh {
                                            label: "modified".to_owned(),
                                            column: "last_modified".to_owned(),
                                            active_col: sort_col.clone(),
                                            descending: sort_desc,
                                            on_sort: move |c: String| store.write().toggle_object_sort(&c),
                                        }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for entry in shown {
                                        {
                                            let key_sel = entry.key.clone();
                                            let key_nav = entry.key.clone();
                                            let key_del = entry.key.clone();
                                            let key_restore = entry.key.clone();
                                            let vid_nav = entry.version_id.clone();
                                            let vid_del = entry.version_id.clone();
                                            let vid_restore = entry.version_id.clone();
                                            let b_nav = bucket.clone();
                                            let b_del = bucket.clone();
                                            let b_restore = bucket.clone();
                                            let c_nav = transport.clone();
                                            let c_del = transport.clone();
                                            let c_restore = transport.clone();
                                            let checked = current.selected_keys.contains(&entry.key);
                                            let dl_href = object_download_url(
                                                &bucket,
                                                &entry.key,
                                                if versions { entry.version_id.as_deref() } else { None },
                                            );
                                            let short_ver: Option<String> = if versions {
                                                entry.version_id.as_deref().map(|v| v.chars().take(8).collect())
                                            } else {
                                                None
                                            };
                                            let mod_ts = entry.last_modified.as_deref().and_then(parse_iso_to_epoch);
                                            let can_restore = can_write
                                                && versions
                                                && !entry.is_dir
                                                && !entry.is_delete_marker
                                                && !entry.is_latest
                                                && entry.version_id.as_deref().is_some_and(|v| !v.is_empty());
                                            rsx! {
                                                tr {
                                                    if can_write && !versions {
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
                                                    }
                                                    td {
                                                        if entry.is_dir {
                                                            a {
                                                                href: "#",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    let client = c_nav.clone();
                                                                    let bn = b_nav.clone();
                                                                    let p = key_nav.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        st.open_bucket_with_options(&client, bn, p, versions, recursive, None, false).await;
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                code { "{entry.name}" }
                                                            }
                                                        } else if entry.is_delete_marker {
                                                            code { "{entry.name}" }
                                                            if let Some(sv) = &short_ver {
                                                                " "
                                                                span { class: "chip", "{sv}" }
                                                            }
                                                            " "
                                                            Badge { label: "delete marker", tone: StatusTone::Fail }
                                                        } else {
                                                            a {
                                                                href: "#",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    let client = c_nav.clone();
                                                                    let bn = b_nav.clone();
                                                                    let k = key_nav.clone();
                                                                    let v = if versions { vid_nav.clone() } else { None };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        if let Err(err) = st.open_object(&client, bn, k, v).await {
                                                                            on_flash.call(Flash::error(err.message));
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                code { "{entry.name}" }
                                                            }
                                                            if let Some(sv) = &short_ver {
                                                                " "
                                                                span { class: "chip", "{sv}" }
                                                            }
                                                            if versions && entry.is_latest {
                                                                " "
                                                                Badge { label: "latest", tone: StatusTone::Ok }
                                                            }
                                                        }
                                                    }
                                                    td { class: "num",
                                                        if entry.is_dir {
                                                            span { class: "mute", "folder" }
                                                        } else if entry.is_delete_marker {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            "{format_bytes(entry.size_bytes)}"
                                                        }
                                                    }
                                                    td { class: "mute",
                                                        if mod_ts.is_some() {
                                                            RelativeTime { ts: mod_ts, title: entry.last_modified.clone().unwrap_or_default() }
                                                        } else {
                                                            "{entry.last_modified.as_deref().unwrap_or(\"—\")}"
                                                        }
                                                    }
                                                    td { class: "num",
                                                        span { class: "actions",
                                                            if !entry.is_dir && !entry.is_delete_marker {
                                                                a { href: "{dl_href}", "download" }
                                                            }
                                                            if can_restore {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let client = c_restore.clone();
                                                                        let bn = b_restore.clone();
                                                                        let k = key_restore.clone();
                                                                        let vid = vid_restore.clone().unwrap_or_default();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.restore_object_version(&client, bn, k, vid, true).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(err) => on_flash.call(Flash::error(err.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Restore"
                                                                }
                                                            }
                                                            if can_write {
                                                                {
                                                                    let is_dir = entry.is_dir;
                                                                    let del_label = if entry.is_delete_marker {
                                                                        "Undelete (remove marker)"
                                                                    } else {
                                                                        "Delete"
                                                                    };
                                                                    rsx! {
                                                                        ConfirmButton {
                                                                            label: del_label.to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c_del.clone();
                                                                                let bn = b_del.clone();
                                                                                let k = key_del.clone();
                                                                                let v = if versions { vid_del.clone() } else { None };
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.delete_object(&client, bn, k, is_dir, v).await {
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
                    _ => rsx! { SkeletonRows { count: 6 } },
                }
            }
        }

        if let Some(list) = current.objects.data()
            && list.is_truncated
            && let Some(next_tok) = list.next_continuation_token.clone()
        {
            div { class: "pager",
                span { class: "mute", "Showing {list.entries.len()} entries" }
                {
                    let c = transport.clone();
                    let bn = bucket.clone();
                    let p = prefix.clone();
                    rsx! {
                        button {
                            r#type: "button",
                            class: "ghost small",
                            disabled: loading_more(),
                            onclick: move |_| {
                                loading_more.set(true);
                                let client = c.clone();
                                let b = bn.clone();
                                let pref = p.clone();
                                let tok = next_tok.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    st.open_bucket_with_options(&client, b, pref, versions, recursive, Some(tok), true).await;
                                    store.set(st);
                                    loading_more.set(false);
                                });
                            },
                            if loading_more() { "Loading…" } else { "Load more" }
                        }
                    }
                }
            }
        }
    }
}

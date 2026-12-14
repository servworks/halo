//! Bucket object browser with multi-segment breadcrumbs, Latest/Versions toggle, upload & folder drawers, and pagination.

use crate::state::{BucketTab, LoadState, SiloStore, object_download_url};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn BucketObjectsView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    bucket: String,
    is_admin: bool,
    can_write: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut upload_file_name = use_signal(String::new);
    let mut upload_bytes = use_signal(|| Option::<Vec<u8>>::None);
    let mut upload_key_override = use_signal(String::new);
    let mut uploading = use_signal(|| false);
    let mut folder_name = use_signal(String::new);
    let mut creating_folder = use_signal(|| false);
    let mut loading_more = use_signal(|| false);

    let current = store.read().clone();
    let prefix = current.active_prefix.clone();
    let versions = current.show_versions;
    let total_entries = current.objects.data().map(|l| l.entries.len()).unwrap_or(0);
    let shown = current.filtered_objects();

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

    let mut tabs = vec![BandTab {
        id: "objects".to_owned(),
        label: "Objects".to_owned(),
        icon: "folder".to_owned(),
        count: Some(total_entries.to_string()),
        tone: StatusTone::None,
        active: true,
    }];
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

    rsx! {
        PageBand {
            title,
            icon: "box".to_owned(),
            crumbs,
            small: if prefix.is_empty() { None } else { Some(format!("/{prefix}")) },
            summary: Some(rsx! {
                Badge { label: format!("{} entries", shown.len()), tone: StatusTone::None }
            }),
            tabs,
            on_crumb: Some(EventHandler::new(move |target: String| {
                if target == "root" {
                    let mut w = store.write();
                    w.active_bucket = None;
                    w.active_object = None;
                    w.active_prefix.clear();
                    w.show_versions = false;
                } else if let Some(new_prefix) = target.strip_prefix("prefix:") {
                    let client = c_crumb.clone();
                    let bn = b_crumb.clone();
                    let p = new_prefix.to_owned();
                    let v = store.read().show_versions;
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.open_bucket_with_options(&client, bn, p, v, None, false).await;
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
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.open_bucket_with_options(&client, bn, p, false, None, false).await;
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
                                st.open_bucket_with_options(&client, bn, p, true, None, false).await;
                                store.set(st);
                            });
                        }
                    },
                    "Versions"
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
            details { class: "reveal",
                summary {
                    Icon { name: "push".to_owned(), size: 16 }
                    "Upload object"
                }
                div { class: "panel",
                    div { class: "fields",
                        label { r#for: "obj-file", "file" }
                        input {
                            id: "obj-file",
                            r#type: "file",
                            onchange: move |evt| {
                                let files = evt.files();
                                if let Some(file) = files.into_iter().next() {
                                    let fname = file.name();
                                    upload_file_name.set(fname);
                                    spawn(async move {
                                        match file.read_bytes().await {
                                            Ok(bytes) => upload_bytes.set(Some(bytes.to_vec())),
                                            Err(e) => on_flash.call(Flash::error(format!("failed to read file: {e}"))),
                                        }
                                    });
                                } else {
                                    upload_file_name.set(String::new());
                                    upload_bytes.set(None);
                                }
                            },
                        }
                        label { r#for: "obj-key", "key override" }
                        input {
                            id: "obj-key",
                            placeholder: format!("optional path under {}", if prefix.is_empty() { "/" } else { &prefix }),
                            value: "{upload_key_override}",
                            oninput: move |e| upload_key_override.set(e.value()),
                        }
                        span {}
                        {
                            let c = transport.clone();
                            let bn = bucket.clone();
                            let p = prefix.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    disabled: uploading(),
                                    onclick: move |_| {
                                        let Some(bytes) = upload_bytes() else {
                                            on_flash.call(Flash::error("choose a file to upload"));
                                            return;
                                        };
                                        uploading.set(true);
                                        let client = c.clone();
                                        let b = bn.clone();
                                        let pref = p.clone();
                                        let key_ov = upload_key_override();
                                        let fname = upload_file_name();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.upload_object(&client, b, pref, key_ov, fname, bytes).await {
                                                Ok(res) => {
                                                    upload_file_name.set(String::new());
                                                    upload_bytes.set(None);
                                                    upload_key_override.set(String::new());
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                            uploading.set(false);
                                        });
                                    },
                                    if uploading() { "Uploading…" } else { "Upload" }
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
                            div { class: "empty",
                                if list.entries.is_empty() { "empty prefix" } else { "no objects match filter" }
                            }
                        } else {
                            table {
                                thead {
                                    tr {
                                        if can_write && !versions {
                                            th { "" }
                                        }
                                        th { "name" }
                                        th { class: "num", "size" }
                                        th { "modified" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for entry in shown {
                                        {
                                            let key_sel = entry.key.clone();
                                            let key_nav = entry.key.clone();
                                            let key_del = entry.key.clone();
                                            let vid_nav = entry.version_id.clone();
                                            let vid_del = entry.version_id.clone();
                                            let b_nav = bucket.clone();
                                            let b_del = bucket.clone();
                                            let c_nav = transport.clone();
                                            let c_del = transport.clone();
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
                                                                        st.open_bucket_with_options(&client, bn, p, versions, None, false).await;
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
                                                    td { class: "mute", "{entry.last_modified.as_deref().unwrap_or(\"—\")}" }
                                                    td { class: "num",
                                                        span { class: "actions",
                                                            if !entry.is_dir && !entry.is_delete_marker {
                                                                a { href: "{dl_href}", "download" }
                                                            }
                                                            if can_write {
                                                                {
                                                                    let is_dir = entry.is_dir;
                                                                    rsx! {
                                                                        ConfirmButton {
                                                                            label: "Delete".to_owned(),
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
                    _ => rsx! { div { class: "empty mute", "Loading objects…" } },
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
                                    st.open_bucket_with_options(&client, b, pref, versions, Some(tok), true).await;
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
